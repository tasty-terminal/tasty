//! 매니저가 프로세스를 실제로 띄울 때마다 기동 기록을 한 건 쌓고(기동 길마다), 띄우지 않은 기동(회수 대기,
//! 실패, 자동 비활성화)에는 쌓지 않으며, 지금 프로세스의 기록만 꺼내는지 확인한다. 기록은 띄운 패키지의 설정
//! 페이지 선언을 든다. 가짜 플러그인은 bash /dev/tcp 를 쓰므로 Unix 에서만 실행한다.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_terminal::waker_factory::NoopWakerFactory;
use tasty_utils::test_wait::holds_by_every;

use super::{FailureKind, PluginManager, PluginStartRecord};
use crate::test_support::HomeEnvGuard;

const ID: &str = "com.example.starts";

/// 설정 페이지 하나(`page`)를 선언한 매니페스트.
fn manifest(page: &str) -> String {
    format!(
        r#"
manifest_version = 1
id = "com.example.starts"
name = "Starts"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"

[[contributes.settings_pages]]
id = "{page}"
title_key = "x.page"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 1.0
max = 10.0
"#
    )
}

/// 바로 연결하고 입력을 버린다.
const CONNECTS: &str = r#"#!/bin/bash
exec 3<>/dev/tcp/127.0.0.1/"$TASTY_HOST_IPC_PORT"
printf '{"plugin_id":"%s","token":"%s"}\n' "$TASTY_PLUGIN_ID" "$TASTY_PLUGIN_TOKEN" >&3
exec cat <&3 >/dev/null
"#;

fn package(dir: &Path, page: &str) -> tasty_plugin_manifest::PluginPackage {
    let manifest = manifest(page);
    std::fs::create_dir_all(dir).expect("plugin dir");
    std::fs::write(dir.join_local("tasty-plugin.toml"), &manifest).expect("manifest");
    tasty_test_support::write_executable(&dir.join_local("entry.sh"), CONNECTS).expect("entry");
    tasty_plugin_manifest::PluginPackage {
        dir: dir.to_path_buf(),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

fn manager(pkg: &tasty_plugin_manifest::PluginPackage) -> PluginManager {
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.set_packages_for_tests(vec![pkg.clone()]);
    mgr.ensure_listener();
    mgr
}

fn pump_until(mgr: &mut PluginManager, what: &str, mut done: impl FnMut(&PluginManager) -> bool) {
    let give_up = Instant::now() + Duration::from_secs(10);
    let mut started = false;
    assert!(
        holds_by_every(give_up, Duration::ZERO, |last| {
            if !last && std::mem::replace(&mut started, true) {
                mgr.pump(Instant::now());
                tasty_utils::time::sleep(Duration::from_millis(20));
            }
            done(mgr)
        }),
        "10 초 안에 안 됐다: {what}"
    );
}

fn shut_down(mgr: &mut PluginManager) {
    mgr.begin_shutdown_all();
    let give_up = Instant::now() + Duration::from_secs(10);
    // holds_by 로 바꾸지 않는다. poll_shutdown_all 은 내부 기한이 지난 살아 있는 자식을 kill 하고 기다리므로
    // 기한 뒤 읽기로 쓰면 관측이 아니라 새 종료가 된다. 끝난 자식만 거두는 관측 경로가 없다.
    while !mgr.poll_shutdown_all() {
        assert!(Instant::now() < give_up, "종료가 10 초 안에 안 끝났다");
        tasty_utils::time::sleep(Duration::from_millis(20));
    }
}

/// 꺼낸 기록이 이 플러그인의 한 건이고 `page` 페이지 선언을 드는지 확인한다.
fn assert_one_record(records: Vec<PluginStartRecord>, page: &str, path: &str) {
    assert_eq!(records.len(), 1, "{path}: 기동 한 번에 기록 한 건이 아니다");
    let record = &records[0];
    assert_eq!(record.plugin_id, ID, "{path}");
    let pages: Vec<&str> = record
        .settings_pages
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(pages, vec![page], "{path}: 띄운 패키지의 선언이 아니다");
}

#[test]
fn a_boot_start_records_one_start() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "boot");
    let mut mgr = manager(&pkg);
    mgr.start_at_boot(&[ID.to_string()]);
    assert!(mgr.is_running(ID));
    assert_one_record(mgr.take_start_records(), "boot", "시작 때 전체 기동");
    assert!(mgr.take_start_records().is_empty(), "꺼낸 기록이 남았다");
    shut_down(&mut mgr);
}

#[test]
fn starting_one_enabled_plugin_records_one_start() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "one");
    let mut mgr = manager(&pkg);
    assert!(mgr.start_one_enabled(ID));
    assert_one_record(mgr.take_start_records(), "one", "한 플러그인 기동");
    assert!(!mgr.start_one_enabled(ID), "떠 있는 플러그인을 다시 띄웠다");
    assert!(!mgr.has_start_records(), "띄우지 않은 기동이 기록을 남겼다");
    shut_down(&mut mgr);
}

#[test]
fn enabling_a_plugin_records_one_start() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "enable");
    let mut mgr = manager(&pkg);
    mgr.enable(ID).expect("enable");
    assert!(mgr.is_running(ID));
    assert_one_record(mgr.take_start_records(), "enable", "enable");
    shut_down(&mut mgr);
}

/// 교체 재기동은 그때 매니저에 든 새 패키지의 선언을 기록한다.
#[test]
fn a_file_swap_restart_records_the_new_package_declaration() {
    let home = HomeEnvGuard::tasty_home();
    let old = package(&home.path().join_local("plugin"), "old");
    let mut mgr = manager(&old);
    assert!(mgr.start_one_enabled(ID));
    assert_one_record(mgr.take_start_records(), "old", "첫 기동");

    let swap = mgr.begin_file_swap(ID, true);
    assert!(swap.swapping);
    let new = package(&home.path().join_local("plugin"), "new");
    mgr.set_packages_for_tests(vec![new]);
    pump_until(&mut mgr, "옛 프로세스 회수", |m| !m.is_retiring(ID));
    assert!(mgr.finish_file_swap(ID).expect("swap restart"));
    assert_one_record(mgr.take_start_records(), "new", "교체 재기동");
    shut_down(&mut mgr);
}

/// 무응답 재시작은 옛 프로세스를 회수한 뒤 다시 띄우고, 그 기동을 한 건 기록한다.
#[test]
fn an_unresponsive_restart_records_one_start_after_the_retirement() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "ping");
    let mut mgr = manager(&pkg);
    assert!(mgr.start_one_enabled(ID));
    assert_one_record(mgr.take_start_records(), "ping", "첫 기동");
    // 연결이 맺어지는 순간 마지막 수신 시각이 지금으로 바뀐다. 연결이 정해진 뒤에 무응답으로 만든다.
    pump_until(&mut mgr, "첫 연결", |m| {
        m.processes
            .get(ID)
            .is_some_and(|p| p.connected_at().is_some())
    });

    let base = Instant::now() + Duration::from_secs(1);
    let process = mgr.processes.get_mut(ID).expect("running");
    process.set_ping_owed_since(Some(base));
    process.set_pong_for_test(base - Duration::from_secs(1));
    mgr.restart_unresponsive_plugins(base + Duration::from_secs(61));
    assert!(!mgr.is_running(ID), "무응답 plugin 을 내리지 않았다");
    assert!(!mgr.has_start_records(), "회수 전에 기록을 남겼다");
    pump_until(&mut mgr, "회수 뒤 다시 띄움", |m| m.is_running(ID));
    assert_one_record(mgr.take_start_records(), "ping", "무응답 재시작");
    shut_down(&mut mgr);
}

/// 회수를 기다리는 기동은 기록이 없고, 회수 뒤 실제로 띄울 때 한 건이다.
#[test]
fn a_start_deferred_until_retirement_records_only_when_it_spawns() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "retire");
    let mut mgr = manager(&pkg);
    assert!(mgr.start_one_enabled(ID));
    mgr.take_start_records();

    let process = mgr.processes.remove(ID).expect("running");
    mgr.retire_process(ID, process, false);
    assert!(!mgr.start_one_enabled(ID), "회수 중에 띄웠다");
    assert!(!mgr.has_start_records(), "미룬 기동이 기록을 남겼다");
    pump_until(&mut mgr, "회수 뒤 다시 띄움", |m| m.is_running(ID));
    assert_one_record(mgr.take_start_records(), "retire", "회수 뒤 기동");
    shut_down(&mut mgr);
}

/// 자동 재시작 실패 뒤의 재시도는 재시도 시각에 띄울 때 한 건이다.
#[test]
fn a_restart_retry_records_one_start_when_it_spawns() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "retry");
    let mut mgr = manager(&pkg);
    mgr.begin_respawn_streak(ID);
    mgr.on_plugin_spawn_failure(
        ID,
        FailureKind::ConnectFailed,
        anyhow::anyhow!("no connect"),
    );
    let at = mgr
        .respawn_streaks
        .get(ID)
        .and_then(|s| s.due)
        .expect("재시도 예약");
    mgr.pump(at - Duration::from_millis(1));
    assert!(!mgr.has_start_records(), "재시도 시각 전에 기록을 남겼다");
    mgr.pump(at);
    assert!(mgr.is_running(ID));
    assert_one_record(mgr.take_start_records(), "retry", "재시도");
    shut_down(&mut mgr);
}

/// 띄우지 못한 기동(실행 파일 없음)과 자동 비활성화된 플러그인의 기동은 기록이 없다.
#[test]
fn a_failed_or_auto_disabled_start_records_nothing() {
    let home = HomeEnvGuard::tasty_home();
    let pkg = package(&home.path().join_local("plugin"), "fail");
    std::fs::remove_file(pkg.dir.join_local("entry.sh")).expect("remove entry");
    let mut mgr = manager(&pkg);
    assert!(!mgr.start_one_enabled(ID));
    assert!(!mgr.has_start_records(), "실패한 기동이 기록을 남겼다");

    let pkg = package(&home.path().join_local("plugin"), "fail");
    mgr.set_packages_for_tests(vec![pkg]);
    mgr.auto_disabled.insert(ID.to_string());
    let pkg = mgr.packages[0].clone();
    mgr.start_plugin_internal(&pkg);
    assert!(!mgr.is_running(ID));
    assert!(
        !mgr.has_start_records(),
        "자동 비활성화된 기동이 기록을 남겼다"
    );
}

/// 꺼내기 전에 그 프로세스가 내려가거나 다른 기동으로 바뀌었으면 옛 기록은 버린다.
#[test]
fn records_of_a_replaced_or_stopped_process_are_dropped() {
    let home = HomeEnvGuard::tasty_home();
    let old = package(&home.path().join_local("plugin"), "old");
    let mut mgr = manager(&old);
    assert!(mgr.start_one_enabled(ID));
    mgr.begin_file_swap(ID, true);
    assert!(
        mgr.take_start_records().is_empty(),
        "내려간 프로세스의 기록을 꺼냈다"
    );
    pump_until(&mut mgr, "옛 프로세스 회수", |m| !m.is_retiring(ID));

    // 옛 기동의 기록을 꺼내기 전에 교체 재기동이 끝나면 새 기동의 기록만 남는다.
    assert!(mgr.start_one_enabled(ID));
    mgr.begin_file_swap(ID, true);
    let new = package(&home.path().join_local("plugin"), "new");
    mgr.set_packages_for_tests(vec![new]);
    pump_until(&mut mgr, "옛 프로세스 회수", |m| !m.is_retiring(ID));
    assert!(mgr.finish_file_swap(ID).expect("swap restart"));
    assert_one_record(mgr.take_start_records(), "new", "교체 뒤");
    shut_down(&mut mgr);
}
