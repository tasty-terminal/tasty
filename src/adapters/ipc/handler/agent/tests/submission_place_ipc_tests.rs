//! 제출이 이 머신에서 도는지, 머신을 골라 맡기는지, 넘어가는지.

use std::sync::Arc;

use serde_json::{Value, json};
use tasty_agent::TaskCommand;
use tasty_agent::task::placed::RUN_METHOD;
use tasty_ipc::caller::CallerContext;
use tasty_network_nodes::submit::{HandError, Stand};

use super::host::{Host, ok, refused};
use crate::adapters::test::submissions::FakeSubmissions;
use crate::app::services::workflows::submission::{Origin, Outcome, Submitter};

fn host() -> (Host, Arc<FakeSubmissions>) {
    let mut host = Host::new();
    let submissions = Arc::new(FakeSubmissions::default());
    host.core.submissions = submissions.clone();
    (host, submissions)
}

fn echo(text: &str) -> Value {
    json!({"command": {"kind": "run", "command": ["echo", text]}})
}

fn one(task: Value) -> Value {
    json!({"contract_version": 2, "name": "one", "jobs": [
        {"id": "main", "graph": {"tasks": [{"id": "a", "task": task}]}}]})
}

fn submit(host: &mut Host, workflow: &Value, key: Option<&str>) -> Value {
    let params = json!({ "workflow": workflow });
    let caller = CallerContext::local();
    ok(host.send(&caller, "agent.workflow_submit", params, key))
}

fn runs(host: &mut Host) -> Value {
    host.ok("agent.workflow_list", json!({}))["total"].clone()
}

/// 실행 `run` 의 자리 `slot` 이 머신을 골라 맡기는 실행인가.
fn placed(host: &Host, run: &Value, slot: &str) -> bool {
    let task_run = host.requested(run["run_id"].as_str().expect("a run"), slot);
    let task = host.store(|s| s.get(super::host::WS, &task_run));
    let task = task.expect("memory").expect("the task run");
    matches!(task.command, TaskCommand::Custom { ref ipc_method, .. } if ipc_method == RUN_METHOD)
}

/// 같은 정의를 네 처지에서 낸다.
#[test]
fn where_a_submission_runs_follows_the_machine_and_the_declaration() {
    let plain = one(echo("a"));
    let mut local = plain.clone();
    local["local"] = json!(true);

    for stand in [Stand::Master, Stand::Member, Stand::Alone] {
        let (mut host, submissions) = host();
        submissions.stands(Ok(stand));
        // 멱등 답은 프로세스 전체가 함께 들고 있어 키를 겹치지 않게 한다.
        let (given, other) = (format!("given-{stand:?}"), format!("other-{stand:?}"));
        submissions.entrust(&given);
        // 네트워크가 맡긴 것과 `local` 은 어느 머신에서나 그 자리에서 돈다.
        let entrusted = submit(&mut host, &plain, Some(&given));
        assert!(!placed(&host, &entrusted, "a"), "{stand:?}");
        let stays = submit(&mut host, &local, None);
        assert!(!placed(&host, &stays, "a"), "{stand:?}");
        assert_eq!(runs(&mut host), 2);
        assert!(submissions.items().is_empty());

        let answer = submit(&mut host, &plain, Some(&other));
        if stand == Stand::Master {
            assert!(placed(&host, &answer, "a"));
            assert_eq!(runs(&mut host), 3);
            assert!(submissions.items().is_empty());
        } else {
            let expected = json!({
                "handed_over": {"origin": "this-machine", "seq": 1},
                "in_network": stand == Stand::Member, "request_key": other, "name": "one",
                "warnings": [], "jobs": [{"id": "main", "slots": ["a"]}]});
            assert_eq!(answer, expected);
            assert_eq!(runs(&mut host), 2);
            assert_eq!(submissions.items().len(), 1);
        }
    }
}

/// 모으는 자리는 실행을 만든 마스터가 직접 돌린다.
#[test]
fn a_master_runs_a_reduce_task_itself() {
    let (mut host, submissions) = host();
    submissions.stands(Ok(Stand::Master));
    let mut workflow = one(echo("a"));
    let pick = json!({"id": "pick",
        "task": {"command": {"kind": "reduce", "strategy": {"kind": "first_success"}}},
        "bindings": {"records": {"literal": []}}});
    let slots = workflow.pointer_mut("/jobs/0/graph/tasks").expect("slots");
    slots.as_array_mut().expect("a list").push(pick);
    let run = submit(&mut host, &workflow, None);
    assert!(placed(&host, &run, "a"));
    assert!(!placed(&host, &run, "pick"));
}

/// 다른 머신에는 이 머신의 task 저장소가 없다.
#[test]
fn a_submission_handed_over_carries_the_content_of_every_stored_task() {
    let (mut host, submissions) = host();
    let mut content = echo("stored");
    content["name"] = json!("Stored");
    let mut made = content.clone();
    made["local"] = json!(false);
    let stored = |host: &Host, content: &Value| {
        use tasty_workflow::TaskRuns as _;
        host.core.workflows.tasks.save(content).expect("a task")
    };
    let (first, second) = (stored(&host, &content), stored(&host, &made));
    let mut child = one(json!(second));
    child["name"] = json!("child");
    let mut workflow = one(json!(first));
    let slots = workflow.pointer_mut("/jobs/0/graph/tasks").expect("slots");
    let slots = slots.as_array_mut().expect("a list");
    slots.push(json!({"id": "sub", "call": {"definition": child, "job": "main"}}));
    slots.push(json!({"id": "named", "use": "declared"}));
    workflow["tasks"] = json!({"declared": echo("written")});

    submit(&mut host, &workflow, None);
    let items = submissions.items();
    let sent = &items[0].workflow;
    let at = "/jobs/0/graph/tasks";
    assert_eq!(sent.pointer(&format!("{at}/0/task")), Some(&content));
    let nested = format!("{at}/1/call/definition{at}/0/task");
    assert_eq!(sent.pointer(&nested), Some(&made));
    assert_eq!(sent["tasks"], workflow["tasks"]);
    for id in [&first, &second] {
        assert!(!sent.to_string().contains(id.as_str()), "{sent}");
    }

    // 넘긴 정의만으로 다른 머신이 실행을 만든다.
    let (mut master, there) = self::host();
    there.stands(Ok(Stand::Master));
    let run = submit(&mut master, sent, None);
    assert!(placed(&master, &run, "a"));
}

#[test]
fn the_same_key_is_one_item_and_a_missing_key_is_made() {
    let (mut host, submissions) = host();
    let workflow = one(echo("a"));
    // 멱등 답을 거치지 않는, 다시 켠 호스트의 제출과 같다.
    let hand_over = || {
        let (submitter, workflow) = (Submitter::new(&host.core), workflow.clone());
        let origin = Origin {
            request_key: Some("asked-again".into()),
            ..Origin::default()
        };
        let asked = std::thread::spawn(move || submitter.submit(&workflow, &Value::Null, origin));
        match asked.join().expect("the submission") {
            Ok(Outcome::HandedOver(handed)) => handed,
            _ => panic!("not handed over"),
        }
    };
    assert_eq!(hand_over(), hand_over());
    assert_eq!(submissions.items().len(), 1);

    let unnamed = submit(&mut host, &workflow, None);
    let items = submissions.items();
    assert_eq!(items.len(), 2);
    assert_eq!(unnamed["request_key"], json!(items[1].key));
    assert!(!items[1].key.is_empty() && items[1].key != items[0].key);
}

/// `task_create` 도 같은 답을 하고, task 의 `local` 을 workflow 의 것으로 읽는다.
#[test]
fn a_single_task_is_told_apart_the_same_way() {
    let (mut host, submissions) = host();
    let answer = host.ok("agent.task_create", json!({ "task": echo("a") }));
    assert_eq!(answer["handed_over"]["seq"], 1);
    assert_eq!(answer["in_network"], false);
    assert_eq!(answer.get("run_id"), None);
    let sent = &submissions.items()[0].workflow;
    let written = sent.pointer("/jobs/0/graph/tasks/0/task/command/command");
    assert_eq!(written, Some(&json!(["echo", "a"])));

    let mut local = echo("a");
    local["local"] = json!(true);
    let run = host.ok("agent.task_create", json!({ "task": local }));
    assert!(run["task_id"].is_string());
    // 저장된 id 로 다시 내도 같다.
    let again = host.ok("agent.task_create", json!({ "task": run["task_id"] }));
    assert!(again["run_id"].is_string());
    assert_eq!(submissions.items().len(), 1);
}

#[test]
fn a_definition_that_cannot_leave_this_machine_is_refused_on_every_machine() {
    let mut task = echo("a");
    task["local"] = json!(true);
    let old = {
        let mut task = echo("a");
        task["placement"] = json!("network");
        task
    };
    let custom = json!({"command": {"kind": "custom", "ipc_method": "system.ping"}});
    for (task, at) in [
        (task, "/local"),
        (custom, "/command/kind"),
        (old, "/placement"),
    ] {
        let (mut host, submissions) = host();
        for stand in [Stand::Master, Stand::Member, Stand::Alone] {
            submissions.stands(Ok(stand));
            for method in ["agent.workflow_validate", "agent.workflow_submit"] {
                let asked = json!({ "workflow": one(task.clone()) });
                let (code, data) = host.refused(method, asked);
                assert_eq!(code, -32602);
                let location = format!("/jobs/0/graph/tasks/0/task{at}");
                assert_eq!(data["location"], json!(location), "{method}");
            }
        }
        assert_eq!(runs(&mut host), 0);
        assert!(submissions.items().is_empty());
    }
}

/// 이 메서드를 부르는 실행은 이름만으로 다른 머신에 맡겨진다. 정의에 적은 것을 받으면 `local` 도 다른 머신에서 돈다.
#[test]
fn a_definition_cannot_call_the_method_that_places_a_task() {
    use tasty_workflow::TaskRuns as _;
    let task = json!({"command": {"kind": "custom", "ipc_method": RUN_METHOD,
        "params": {"labels": [], "definition": one(echo("a"))}}});
    let (mut host, submissions) = host();
    submissions.stands(Ok(Stand::Master));
    let mut local = one(task.clone());
    local["local"] = json!(true);
    for workflow in [one(task.clone()), local] {
        for method in ["agent.workflow_validate", "agent.workflow_submit"] {
            let (code, data) = host.refused(method, json!({ "workflow": workflow }));
            assert_eq!(code, -32602);
            let at = "/jobs/0/graph/tasks/0/task/command/ipc_method";
            assert_eq!(data["location"], at, "{method}");
        }
    }
    let mut task = task;
    task["local"] = json!(true);
    let (code, data) = host.refused("agent.task_create", json!({ "task": task }));
    assert_eq!(
        (code, &data["location"]),
        (-32602, &json!("/task/command/ipc_method"))
    );
    assert!(host.core.workflows.tasks.save(&task).is_err());
    assert_eq!(runs(&mut host), 0);
}

/// 맡기는 실행에는 라벨도 실리므로 원래 내용이 상한 안이어도 맡기는 모양은 넘을 수 있다.
#[test]
fn a_task_too_large_to_be_placed_is_refused_when_it_is_submitted() {
    let labelled = |count: usize| {
        let mut task = echo("a");
        task["labels"] = json!(vec!["os.linux"; count]);
        one(task)
    };
    let (mut host, submissions) = host();
    for stand in [Stand::Master, Stand::Member] {
        submissions.stands(Ok(stand));
        for method in ["agent.workflow_validate", "agent.workflow_submit"] {
            let asked = json!({ "workflow": labelled(80_000) });
            let (code, data) = host.refused(method, asked);
            assert_eq!(code, -32602);
            assert_eq!(data["location"], "/jobs/0/graph/tasks/0/task", "{method}");
        }
    }
    assert_eq!(runs(&mut host), 0);
    submissions.stands(Ok(Stand::Master));
    submit(&mut host, &labelled(100), None);
    assert_eq!(runs(&mut host), 1);
}

/// 설치 상태는 그 task 를 돌릴 머신만 본다.
#[test]
fn only_the_machine_that_runs_an_agent_asks_whether_its_provider_is_installed() {
    tasty_test_support::namespace_owners::publish_fixture();
    let agent = json!({"command": {"kind": "agent", "provider": "no-such-provider",
        "session": {"kind": "new"}, "instruction": "do it"}});
    let away = one(agent);
    let mut child = one(json!({}));
    child["jobs"][0]["graph"]["tasks"][0] =
        json!({"id": "sub", "call": {"definition": away, "job": "main"}});
    let at = "/jobs/0/graph/tasks/0";
    let provider = format!("{at}/task/command/provider");
    let nested = format!("{at}/call/definition{provider}");

    let (mut host, submissions) = host();
    submissions.entrust("given-an-agent");
    for (workflow, place) in [(&away, &provider), (&child, &nested)] {
        for stand in [Stand::Member, Stand::Master] {
            submissions.stands(Ok(stand));
            let checked = json!({ "workflow": workflow });
            let checked = host.ok("agent.workflow_validate", checked);
            assert_eq!(checked["valid"], true);
            submit(&mut host, workflow, None);
        }
        let mut local = workflow.clone();
        local["local"] = json!(true);
        for method in ["agent.workflow_validate", "agent.workflow_submit"] {
            let (code, data) = host.refused(method, json!({ "workflow": local }));
            assert_eq!((code, &data["location"]), (-32602, &json!(place)));
        }
    }
    assert_eq!(submissions.items().len(), 2);
    // 마스터가 자신에게 맡긴 제출도 맡은 쪽이 본다.
    let before = runs(&mut host);
    let caller = CallerContext::local();
    let given = json!({ "workflow": away });
    let given = host.send(
        &caller,
        "agent.workflow_submit",
        given,
        Some("given-an-agent"),
    );
    let (code, data) = refused(given);
    assert_eq!((code, &data["location"]), (-32602, &json!(provider)));
    assert_eq!(runs(&mut host), before);
}

/// 이 머신의 터미널이 쥔 요소는 다른 머신이 받을 수 없다.
#[test]
fn an_element_held_here_is_not_handed_over() {
    let (mut host, submissions) = host();
    let mut task = echo("a");
    task["input_schema"] = json!({"type": "object", "fields": {"tree": {"type": "pool_element"}}});
    let mut workflow = one(task);
    workflow["inputs"] = json!({"tree": {"type": "pool_element"}});
    let slot = workflow.pointer_mut("/jobs/0/graph/tasks/0").expect("a");
    slot["bindings"] = json!({"tree": {"from_input": "tree"}});
    let mut submit = |tree: Value| {
        let params = json!({"workflow": workflow, "inputs": {"tree": tree}});
        host.call("agent.workflow_submit", params)
    };
    let (code, data) = refused(submit(json!({"held": {"pool": "slots", "id": "e1"}})));
    assert_eq!((code, &data["location"]), (-32602, &json!("/inputs")));
    assert!(submissions.items().is_empty());
    // 대조: 맡은 머신의 풀에서 새로 받는 요소는 넘어간다.
    ok(submit(json!({"take": "slots"})));
    let items = submissions.items();
    assert_eq!(items[0].inputs, json!({"tree": {"take": "slots"}}));
}

/// 정하지 못하거나 담지 못하면 실행도 항목도 남기지 않고 오류로 답한다.
#[test]
fn a_submission_that_is_neither_run_nor_kept_is_an_error() {
    let (mut host, submissions) = host();
    let asked = json!({ "workflow": one(echo("a")) });
    submissions.stands(Err("the role is not read yet".into()));
    let (code, _) = host.refused("agent.workflow_submit", asked.clone());
    assert_eq!(code, -32603);
    submissions.stands(Ok(Stand::Member));
    for (why, expected) in [
        (HandError::Unavailable("the disk is full".into()), -32603),
        (HandError::TooLarge { bytes: 9 }, -32602),
    ] {
        submissions.refuse(why);
        let (code, _) = host.refused("agent.workflow_submit", asked.clone());
        assert_eq!(code, expected);
    }
    assert_eq!(runs(&mut host), 0);
}
