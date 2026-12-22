//! 같은 홈으로 다시 시작한 호스트가 저장된 구성을 복원하는지 실제 프로세스로 확인한다.
//!
//! 호스트는 정리할 틈 없이 끝낸다. 구조 변경은 요청에 답하기 전에 저장되므로 답을 받은 구성은 다시
//! 시작한 뒤에도 있어야 한다.

use super::*;
#[cfg(not(feature = "gui"))]
use common::spawn_diag::{self, ChildReaper, StderrCapture};
use machines_recovery::{Host, eventually, start_runner, task_state};
use tasty_utils::local_path::LocalPathExt as _;

/// 목록의 각 줄에서 고른 칸만 남긴다. id 순으로 정렬해 순서가 달라도 같은 구성으로 본다.
fn rows(host: &Host, method: &str, fields: &[&str]) -> Vec<Value> {
    let list = host.call(method, json!({}));
    let mut rows: Vec<Value> = list
        .as_array()
        .unwrap_or_else(|| panic!("{method}: {list}"))
        .iter()
        .map(|row| {
            fields
                .iter()
                .map(|field| ((*field).to_string(), row[*field].clone()))
                .collect::<serde_json::Map<_, _>>()
                .into()
        })
        .collect();
    rows.sort_by_key(|row: &Value| row["id"].as_u64());
    rows
}

fn workspaces(host: &Host) -> Vec<Value> {
    rows(host, "workspace.list", &["id", "name"])
}

fn create_workspace(host: &Host, name: &str) -> u64 {
    host.call("workspace.create", json!({"name":name}))["id"]
        .as_u64()
        .expect("workspace id")
}

fn restart(host: &mut Host) {
    host.crash();
    host.boot();
}

fn set_restore_layout(host: &Host, on: bool) {
    let config = host.tasty_home().join_local("config.toml");
    let text = std::fs::read_to_string(&config).expect("config");
    let (from, to) = if on {
        ("restore_layout = false", "restore_layout = true")
    } else {
        ("restore_layout = true", "restore_layout = false")
    };
    assert!(text.contains(from), "the config has no `{from}`: {text}");
    std::fs::write(&config, text.replace(from, to)).expect("config");
}

/// 다시 시작한 호스트는 첫 workspace 만이 아니라 모든 workspace 와 그 surface 를 같은 id 로 복원한다.
#[test]
fn a_restarted_host_restores_every_workspace_and_surface() {
    let mut host = Host::start();
    create_workspace(&host, "alpha");
    create_workspace(&host, "beta");
    let saved = workspaces(&host);
    let surfaces = rows(&host, "surface.list", &["id", "workspace_id"]);
    let panes = rows(&host, "pane.list", &["id", "workspace_id"]);
    assert_eq!(saved.len(), 3, "{saved:?}");
    assert_eq!(surfaces.len(), 3, "{surfaces:?}");

    restart(&mut host);

    eventually("every workspace is restored", || workspaces(&host) == saved);
    assert_eq!(
        rows(&host, "surface.list", &["id", "workspace_id"]),
        surfaces
    );
    assert_eq!(rows(&host, "pane.list", &["id", "workspace_id"]), panes);
    let slot = host.call("system.info", json!({}))["layout_slot"].clone();

    // 두 번째 재시작도 같은 슬롯에서 같은 구성을 복원한다.
    restart(&mut host);
    eventually("every workspace is restored again", || {
        workspaces(&host) == saved
    });
    assert_eq!(host.call("system.info", json!({}))["layout_slot"], slot);
}

/// 다시 시작한 뒤 runner 는 꺼져 있고, 돌던 task 는 사용자가 runner 를 켠 뒤에 결과 불명으로 끝난다.
/// 그 task 를 다시 실행하지 않는다.
#[test]
fn a_restarted_host_keeps_the_runner_off_and_does_not_run_the_task_again() {
    let mut host = Host::start();
    let ws = create_workspace(&host, "work");
    let marks = tempfile::tempdir().expect("marks");
    let dir = marks.path().to_str().expect("utf-8");
    // 시험이 중간에 끝나도 스크립트가 남지 않도록 반복에 상한(약 4분)을 둔다.
    let script = "echo run >> \"$0/runs\"; for i in $(seq 1 2400); do \
                  [ -e \"$0/go\" ] && exit 0; sleep 0.1; done; exit 1";
    let task = host.call(
        "agent.task_create",
        json!({"workspace_id":ws,"name":"long",
            "command":{"kind":"run","workspace_id":ws,"command":["sh","-c",script,dir]}}),
    )["id"]
        .as_str()
        .expect("task id")
        .to_string();
    let runs = || {
        std::fs::read_to_string(marks.path().join_local("runs"))
            .map_or(0, |text| text.lines().count())
    };
    start_runner(&|m, p| host.call(m, p), ws);
    eventually("the task runs", || {
        runs() == 1 && task_state(&|m, p| host.call(m, p), ws, &task) == "running"
    });

    restart(&mut host);

    eventually("the workspace is restored", || {
        workspaces(&host).iter().any(|row| row["id"] == ws)
    });
    let list = host.call("agent.task_list", json!({"workspace_id":ws}));
    assert_eq!(list["runner"]["running"], false, "{list}");
    assert_eq!(task_state(&|m, p| host.call(m, p), ws, &task), "running");

    // 명령의 프로세스는 호스트와 따로 살아 있을 수 있다. 끝나게 한 뒤에 결과를 본다.
    std::fs::write(marks.path().join_local("go"), "").expect("go");
    start_runner(&|m, p| host.call(m, p), ws);
    eventually("the outcome is unknown", || {
        task_state(&|m, p| host.call(m, p), ws, &task) == "unknown"
    });
    assert_eq!(runs(), 1);
}

/// `general.restore_layout` 을 끄면 저장된 구성을 복원하지 않고 workspace 하나로 시작한다.
#[test]
fn a_host_with_restore_turned_off_starts_without_the_saved_workspaces() {
    let mut host = Host::start();
    let alpha = create_workspace(&host, "alpha");
    assert_eq!(workspaces(&host).len(), 2);

    host.crash();
    set_restore_layout(&host, false);
    host.boot();

    let after = workspaces(&host);
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(after.iter().all(|row| row["id"] != alpha), "{after:?}");
}

/// 호스트를 띄워 실패로 끝나기를 기다리고 stderr 끝을 돌려준다. 준비를 알리는 포트 파일은 생기지 않아야 한다.
#[cfg(not(feature = "gui"))]
fn fails_to_start(host: &Host) -> String {
    let port_file = host.tasty_home().join_local("tasty.port");
    if port_file.exists() {
        std::fs::remove_file(&port_file).expect("old port file");
    }
    let child = spawn_diag::spawn_child(host.command()).expect("host");
    let mut child = ChildReaper::new(child);
    let mut stderr = StderrCapture::start(child.child().stderr.take(), 80);
    let mut status = None;
    eventually("the host gives up", || {
        status = child.child().try_wait().expect("wait");
        status.is_some()
    });
    let tail = stderr.tail_after_exit(Duration::from_secs(5));
    assert!(!status.expect("status").success(), "{tail}");
    assert!(!port_file.exists(), "the host announced readiness: {tail}");
    tail
}

/// 구조 저장 파일을 읽을 수 없으면 headless 는 시작하지 않고, 그 파일을 바꾸지 않는다. 파일을 되돌리면
/// 저장된 구성으로 다시 시작한다.
#[cfg(not(feature = "gui"))]
#[test]
fn a_host_does_not_start_on_an_unreadable_journal_and_leaves_the_file_alone() {
    let mut host = Host::start();
    create_workspace(&host, "alpha");
    let saved = workspaces(&host);
    host.crash();

    // 저장 파일과 그 보조 파일을 함께 옮겨 두고, 같은 자리에 읽을 수 없는 파일만 둔다.
    let structure = host.tasty_home().join_local("structure");
    let kept = host.tasty_home().join_local("structure.kept");
    let journal = structure.join_local("journal.db");
    std::fs::rename(&structure, &kept).expect("set the journal aside");
    std::fs::create_dir(&structure).expect("structure");
    let damaged = b"this is not a database".repeat(64);
    std::fs::write(&journal, &damaged).expect("damage the journal");

    let tail = fails_to_start(&host);
    assert_eq!(
        std::fs::read(&journal).expect("journal"),
        damaged,
        "the unreadable file was rewritten: {tail}"
    );

    std::fs::remove_dir_all(&structure).expect("drop the damaged copy");
    std::fs::rename(&kept, &structure).expect("put the journal back");
    host.boot();
    eventually("the saved workspaces are restored", || {
        workspaces(&host) == saved
    });
}

/// 첫 workspace 를 만들 수 없는 설정이면 headless 는 준비를 알리지 않고 실패로 끝난다. 임시 저장소로
/// 넘어가지 않는다. 설정을 되돌리면 다시 시작한다.
#[cfg(not(feature = "gui"))]
#[test]
fn a_host_that_cannot_create_its_first_workspace_does_not_start() {
    let mut host = Host::start();
    host.crash();
    // 저장된 구성이 없는 슬롯에서 시작하게 복원을 끈 채로 본다. 셸 자리에 디렉터리를 둔다.
    let config = host.tasty_home().join_local("config.toml");
    let usable = std::fs::read_to_string(&config).expect("config");
    let unusable: String = usable
        .lines()
        .map(|line| {
            if line.starts_with("shell = ") {
                format!("shell = {:?}\n", host.tasty_home())
            } else if line.starts_with("restore_layout = ") {
                "restore_layout = false\n".to_string()
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    assert_ne!(unusable, usable);
    std::fs::write(&config, unusable).expect("config");

    fails_to_start(&host);

    std::fs::write(&config, usable).expect("config");
    host.boot();
    assert_eq!(workspaces(&host).len(), 1);
}
