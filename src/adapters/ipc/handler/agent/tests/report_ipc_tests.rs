//! report append·조회가 IPC 로 오간다.

use serde_json::json;
use tasty_agent::task::report::ReportToken;
use tasty_ipc::caller::CallerContext;

use super::host::{Host, WS, ok, plain, refused};

/// 러너가 회차 토큰을 내고 시작한 task 실행. `(workflow 실행, task 실행)`.
fn started(host: &mut Host) -> (String, String) {
    let created = host.ok("agent.task_create", json!({ "task": plain() }));
    let run = created["run_id"].as_str().expect("run id").to_string();
    let task_run = host.requested(&run, "task");
    let token = ReportToken {
        attempt: 1,
        token: "t0k".into(),
    };
    host.store(|s| s.issue_report_token(WS, &task_run, token))
        .expect("token");
    host.start(&task_run);
    (run, task_run)
}

fn fail(host: &Host, task_run: &str) {
    let failed = tasty_agent::task::Completion::failed(None, "boom".into());
    let id = task_run.to_string();
    host.store(|s| s.complete(WS, &id, failed, 2))
        .expect("failed");
}

#[test]
fn a_running_attempt_takes_notes_by_its_address_and_the_workflow_report_shows_them() {
    let mut host = Host::new();
    let (run, task_run) = started(&mut host);
    let note = |address: &str| json!({"address": address, "text": "checked 3 files"});
    let address = format!("{task_run}.1.t0k.run");

    let stored = host.ok("agent.report_append", note(&address));
    assert_eq!(stored["result"], "stored", "{stored}");
    // 다른 토큰은 같은 회차라도 받지 않는다.
    let other = format!("{task_run}.1.other.run");
    let (code, data) = host.refused("agent.report_append", note(&other));
    assert_eq!((code, &data["reason"]), (-32018, &json!("token_mismatch")));
    let (code, _) = host.refused("agent.report_append", note("not an address"));
    assert_eq!(code, -32602);

    let report = host.ok("agent.workflow_report", json!({ "run_id": run }));
    assert_eq!(report["workflow"]["run_id"], json!(run), "{report}");
    let task = &report["tasks"][0];
    assert_eq!(
        (&task["job"], &task["slot"]),
        (&json!("task"), &json!("task"))
    );
    assert_eq!(task["auto"]["kind"], "run");
    let entry = &task["attempts"][0]["custom"]["entries"][0];
    assert_eq!(entry["text"], "checked 3 files");
    assert_eq!(entry["source"], "run");

    // 회차 하나만 고르려면 자리가 필요하다. 없는 자리는 거절한다.
    let (code, _) = host.refused(
        "agent.workflow_report",
        json!({"run_id": run, "attempt": 1}),
    );
    assert_eq!(code, -32602);
    let missing = json!({"run_id": run, "slot": "nope"});
    let (code, data) = host.refused("agent.workflow_report", missing);
    assert_eq!((code, &data["reason"]), (-32023, &json!("slot_not_found")));

    // 회차가 끝나면 주소가 닫힌다.
    fail(&host, &task_run);
    let (_, data) = host.refused("agent.report_append", note(&address));
    assert_eq!(data["reason"], "closed");
    assert_eq!(data["state"], "failed");
}

fn session(agent_id: &str) -> CallerContext {
    CallerContext::Agent {
        agent_id: agent_id.into(),
        permissions: std::sync::Arc::new(
            [tasty_plugin_manifest::Permission::AgentManage]
                .into_iter()
                .collect(),
        ),
    }
}

/// 세션 토큰의 agent 는 자기 세션에 지시를 보낸 회차에만 쓴다. 토큰이 맞아도 다른 세션은 거절한다.
#[test]
fn an_agent_session_writes_only_to_the_attempt_bound_to_its_session() {
    let mut host = Host::new();
    let (_, task_run) = started(&mut host);
    let note = json!({"address": format!("{task_run}.1.t0k.agent"), "text": "note"});
    let append = |host: &mut Host, caller: &CallerContext| {
        host.send(caller, "agent.report_append", note.clone(), None)
    };
    // 지시를 보낸 세션이 없으면 세션 호출은 받지 않는다.
    let (code, data) = refused(append(&mut host, &session("claude_s7")));
    assert_eq!((code, &data["reason"]), (-32018, &json!("not_the_session")));

    let binding = tasty_task_runtime::agent_turns::TurnBinding::new(
        task_run.clone(),
        tasty_agent::task::attempt::attempt_id(&task_run, 1),
        "claude".into(),
        "turn".into(),
        true,
    );
    host.core
        .tasks
        .agent_turns()
        .bind(7, binding)
        .expect("bind");
    let stored = ok(append(&mut host, &session("claude_s7")));
    assert_eq!(stored["result"], "stored");
    // 다른 세션은 주소의 토큰을 알아도 쓰지 못한다.
    let (_, data) = refused(append(&mut host, &session("claude_s8")));
    assert_eq!(data["reason"], "not_the_session");
    // 세션이 아닌 agent id 는 회차에 묶을 수 없다.
    assert_eq!(refused(append(&mut host, &session("child-1"))).0, -32001);
    // 사용자 CLI 는 토큰만 본다.
    ok(append(&mut host, &CallerContext::local()));

    // 끝난 회차에는 묶인 세션이라도 closed 로 거절된다.
    fail(&host, &task_run);
    let (_, data) = refused(append(&mut host, &session("claude_s7")));
    assert_eq!(data["reason"], "closed");
}
