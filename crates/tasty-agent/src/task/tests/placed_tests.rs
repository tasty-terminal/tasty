//! 배치를 맡기는 실행의 고쳐 쓰기.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::super::binding::resolve_run_input;
use super::super::task_run::{RunDefinition, new_run};
use super::*;
use crate::pool::{HeldRef, TakeRequest};

fn origin(input: Value, elements: &[(&str, ElementOrigin)]) -> RunOrigin {
    RunOrigin {
        key: "key".into(),
        task_id: "build".into(),
        version: "0".repeat(32),
        input,
        elements: elements
            .iter()
            .map(|(name, source)| (name.to_string(), source.clone()))
            .collect(),
        keep: Vec::new(),
        refused: None,
        retried: false,
    }
}

fn placed(content: &Value, origin: &mut RunOrigin) -> Value {
    rewrite(content, origin, false).unwrap().expect("network")
}

const REMOTE: &str = "/command/params/definition/jobs/0/graph/tasks/0";

#[test]
fn a_network_task_becomes_a_custom_task_that_carries_its_content() {
    let content = json!({
        "name": "Build", "local": false, "labels": ["linux"],
        "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
        "input_mapping": {"stdin": true},
        "metadata": {"resources": {"cpu": "4"}},
        "postprocess": {"command": ["cat"], "timeout_ms": 1000},
        "command": {"kind": "run", "command": ["make"]}});
    let mut origin = origin(json!({"sha": "abc"}), &[]);
    let local = placed(&content, &mut origin);
    assert_eq!(local["name"], "Build");
    assert_eq!(local["output_schema"], json!({"type": "json"}));
    assert_eq!(local["input_mapping"], json!({"params": {"/input": ""}}));
    // 자원 요청은 내용과 함께 넘어가고 이 머신의 실행에는 남지 않는다.
    assert!(local.get("metadata").is_none() && local.get("postprocess").is_none());
    assert_eq!(local["command"]["ipc_method"], RUN_METHOD);
    let params = &local["command"]["params"];
    assert_eq!(params["labels"], json!(["linux"]));
    assert_eq!(params["resources"], json!({"cpu": "4"}));
    assert_eq!(
        params["definition"]["inputs"],
        json!({"sha": {"type": "string"}})
    );
    let slot = local.pointer(REMOTE).unwrap();
    assert_eq!(slot["bindings"], json!({"sha": {"from_input": "sha"}}));
    assert_eq!(slot["task"]["input_mapping"], json!({"stdin": true}));
    assert_eq!(
        slot["task"]["metadata"],
        json!({"resources": {"cpu": "4"}, "workflow_admission": "try"})
    );
    assert!(slot["task"].get("local").is_none() && slot["task"].get("labels").is_none());

    // 고쳐 쓴 내용은 그대로 이 머신에서 돌 수 있는 정의이고, 넘기는 내용도 정의다.
    let run = new_run(
        1,
        origin,
        RunDefinition::read_runnable(&local),
        0,
        usize::MAX,
    );
    assert_eq!(run.run.refused, None);
    crate::task_def::check(&slot["task"]).unwrap();
}

#[test]
fn a_run_kept_on_this_machine_is_left_as_it_is() {
    let run = json!({"kind": "run", "command": ["true"]});
    for content in [
        json!({"command": run}),
        json!({"local": true, "command": run}),
        json!({"labels": ["linux"], "command": run}),
        json!({"command": {"kind": "wait_barrier", "name": "b"}}),
    ] {
        let mut origin = origin(Value::Null, &[]);
        assert_eq!(rewrite(&content, &mut origin, true), Ok(None));
    }
    // 대조: 이 머신에 두지 않으면 맡기거나 거절한다.
    let plain = json!({"command": run});
    let away = rewrite(&plain, &mut origin(Value::Null, &[]), false);
    assert_eq!(
        away.unwrap().unwrap()["command"]["ipc_method"],
        json!(RUN_METHOD)
    );
}

/// 모으는 일은 실행을 만든 머신이 직접 한다.
#[test]
fn a_reduce_task_is_never_placed() {
    let content = json!({"command": {"kind": "reduce", "strategy": {"kind": "first_success"}}});
    assert_eq!(placeable(&content), Ok(()));
    let mut origin = origin(Value::Null, &[]);
    assert_eq!(rewrite(&content, &mut origin, false), Ok(None));
}

#[test]
fn what_cannot_be_placed_is_refused_where_it_is_written() {
    let run = json!({"kind": "run", "command": ["true"]});
    let session = |session: Value| {
        json!({"command": {"kind": "agent", "provider": "claude", "session": session,
            "instruction": "do it"}})
    };
    for (content, at) in [
        (json!({"local": true, "command": run}), "/local"),
        (json!({"labels": "linux", "command": run}), "/labels"),
        (
            json!({"command": run, "input_schema": {"type": "string"}}),
            "/input_schema",
        ),
        (
            json!({"command": {"kind": "wait_barrier", "name": "b"}}),
            "/command/kind",
        ),
        (
            json!({"command": {"kind": "human_input", "prompt": "?"}}),
            "/command/kind",
        ),
        (
            json!({"command": {"kind": "custom", "ipc_method": "system.ping"}}),
            "/command/kind",
        ),
        (
            session(json!({"kind": "existing", "surface_id": 4})),
            "/command/session",
        ),
        (
            session(json!({"kind": "new", "parent_surface": 4})),
            "/command/session/parent_surface",
        ),
    ] {
        let judged = placeable(&content).unwrap_err();
        assert_eq!(judged.location.as_deref(), Some(at), "{content}");
        // 실행을 요청받을 때도 같은 까닭으로 거절한다.
        let asked = rewrite(&content, &mut origin(Value::Null, &[]), false);
        assert_eq!(asked, Err(judged));
    }
    assert_eq!(placeable(&json!({"local": false, "command": run})), Ok(()));
    assert_eq!(placeable(&session(json!({"kind": "new"}))), Ok(()));
}

fn with_elements() -> (Value, RunOrigin) {
    let content = json!({
        "input_schema": {"type": "object", "fields": {
            "slot": {"type": "pool_element", "pool": "gpu"},
            "tree": {"type": "pool_element"}}},
        "command": {"kind": "run", "command": ["make"]}});
    let take = ElementOrigin::Take(TakeRequest {
        take: "gpu".into(),
        input: Some(json!({"size": 2})),
    });
    let held = ElementOrigin::Held(HeldRef {
        pool: "trees".into(),
        id: "t1".into(),
    });
    (
        content,
        origin(Value::Null, &[("slot", take), ("tree", held)]),
    )
}

/// 새로 받는 요소는 맡은 머신이 자기 풀에서 받고, 이 머신의 실행이 쥔 요소는 문서만 넘어간다.
#[test]
fn pool_element_inputs_are_split_between_the_two_machines() {
    let (content, mut origin) = with_elements();
    let local = placed(&content, &mut origin);
    assert_eq!(origin.elements.keys().collect::<Vec<_>>(), ["tree"]);
    assert_eq!(
        local["input_schema"]["fields"],
        json!({"tree": {"type": "pool_element"}})
    );
    let params = &local["command"]["params"];
    assert_eq!(params["pools"], json!(["gpu"]));
    assert_eq!(params["elements"], json!(["tree"]));
    assert_eq!(
        params["definition"]["inputs"],
        json!({"tree": {"type": "json"}})
    );
    let slot = local.pointer(REMOTE).unwrap();
    assert_eq!(
        slot["bindings"],
        json!({"slot": {"take": "gpu", "input": {"size": 2}}, "tree": {"from_input": "tree"}})
    );
    assert_eq!(
        slot["task"]["input_schema"]["fields"],
        json!({"slot": {"type": "pool_element", "pool": "gpu"}, "tree": {"type": "json"}})
    );
}

/// 요청의 입력은 요소를 뺀 객체다. 요소를 모두 맡은 머신에서 받으면 빈 객체이고, 이 머신의 실행에는 입력이
/// 남지 않는다.
#[test]
fn a_task_whose_only_input_is_taken_there_has_no_input_here() {
    let content = json!({
        "input_schema": {"type": "object", "fields": {
            "slot": {"type": "pool_element", "pool": "gpu"}}},
        "command": {"kind": "run", "command": ["make"]}});
    let take = ElementOrigin::Take(TakeRequest {
        take: "gpu".into(),
        input: None,
    });
    let resolved = |input: Value| {
        let mut origin = origin(input, &[("slot", take.clone())]);
        let local = placed(&content, &mut origin);
        assert!(local.get("input_schema").is_none());
        let run = new_run(
            1,
            origin,
            RunDefinition::read_runnable(&local),
            0,
            usize::MAX,
        );
        let failure = resolve_run_input(&run, 1, &|_| None).failure;
        (failure, local["command"]["params"].clone())
    };
    let (failure, params) = resolved(json!({}));
    assert_eq!(failure, None);
    assert!(submission(&params).unwrap().get("inputs").is_none());

    // 대조: 정의에 없는 값은 버리지 않고 거절한다.
    assert!(resolved(json!({"extra": 1})).0.is_some());
}

/// 맡은 머신의 풀에서 받은 요소는 그 머신의 풀로 돌아가므로 뒤로 넘길 수 없다.
#[test]
fn an_element_taken_on_the_other_machine_cannot_be_kept() {
    let (content, mut origin) = with_elements();
    origin.keep = vec!["slot".into()];
    let why = rewrite(&content, &mut origin, false).unwrap_err();
    assert_eq!(why.location.as_deref(), Some("/input/slot"));
}

/// agent 는 부모 surface 없는 새 세션만 맡긴다. 넘기는 내용의 세션은 끝나면 닫도록 바뀌고, 출력은 마지막
/// 답변(string)이다.
#[test]
fn an_agent_task_is_placed_only_with_a_new_session_and_closes_it() {
    let agent = |session: Value| {
        json!({
            "input_schema": {"type": "object", "fields": {"opts": {"type": "json"}}},
            "input_mapping": {"input_block": true},
            "command": {"kind": "agent", "provider": "claude",
                "session": session, "instruction": "do it"}})
    };
    let options = json!({"model": "custom", "future": [42, null]});
    let mut source = origin(json!({}), &[]);
    let local = placed(
        &agent(json!({"kind": "new", "cwd": "/work", "options": options})),
        &mut source,
    );
    assert_eq!(local["output_schema"], json!({"type": "string"}));
    let task = &local.pointer(REMOTE).unwrap()["task"];
    assert_eq!(
        task["command"]["session"],
        json!({"kind": "new", "cwd": "/work", "options": options, "close_when_done": true})
    );
    assert_eq!(task["input_mapping"], json!({"input_block": true}));
}

#[test]
fn the_submission_carries_the_input_and_names_no_workspace() {
    let content = json!({
        "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
        "input_mapping": {"args": ["/sha"]},
        "command": {"kind": "run", "command": ["make"]}});
    let mut origin = origin(json!({"sha": "abc"}), &[]);
    let mut params = placed(&content, &mut origin)["command"]["params"].clone();
    params["input"] = json!({"sha": "abc"});
    let request = submission(&params).unwrap();
    let keys: BTreeMap<_, _> = request.as_object().unwrap().iter().collect();
    assert_eq!(keys.into_keys().collect::<Vec<_>>(), ["inputs", "workflow"]);
    assert_eq!(request["inputs"], json!({"sha": "abc"}));
    assert_eq!(request["workflow"], params["definition"]);
    assert!(submission(&json!({})).is_err());
}
