//! mirror 로 보낼 사본의 크기 제한과 뺄 값. task 실행의 사본은 `TaskRunCard::for_remote` 의 시험이 본다.

use super::*;
use crate::runtime::workflow_query::fixtures::{host, run, slot};

#[test]
fn a_remote_copy_leaves_out_run_inputs_and_job_results() {
    let mut sent = run("r1", vec![("build", vec![slot("a", None)])]);
    sent.inputs = serde_json::json!({"token": "secret"});
    sent.jobs[0].result = Some(serde_json::json!("secret"));
    let copy = host(vec![sent], Vec::new()).for_remote().expect("copy");
    assert!(copy.runs[0].inputs.is_null());
    assert_eq!(copy.runs[0].jobs[0].result, None);
    assert_eq!(copy.runs[0].jobs[0].slots[0].id, "a");
}

#[test]
fn a_host_with_too_many_slots_is_refused_whole() {
    let slots = |n: usize| (0..n).map(|i| slot(&format!("s{i}"), None)).collect();
    let read = |n| host(vec![run("r1", vec![("build", slots(n))])], Vec::new()).for_remote();
    assert!(read(MAX_NODES).is_ok());
    assert_eq!(read(MAX_NODES + 1), Err(Gap::Limit));
}

/// 고정한 판의 정의를 읽고, 사본에서는 명령의 인자를 뺀다. 읽지 못한 정의는 비운다.
#[test]
fn a_slot_without_a_task_run_gets_the_pinned_definition() {
    use tasty_agent::task_def::files;
    let folder = tempfile::tempdir().unwrap();
    let content = serde_json::json!({"command": {"kind": "run", "command": ["deploy", "secret"]}});
    let stored = files::save(folder.path(), Some("deploy"), &content).unwrap();
    let pinned = PinnedTask {
        task_id: stored.id.clone(),
        version: stored.version.clone(),
    };
    let key = def_key(&pinned);
    let mut waiting = slot("a", None);
    waiting.work = SlotWork::Task(pinned);
    let read = host(
        vec![run(
            "r1",
            vec![("build", vec![waiting, slot("gone", None)])],
        )],
        Vec::new(),
    )
    .with_task_defs(Some(folder.path()));
    assert_eq!(read.task_defs.keys().collect::<Vec<_>>(), [&key]);
    assert_eq!(read.task_defs[&key].command_text, "deploy secret");
    let sent = read.for_remote().expect("copy");
    assert_eq!(sent.task_defs[&key].command_text, "deploy");
}
