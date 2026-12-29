//! 시작할 때의 업데이트를 기다리는 plugin 은 어느 기동 경로로도 뜨지 않고, 풀면 한 번 뜨는지 확인한다.
//! 실제 기동은 셸 스크립트 가짜 플러그인을 쓰므로 Unix에서만 실행한다.
#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_terminal::waker_factory::NoopWakerFactory;

use super::PluginManager;
use crate::test_support::HomeEnvGuard;

const HELD: &str = "com.example.held";
const FREE: &str = "com.example.free";

fn install(home: &Path, id: &str, kind: &str) {
    let dir = home.join_local("plugins").join_local(id);
    std::fs::create_dir_all(&dir).expect("plugin dir");
    let manifest = format!(
        r#"
manifest_version = 1
id = "{id}"
name = "{id}"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"
[[surface_kinds]]
kind = "{kind}"
display_name_i18n_key = "x.kind"
"#
    );
    std::fs::write(dir.join_local("tasty-plugin.toml"), manifest).expect("manifest");
    // 바로 연결하고 입력을 버린다.
    tasty_test_support::write_executable(
        &dir.join_local("entry.sh"),
        r#"#!/bin/bash
exec 3<>/dev/tcp/127.0.0.1/"$TASTY_HOST_IPC_PORT"
printf '{"plugin_id":"%s","token":"%s"}\n' "$TASTY_PLUGIN_ID" "$TASTY_PLUGIN_TOKEN" >&3
exec cat <&3 >/dev/null
"#,
    )
    .expect("entry");
}

/// 두 plugin 을 설치하고 하나를 미룬 채 전체 기동한 매니저.
fn booted(home: &HomeEnvGuard) -> PluginManager {
    install(home.path(), HELD, "held_kind");
    install(home.path(), FREE, "free_kind");
    let mut mgr = PluginManager::new(Arc::new(NoopWakerFactory));
    mgr.hold_for_startup_update([HELD.to_string()]);
    mgr.discover_and_start();
    mgr
}

fn generation(mgr: &PluginManager, id: &str) -> Option<u64> {
    mgr.start_status(id).map(|s| s.generation)
}

/// Given 하나를 미룬 부팅, When 전체 기동, Then 나머지만 바로 뜬다. 풀면 미룬 것이 한 번 뜬다.
#[test]
fn a_startup_hold_delays_only_its_plugin_and_releases_it_once() {
    let home = HomeEnvGuard::tasty_home();
    let mut mgr = booted(&home);
    assert!(mgr.is_running(FREE), "미루지 않은 plugin 이 뜨지 않았다");
    assert!(!mgr.is_running(HELD));
    assert_eq!(
        generation(&mgr, HELD),
        None,
        "미룬 plugin 의 기동을 시작했다"
    );
    assert_eq!(
        mgr.held_surface_kinds(),
        std::iter::once("held_kind".to_string()).collect()
    );
    let free = generation(&mgr, FREE);

    assert_eq!(mgr.release_startup_holds(), [HELD]);
    assert!(mgr.is_running(HELD));
    let started = generation(&mgr, HELD);
    assert!(started > free, "{started:?} {free:?}");
    assert!(mgr.held_surface_kinds().is_empty());

    assert!(mgr.release_startup_holds().is_empty());
    assert_eq!(generation(&mgr, HELD), started, "두 번 띄웠다");
    assert_eq!(
        generation(&mgr, FREE),
        free,
        "떠 있던 plugin 을 다시 띄웠다"
    );
    mgr.shutdown_all();
}

/// Given 미룬 plugin, When 요청별 기동·enable·파일 교체 끝의 기동, Then 뜨지 않고 실패로도 남지 않는다.
#[test]
fn no_start_path_gets_past_a_startup_hold() {
    let home = HomeEnvGuard::tasty_home();
    let mut mgr = booted(&home);
    assert!(!mgr.start_one_enabled(HELD));
    mgr.enable(HELD).expect("enable");
    assert!(
        !mgr.finish_file_swap(HELD)
            .expect("held swap is not a failure")
    );
    assert!(!mgr.is_running(HELD));
    assert_eq!(generation(&mgr, HELD), None);
    assert!(mgr.last_failure(HELD).is_none());

    assert_eq!(mgr.release_startup_holds(), [HELD]);
    assert!(mgr.is_running(HELD));
    mgr.shutdown_all();
}

/// Given 미룬 동안 끈 plugin, When 풀면, Then 뜨지 않고 다시 켜면 뜬다.
#[test]
fn a_plugin_disabled_during_its_startup_hold_stays_off() {
    let home = HomeEnvGuard::tasty_home();
    let mut mgr = booted(&home);
    mgr.disable(HELD).expect("disable");
    assert!(mgr.release_startup_holds().is_empty());
    assert!(!mgr.is_running(HELD));
    mgr.enable(HELD).expect("enable");
    assert!(mgr.is_running(HELD), "풀린 뒤 켰는데 뜨지 않았다");
    mgr.shutdown_all();
}

/// 등록 호출을 순서대로 기록한다.
#[derive(Default)]
struct RecordingRegistrar(std::sync::Mutex<Vec<(String, std::path::PathBuf)>>);

impl tasty_plugin_protocol::host_port::I18nNamespaceRegistrar for RecordingRegistrar {
    fn register(&self, namespace: &str, lang_dir: &Path) {
        self.0
            .lock()
            .unwrap()
            .push((namespace.to_string(), lang_dir.to_path_buf()));
    }
    fn unregister(&self, _namespace: &str) {}
}

/// Given 미룬 동안 다른 디렉터리의 새 판으로 바뀐 plugin, When 풀면, Then 새 판의 번역을 등록하고 띄운다.
#[test]
fn releasing_a_startup_hold_registers_the_replaced_package_translations() {
    let home = HomeEnvGuard::tasty_home();
    let mut mgr = booted(&home);
    let registrar = Arc::new(RecordingRegistrar::default());
    mgr.set_i18n_registrar(registrar.clone());
    let mut package = mgr
        .packages()
        .iter()
        .find(|p| p.manifest.id == HELD)
        .expect("held package")
        .clone();
    let old = package.dir.clone();
    package.dir = home.path().join_local("replaced").join_local(HELD);
    std::fs::create_dir_all(package.dir.parent().unwrap()).expect("replacement root");
    std::fs::rename(&old, &package.dir).expect("move the package");
    let lang = package.dir.join_local(&package.manifest.lang_dir);
    mgr.replace_committed_package(HELD, Some(package));
    assert!(registrar.0.lock().unwrap().is_empty());

    assert_eq!(mgr.release_startup_holds(), [HELD]);
    assert_eq!(*registrar.0.lock().unwrap(), vec![(HELD.to_string(), lang)]);
    assert!(mgr.is_running(HELD));
    mgr.shutdown_all();
}

/// Given 실행 파일이 없는 미룬 plugin, When 풀면, Then 부팅 기동처럼 재시도를 예약한다.
#[test]
fn a_failed_start_after_a_startup_hold_is_retried() {
    let home = HomeEnvGuard::tasty_home();
    let mut mgr = booted(&home);
    std::fs::remove_file(
        home.path()
            .join_local("plugins")
            .join_local(HELD)
            .join_local("entry.sh"),
    )
    .expect("remove entry");
    assert_eq!(mgr.release_startup_holds(), [HELD]);
    assert!(!mgr.is_running(HELD));
    assert!(mgr.awaits_respawn_retry(HELD));
    mgr.shutdown_all();
}
