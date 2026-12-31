//! `agent.task_answer` — 답이 human_input task 를 끝내고, 받지 않은 답은 사유와 함께 `-32025` 다.

use serde_json::{Value, json};
use tasty_ipc::caller::CallerContext;
use tasty_ipc::protocol::JsonRpcResponse;

use super::host::{Host, WS, ok, refused};
use super::workflow_run_ipc_tests::runner_warnings;

/// human_input task 를 `running` 으로 만든 호스트와 그 task 실행.
fn waiting(command: Value) -> (Host, String) {
    let mut host = Host::new();
    let task_run = host.task_run(json!({ "command": command }));
    host.start(&task_run);
    (host, task_run)
}

fn answer(host: &mut Host, task_run: &str, wait: &str, extra: Value) -> JsonRpcResponse {
    let mut params = json!({"id": task_run, "wait_id": wait});
    if let (Some(params), Value::Object(extra)) = (params.as_object_mut(), extra) {
        params.extend(extra);
    }
    host.call("agent.task_answer", params)
}

fn card(host: &mut Host, task_run: &str) -> Value {
    host.ok("agent.task_get", json!({ "id": task_run }))["task"].clone()
}

/// 닫힌 대기의 기록.
fn closed(host: &Host, task_run: &str) -> Value {
    let id = task_run.to_string();
    let task = host.store(|s| s.get(WS, &id)).expect("read").expect("task");
    json!(task.attempt.expect("attempt").input_waits_closed[0])
}

fn choices() -> Value {
    json!({"kind": "human_input", "prompt": "Ship it?",
        "choices": [{"key": "pass"}, {"key": "revise"}]})
}

#[test]
fn an_answer_ends_the_task_and_a_second_answer_is_refused_with_the_recorded_one() {
    let (mut host, task_run) = waiting(choices());

    let given = json!({"choice": "pass", "comment": "ok"});
    let answered = ok(answer(&mut host, &task_run, "1.1", given.clone()));
    assert_eq!(answered["answer"], given);
    assert_eq!(answered["wait_id"], "1.1");
    assert_eq!(answered["task"]["state"]["kind"], "succeeded");
    assert_eq!(card(&mut host, &task_run)["state"]["kind"], "succeeded");

    let again = answer(&mut host, &task_run, "1.1", json!({"choice": "revise"}));
    let (code, data) = refused(again);
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "already_answered");
    assert_eq!(data["answer"], given);
    assert_eq!(data["by"], json!({"kind": "user"}));
}

#[test]
fn every_read_shows_what_the_wait_asks_and_the_command_that_answers_it() {
    let (mut host, task_run) = waiting(choices());
    let command =
        format!("tasty agent task-answer --id {task_run} --wait-id 1.1 --choice <pass|revise>");

    let got = card(&mut host, &task_run);
    let listed = host.ok("agent.task_list", json!({}))["tasks"][0].clone();
    let workflows = host.ok("agent.workflow_list", json!({"include_tasks": true}));
    let run = workflows["workflows"][0]["run_id"].clone();
    let workflow = host.ok("agent.workflow_get", json!({ "run_id": run }));
    for card in [
        &got,
        &listed,
        &workflows["task_runs"][&task_run],
        &workflow["task_runs"][&task_run],
    ] {
        let wait = &card["input_wait"];
        assert_eq!(wait["prompt"], "Ship it?", "{card}");
        assert_eq!(wait["wait_id"], "1.1");
        assert_eq!(wait["choices"], choices()["choices"]);
        assert_eq!(card["answer_command"], json!(command));
    }

    // 답한 뒤에는 표시가 사라진다.
    ok(answer(
        &mut host,
        &task_run,
        "1.1",
        json!({"choice": "pass"}),
    ));
    let got = card(&mut host, &task_run);
    assert_eq!(got.get("input_wait"), None);
    assert_eq!(got.get("answer_command"), None);
}

#[test]
fn refused_answers_carry_the_reason_and_write_nothing() {
    let (mut host, task_run) = waiting(choices());

    // 인자 모양: 둘 중 정확히 하나.
    for extra in [json!({}), json!({"answer": "x", "choice": "pass"})] {
        assert_eq!(
            refused(answer(&mut host, &task_run, "1.1", extra)).0,
            -32602
        );
    }
    for (wait, extra, reason) in [
        ("1.1", json!({"choice": "maybe"}), "invalid_answer"),
        ("1.1", json!({"answer": "pass"}), "invalid_answer"),
        ("9.9", json!({"choice": "pass"}), "not_waiting"),
    ] {
        let (code, data) = refused(answer(&mut host, &task_run, wait, extra));
        assert_eq!((code, &data["reason"]), (-32025, &json!(reason)));
    }

    host.ok("agent.task_cancel", json!({ "id": task_run }));
    let late = answer(&mut host, &task_run, "1.1", json!({"choice": "pass"}));
    let (code, data) = refused(late);
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "wait_closed");
    assert_eq!(data["closed"], "cancelled");
}

#[test]
fn an_answer_past_the_deadline_fails_the_task_and_says_so() {
    let mut command = choices();
    // Running 전이를 시각 1 로 썼으므로 기한은 2 다. 지금 시각은 그보다 늦다.
    command["timeout_ms"] = json!(1);
    let (mut host, task_run) = waiting(command);

    let late = answer(&mut host, &task_run, "1.1", json!({"choice": "pass"}));
    let (code, data) = refused(late);
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "wait_closed");
    assert_eq!(data["closed"], "input_timeout");

    let got = card(&mut host, &task_run);
    assert_eq!(got["state"]["kind"], "failed", "{got}");
    assert_eq!(got["wait_closed"], "input_timeout");
}

#[test]
fn the_answerer_is_recorded_from_the_caller() {
    let (mut host, task_run) =
        waiting(json!({"kind": "human_input", "prompt": "Anything to add?"}));
    let plugin = CallerContext::Plugin {
        plugin_id: "reviewer".into(),
    };
    let params = json!({"id": task_run, "wait_id": "1.1", "answer": {"note": "none"}});
    ok(host.send(&plugin, "agent.task_answer", params, None));
    let closed = closed(&host, &task_run);
    assert_eq!(closed["closed"], "answered");
    assert_eq!(
        closed["by"],
        json!({"kind": "agent", "id": "plugin:reviewer"})
    );
    assert_eq!(closed["answer"], json!({"note": "none"}));
}

/// 러너가 회차 토큰 `t0k` 를 내고 시작한 run task.
fn running_run() -> (Host, String) {
    let mut host = Host::new();
    let task_run = host.task_run(super::host::plain());
    let token = tasty_agent::task::report::ReportToken {
        attempt: 1,
        token: "t0k".into(),
    };
    host.store(|s| s.issue_report_token(WS, &task_run, token))
        .expect("token");
    host.start(&task_run);
    (host, task_run)
}

#[test]
fn a_run_task_opens_a_wait_with_its_address_and_reads_the_answer_from_the_wait_state() {
    let (mut host, task_run) = running_run();
    let address = format!("{task_run}.1.t0k");
    let state = |host: &mut Host, wait: &str| {
        let params = json!({"id": task_run, "wait_id": wait});
        host.ok("agent.task_input_state", params)
    };

    let asked = json!({"address": address, "prompt": "Deploy?",
        "choices": [{"key": "yes"}, {"key": "no", "label": "Not now"}]});
    assert_eq!(
        host.ok("agent.task_await_input", asked),
        json!({"id": task_run, "wait_id": "1.1", "opened": true})
    );
    assert_eq!(state(&mut host, "1.1")["status"], "open");
    let got = card(&mut host, &task_run);
    assert_eq!(got["input_wait"]["source"], "declared");
    let command =
        format!("tasty agent task-answer --id {task_run} --wait-id 1.1 --choice <yes|no>");
    assert_eq!(got["answer_command"], json!(command));

    let answered = ok(answer(&mut host, &task_run, "1.1", json!({"choice": "no"})));
    assert_eq!(answered["task"]["state"]["kind"], "running");
    let closed = state(&mut host, "1.1");
    assert_eq!(closed["status"], "closed");
    assert_eq!(closed["closed"], "answered");
    assert_eq!(closed["answer"], json!({"choice": "no"}));
    assert_eq!(closed["by"], json!({"kind": "user"}));

    // 취소로 닫힌 다음 대기와, 없는 대기.
    let again = json!({"address": address, "prompt": "Again?"});
    host.ok("agent.task_await_input", again);
    host.ok("agent.task_cancel", json!({ "id": task_run }));
    let cancelled = state(&mut host, "1.2");
    assert_eq!(cancelled["status"], "closed");
    assert_eq!(cancelled["closed"], "cancelled");
    assert_eq!(state(&mut host, "9.9")["status"], "superseded");
}

#[test]
fn a_declaration_with_a_wrong_address_or_content_is_refused_with_the_reason() {
    let (mut host, task_run) = running_run();
    let address = format!("{task_run}.1.t0k");
    for params in [
        json!({"prompt": "?"}),
        json!({"address": "not-an-address", "prompt": "?"}),
        // report 주소는 부분이 하나 더 있다.
        json!({"address": format!("{address}.run"), "prompt": "?"}),
        json!({ "address": address }),
        json!({"address": address, "prompt": "?", "choices": "yes"}),
    ] {
        let (code, _) = host.refused("agent.task_await_input", params);
        assert_eq!(code, -32602);
    }
    for (params, reason) in [
        (
            json!({"address": format!("{task_run}.1.other"), "prompt": "?"}),
            "stale_attempt",
        ),
        (
            json!({"address": address, "prompt": "?", "choices": []}),
            "invalid_wait",
        ),
    ] {
        let (code, data) = host.refused("agent.task_await_input", params);
        assert_eq!((code, &data["reason"]), (-32025, &json!(reason)));
    }

    let first = json!({"address": address, "prompt": "First?"});
    host.ok("agent.task_await_input", first.clone());
    assert_eq!(host.ok("agent.task_await_input", first)["opened"], false);
    let second = json!({"address": address, "prompt": "Second?"});
    let (code, data) = host.refused("agent.task_await_input", second);
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "input_wait_open");
    assert_eq!(data["wait_id"], "1.1");
}

/// `running` 인 agent task. 러너가 지시를 보낸 뒤처럼 세션 7 을 회차에 묶는다.
fn running_agent() -> (Host, String) {
    tasty_test_support::namespace_owners::publish_fixture();
    let mut host = Host::new();
    let task_run = host.task_run(json!({"command": {"kind": "agent", "provider": "claude",
        "session": {"kind": "existing", "surface_id": 7}, "instruction": "review"},
        "output_schema": {"type": "enum", "values": ["approve", "revise"]}}));
    host.start(&task_run);
    let binding = tasty_task_runtime::agent_turns::TurnBinding::new(
        task_run.clone(),
        format!("{task_run}#1"),
        "claude".into(),
        "tok".into(),
        true,
    );
    host.core
        .tasks
        .agent_turns()
        .bind(7, binding)
        .expect("bind");
    (host, task_run)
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

#[test]
fn an_agent_task_opens_a_wait_with_its_attempt_token_and_cannot_submit_while_it_is_open() {
    let (mut host, task_run) = running_agent();
    let attempt = format!("{task_run}#1");
    let declared = |attempt: &str, token: &str| {
        json!({"id": task_run, "attempt_id": attempt, "token": token,
            "prompt": "Approve the rename?"})
    };

    // 회차·토큰 검사는 제출과 같고 같은 코드로 거절한다.
    for (params, reason) in [
        (declared(&attempt, "nope"), "wrong_token"),
        (declared(&format!("{task_run}#2"), "tok"), "stale_attempt"),
    ] {
        let (code, data) = host.refused("agent.task_await_input", params);
        assert_eq!((code, &data["reason"]), (-32018, &json!(reason)));
    }
    // 그 세션이 아닌 agent 의 선언.
    let good = declared(&attempt, "tok");
    let other = session("claude_s8");
    let refusal = refused(host.send(&other, "agent.task_await_input", good.clone(), None));
    assert_eq!(refusal.1["reason"], "not_the_session");
    let noted = |host: &Host| host.core.tasks.agent_turns().get(7).expect("bound").input;
    assert!(noted(&host).is_none());

    assert_eq!(host.ok("agent.task_await_input", good)["wait_id"], "1.1");
    assert_eq!(noted(&host).expect("noted on the turn").wait_id, "1.1");
    let got = card(&mut host, &task_run);
    assert_eq!(got["input_wait"]["source"], "declared");

    // 대기가 열려 있는 동안의 제출은 거절된다.
    let result = json!({"id": task_run, "attempt_id": attempt, "token": "tok",
        "output": "approve"});
    let (code, data) = host.refused("agent.task_submit_result", result);
    assert_eq!((code, &data["reason"]), (-32018, &json!("input_wait_open")));

    // 선언한 세션은 자기 대기에 답하지 못한다. 다른 호출자는 답한다. 세션 연결은 러너가 poll 에서
    // 기록하므로 여기서는 저장소에 직접 둔다.
    let link = tasty_agent::task::AgentLink {
        provider: "claude".into(),
        surface_id: 7,
        awaiting_input_since: None,
    };
    host.store(|s| s.set_agent_link(WS, &task_run, &attempt, link))
        .expect("link");
    let params = json!({"id": task_run, "wait_id": "1.1", "answer": "yes"});
    let own = session("claude_s7");
    let (code, data) = refused(host.send(&own, "agent.task_answer", params.clone(), None));
    assert_eq!((code, &data["reason"]), (-32025, &json!("self_answer")));
    let answered = host.ok("agent.task_answer", params);
    assert_eq!(answered["task"]["state"]["kind"], "running");
}

#[test]
fn the_open_questions_name_the_workflow_place_and_leave_when_answered() {
    let (mut host, task_run) = waiting(choices());
    let run = host.ok("agent.workflow_list", json!({}))["workflows"][0]["run_id"].clone();

    let listed = host.ok("agent.task_questions", json!({}));
    assert_eq!(listed["total"], 1);
    let question = &listed["questions"][0];
    assert_eq!(question["run_id"], json!(task_run));
    assert_eq!(question["workspace_id"], WS);
    assert_eq!(question["workflow_run_id"], run);
    let run_id = run.as_str().expect("run id");
    let slots_of = |job: &str| {
        let jobs = host.run(run_id).jobs;
        let job = jobs.into_iter().find(|j| j.id == job).expect("the job");
        job.slots.into_iter().filter_map(|s| s.task_run)
    };
    let job = question["job"].as_str().expect("job");
    assert!(slots_of(job).any(|run| run == task_run));
    let asked = &question["awaiting_input"];
    assert_eq!(asked["prompt"], "Ship it?");
    assert_eq!(asked["choices"], choices()["choices"]);
    assert_eq!(
        asked["answer_command"],
        json!(format!(
            "tasty agent task-answer --id {task_run} --wait-id 1.1 --choice <pass|revise>"
        ))
    );

    let of = |host: &mut Host, workspace: Value| {
        host.ok("agent.task_questions", json!({ "workspace_id": workspace }))["total"].clone()
    };
    assert_eq!(of(&mut host, json!(WS)), 1);
    assert_eq!(of(&mut host, json!(999)), 0);
    let wrong = host.refused("agent.task_questions", json!({"workspace_id": "one"}));
    assert_eq!(wrong.0, -32602);

    ok(answer(
        &mut host,
        &task_run,
        "1.1",
        json!({"choice": "pass"}),
    ));
    assert_eq!(
        host.ok("agent.task_questions", json!({})),
        json!({"total": 0, "questions": []})
    );
}

fn assigned_params() -> Value {
    json!({"workflow":{"contract_version":2, "local":true, "answerer":"review", "jobs":[
        {"id":"main","graph":{"tasks":[{"id":"ask","task":{"command":choices()}}]}}
    ]}, "answerers":{"review":{"provider":"claude","surface_id":9}}, "answer_handoff_ms":321})
}

fn assigned_wait() -> (Host, String) {
    tasty_test_support::namespace_owners::publish_fixture();
    let mut host = Host::new();
    let submitted = host.ok("agent.workflow_submit", assigned_params());
    let id = submitted["run_id"].as_str().unwrap();
    let run = host.run(id);
    assert_eq!(run.answerer.as_deref(), Some("review"));
    assert_eq!(run.answering.handoff_after_ms, Some(321));
    let task = host.requested(id, "ask");
    host.start(&task);
    (host, task)
}

#[test]
fn an_assigned_session_answers_through_the_normal_answer_path() {
    let (mut host, task) = assigned_wait();
    let list = host.ok("agent.task_questions", json!({}));
    assert_eq!(
        list["questions"][0]["owner"],
        json!({"kind":"agent","role":"review","id":"claude_s9","surface_id":9})
    );
    let params = json!({"id":task,"wait_id":"1.1","choice":"pass"});
    ok(host.send(&session("claude_s9"), "agent.task_answer", params, None));
    assert_eq!(
        closed(&host, &task)["by"],
        json!({"kind":"agent","id":"claude_s9"})
    );
}

#[test]
fn handoff_checks_the_session_and_preserves_the_first_reason() {
    let (mut host, task) = assigned_wait();
    let method = "agent.task_handoff";
    let mut params = json!({"id":task,"wait_id":"1.1","reason":" "});
    assert_eq!(host.refused(method, params.clone()).0, -32602);
    params["reason"] = json!("needs a signature");
    for other in ["claude_s8", "codex_s9", "plugin:other"] {
        let (code, data) = refused(host.send(&session(other), method, params.clone(), None));
        assert_eq!(code, -32025);
        assert_eq!(data["reason"], "not_the_answerer");
    }
    let sent = ok(host.send(&session("claude_s9"), method, params.clone(), None));
    assert_eq!(sent["handed_over"], true);
    params["reason"] = json!("again");
    assert_eq!(host.ok(method, params.clone())["handed_over"], false);
    let list = host.ok("agent.task_questions", json!({}));
    let question = &list["questions"][0];
    assert_eq!(question["owner"], json!({"kind":"user"}));
    let handoff = &question["awaiting_input"]["handoff"];
    assert_eq!(handoff["reason"], "handed_over");
    assert_eq!(handoff["role"], "review");
    assert_eq!(handoff["note"], "needs a signature");
    assert_eq!(handoff["by"], json!({"kind":"agent","id":"claude_s9"}));
    ok(answer(&mut host, &task, "1.1", json!({"choice":"pass"})));
    assert_eq!(
        host.refused(method, params.clone()).1["reason"],
        "wait_closed"
    );
    let (mut host, plain) = waiting(choices());
    params["id"] = json!(plain);
    assert_eq!(
        host.refused(method, params.clone()).1["reason"],
        "not_assigned"
    );
    params["wait_id"] = json!("1.9");
    assert_eq!(host.refused(method, params).1["reason"], "not_waiting");
}

#[test]
fn only_local_submissions_bind_answerers_and_the_delay_must_be_positive() {
    tasty_test_support::namespace_owners::publish_fixture();
    let mut host = Host::new();
    let method = "agent.workflow_submit";
    let mut from_below = assigned_params();
    from_below["from_below"] = json!("key");
    assert_eq!(host.refused(method, from_below).0, -32602);
    let mut remote = assigned_params();
    remote["workflow"]["local"] = json!(false);
    let (code, data) = host.refused(method, remote);
    assert_eq!(code, -32602);
    assert_eq!(data["location"], "/answerers");
    for bad in [
        json!(null),
        json!([]),
        json!({"review":["claude",9]}),
        json!({"review":{"provider":"claude","surface_id":"9"}}),
        json!({"review":{"surface_id":9}}),
        json!({"Review":{"provider":"claude","surface_id":9}}),
        json!({"review":{"provider":"missing","surface_id":1}}),
    ] {
        let mut params = assigned_params();
        params["answerers"] = bad;
        assert_eq!(host.refused(method, params).0, -32602);
    }
    let mut params = assigned_params();
    assert_eq!(
        host.refused("agent.workflow_validate", params.clone()).0,
        -32602
    );
    for delay in [json!(0), json!(-1), json!(1.5), json!("1"), json!(null)] {
        params["answer_handoff_ms"] = delay;
        let (code, data) = host.refused(method, params.clone());
        assert_eq!(code, -32602);
        assert_eq!(data["location"], "/answer_handoff_ms");
    }
    let unbound = host.ok(method, json!({"workflow":params["workflow"]}));
    let warnings = unbound["warnings"].as_array().expect("warnings");
    let review = warnings
        .iter()
        .filter(|w| w.as_str().unwrap().contains("answerer 'review'"));
    assert_eq!(review.count(), 1);
    assert_eq!(runner_warnings(&unbound).count(), 1);
}

#[cfg(feature = "gui")]
#[test]
fn workflow_drawer_writes_the_choice_as_the_user() {
    use crate::app::services::task_answer;
    use tasty_agent::task::input_wait::Responder;
    let (host, id) = waiting(choices());
    let (_, mut session) = crate::state::tests::test_state();
    let (reply, rx) = std::sync::mpsc::channel();
    let req = task_answer::request(
        "1.1".into(),
        Some("pass".into()),
        Some("ok".into()),
        None,
        Responder::User,
        None,
    );
    task_answer::submit(
        &host.core,
        session.borrow_mut().task_scope,
        id.clone(),
        req,
        reply,
    );
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .expect("reply")
        .expect("accepted");
    let wait = closed(&host, &id);
    assert_eq!(wait["by"], json!({"kind":"user"}));
    assert_eq!(wait["answer"], json!({"choice":"pass","comment":"ok"}));
}

#[test]
fn workflow_answer_preserves_the_master_responder_and_leaf_refusals() {
    let (mut host, task) = waiting(choices());
    let run = host.ok("agent.workflow_list", json!({}))["workflows"][0]["run_id"].clone();
    let by = json!({"kind":"agent","id":"claude_s7"});
    let method = "agent.workflow_answer";
    let mut params = json!({"run_id":run,"slot":"task","by":by,"wait_id":"1.1","choice":"no"});
    let (code, data) = host.refused(method, params.clone());
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "invalid_answer");
    params["choice"] = json!("pass");
    assert_eq!(host.ok(method, params.clone())["answer"]["choice"], "pass");
    assert_eq!(closed(&host, &task)["by"], by);
    let (code, data) = host.refused(method, params);
    assert_eq!(code, -32025);
    assert_eq!(data["reason"], "already_answered");
    assert_eq!(data["by"], by);
}

#[test]
fn workflow_answer_errors_name_the_master_wait_or_the_transport_failure() {
    use super::input_wait::network_error;
    use crate::app::services::task_answer::for_master;
    use tasty_network_nodes::placement::Failure;
    for (failure, reason) in [
        (Failure::NotSent("down".into()), "not_sent"),
        (Failure::NoAnswer("lost".into()), "no_answer"),
    ] {
        let (code, data) = refused(network_error(json!(1), failure));
        assert_eq!(code, -32603);
        assert_eq!(data["reason"], reason);
    }
    let f = Failure::Answered {
        code: -32025,
        message: "closed".into(),
        data: Some(json!({
            "task_id":"leaf","wait_id":"1.1","reason":"wait_closed","closed":"input_timeout"
        })),
    };
    let (code, data) = refused(network_error(
        json!(1),
        for_master(f, "master", "1:build/1.1"),
    ));
    assert_eq!(code, -32025);
    assert_eq!(
        data,
        json!({"task_id":"master","wait_id":"1:build/1.1","reason":"wait_closed","closed":"input_timeout"})
    );
}
