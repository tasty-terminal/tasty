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
        reopened: 0,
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
    assert_eq!(
        params["tasks"],
        json!([{"labels": ["linux"], "resources": {"cpu": "4"}, "now": true}])
    );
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
    assert_eq!(placeable(&content), Ok(Placement::Here));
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
    let alone = Ok(Placement::Away { session: None });
    assert_eq!(placeable(&json!({"local": false, "command": run})), alone);
    assert_eq!(placeable(&session(json!({"kind": "new"}))), alone);
    // 이어받는 세션은 그것을 연 task 와 함께만 맡긴다.
    let continuing = session(json!({"kind": "from_input", "pointer": "/before"}));
    let before = Some("/before".to_string());
    assert_eq!(
        placeable(&continuing),
        Ok(Placement::Away { session: before })
    );
    let asked = rewrite(&continuing, &mut origin(Value::Null, &[]), false);
    assert_eq!(
        asked.unwrap_err().location.as_deref(),
        Some("/command/session")
    );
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
    assert_eq!(params["tasks"][0]["pools"], json!(["gpu"]));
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
    // 맡을 머신이 자기 세션 몫을 더해 판정한다.
    let needs = &local["command"]["params"]["tasks"];
    assert_eq!(
        *needs,
        json!([{"labels": [], "now": true, "session": "claude"}])
    );
}

/// 새로 여는 세션의 종류만 싣는다. 이어 쓰는 세션은 이미 그 머신의 장부에 있다.
#[test]
fn only_a_task_that_opens_a_session_asks_for_room_for_it() {
    let agent = |session: Value| {
        json!({"command": {"kind": "agent", "provider": "codex", "instruction": "go",
            "session": session},
            "input_schema": {"type": "object", "fields": {"s": {"type": "json"}}}})
    };
    let tasks = BTreeMap::from([
        ("a".into(), shared(agent(json!({"kind": "new"})), &[], true)),
        (
            "b".into(),
            shared(
                agent(json!({"kind": "from_input", "pointer": "/s"})),
                &["a"],
                false,
            ),
        ),
        (
            "c".into(),
            shared(agent(json!({"kind": "new"})), &[], false),
        ),
        (
            "d".into(),
            shared(
                json!({"command": {"kind": "run", "command": ["true"]}}),
                &[],
                true,
            ),
        ),
    ]);
    let local = bundled(&["a", "b", "c", "d"], &tasks);
    let asked = local["command"]["params"]["tasks"].as_array().unwrap();
    let asked: Vec<_> = asked.iter().map(|t| (&t["session"], &t["now"])).collect();
    let (codex, none, now, later) = (json!("codex"), Value::Null, json!(true), json!(false));
    assert_eq!(
        asked,
        [
            (&codex, &now),
            (&none, &later),
            (&codex, &later),
            (&none, &now)
        ]
    );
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

fn shared(content: Value, sessions: &[&str], opens: bool) -> BundleTask {
    BundleTask {
        content,
        values: BTreeSet::new(),
        pools: BTreeSet::new(),
        sessions: sessions.iter().map(|s| s.to_string()).collect(),
        opens,
        ended: false,
    }
}

/// 자리의 task 를 id 로만 적은 정의.
fn listing(ids: &[&str]) -> Value {
    let slots: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "task": "t"}))
        .collect();
    json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": slots}}]})
}

fn bundled(ids: &[&str], tasks: &BTreeMap<String, BundleTask>) -> Value {
    bundle(listing(ids), tasks, json!({}), &BTreeSet::new()).unwrap()
}

fn sent_task<'a>(local: &'a Value, id: &str) -> &'a Value {
    let slots = &local["command"]["params"]["definition"]["jobs"][0]["graph"]["tasks"];
    let mut slots = slots.as_array().unwrap().iter();
    &slots.find(|slot| slot["id"] == id).unwrap()["task"]
}

#[test]
fn tasks_that_share_a_machine_become_one_run_that_carries_them_all() {
    let run = |label: &str, cpu: &str| {
        json!({"labels": [label], "metadata": {"resources": {"cpu": cpu}},
            "input_schema": {"type": "object", "fields": {
                "tree": {"type": "pool_element"}, "slot": {"type": "pool_element", "pool": "gpu"}}},
            "command": {"kind": "run", "command": ["make"]}})
    };
    let mut build = shared(run("linux", "4"), &[], true);
    build.values.insert("tree".into());
    build.pools.insert("gpu".into());
    let mut skipped = shared(run("mac", "1"), &[], false);
    skipped.ended = true;
    let tasks = BTreeMap::from([
        ("build".to_string(), build),
        ("skipped".to_string(), skipped),
        ("test".to_string(), shared(run("arm", "2"), &[], false)),
    ]);
    let mut definition = listing(&["build", "check", "skipped", "test"]);
    definition["jobs"][0]["graph"]["tasks"][3]["read_outside"] = json!(true);
    let given = json!({"id": "check", "given": {"output": {"type": "json"}}});
    definition["jobs"][0]["graph"]["tasks"][1] = given.clone();
    let elements = BTreeSet::from(["element:build.tree".to_string()]);
    let inputs = json!({"input:sha": "abc"});
    let local = bundle(definition, &tasks, inputs, &elements).unwrap();

    let params = &local["command"]["params"];
    assert!(is_bundle(params));
    assert_eq!(read_outside(params), ["test".to_string()].into());
    // 돌지 않을 task 는 머신에 아무것도 요구하지 않는다.
    assert_eq!(
        params["tasks"],
        json!([{"labels": ["linux"], "resources": {"cpu": "4"}, "pools": ["gpu"], "now": true},
            {"labels": ["arm"], "resources": {"cpu": "2"}, "now": false}])
    );
    let slots = &params["definition"]["jobs"][0]["graph"]["tasks"];
    assert_eq!(slots[1], given);
    let sent = sent_task(&local, "build");
    assert_eq!(
        sent["input_schema"]["fields"],
        json!({"tree": {"type": "json"}, "slot": {"type": "pool_element", "pool": "gpu"}})
    );
    assert!(sent.get("labels").is_none());
    // 혼자 시작하는 task 만 받을 수 있을 때 받는다.
    assert_eq!(sent["metadata"][ADMISSION_KEY], ADMISSION_TRY);
    let later = &sent_task(&local, "test")["metadata"];
    assert_eq!(*later, json!({"resources": {"cpu": "2"}}));

    // 이 머신의 실행은 요소를 쥐고, 그 문서를 적어 둔 입력에 더해 낸다.
    let held = ElementOrigin::Held(HeldRef {
        pool: "trees".into(),
        id: "t1".into(),
    });
    let origin = origin(json!({}), &[("element:build.tree", held)]);
    let run = new_run(
        1,
        origin,
        RunDefinition::read_runnable(&local),
        0,
        usize::MAX,
    );
    assert_eq!(run.run.refused, None);
    let mut resolved = params.clone();
    resolved["input"] = json!({"element:build.tree": {"path": "/t1"}});
    assert_eq!(
        submission(&resolved).unwrap()["inputs"],
        json!({"input:sha": "abc", "element:build.tree": {"path": "/t1"}})
    );
}

/// 시작하는 task 가 둘이면 하나를 거절할 때 다른 하나의 명령이 이미 돌았을 수 있다.
#[test]
fn tasks_that_start_together_wait_on_the_machine_they_are_given_to() {
    let trying = json!({"metadata": {ADMISSION_KEY: ADMISSION_TRY},
        "command": {"kind": "run", "command": ["make"]}});
    let of = |both: bool| {
        BTreeMap::from([
            ("a".to_string(), shared(trying.clone(), &[], true)),
            ("b".to_string(), shared(trying.clone(), &[], both)),
        ])
    };
    let tried = |tasks: BTreeMap<String, BundleTask>| {
        let local = bundled(&["a", "b"], &tasks);
        ["a", "b"].map(|id| wants_immediate_admission(&sent_task(&local, id)["metadata"]))
    };
    assert_eq!(tried(of(true)), [false, false]);
    assert_eq!(tried(of(false)), [true, false]);
}

/// 세션은 마지막으로 이어받는 task 가 닫는다. 이어받는 길이 갈라지면 누가 마지막인지 몰라 닫지 않는다.
#[test]
fn the_last_task_of_a_session_closes_it() {
    let agent = |session: Value| {
        json!({"command": {"kind": "agent", "provider": "claude", "instruction": "go",
            "session": session},
            "input_schema": {"type": "object", "fields": {"s": {"type": "json"}}}})
    };
    let opens = || agent(json!({"kind": "new"}));
    let goes_on = || agent(json!({"kind": "from_input", "pointer": "/s"}));
    let closing = |tasks: Vec<(&str, Value, &[&str])>| {
        let ids: Vec<&str> = tasks.iter().map(|t| t.0).collect();
        let tasks: BTreeMap<String, BundleTask> = tasks
            .into_iter()
            .map(|(id, content, from)| (id.to_string(), shared(content, from, from.is_empty())))
            .collect();
        let local = bundled(&ids, &tasks);
        let closes =
            |id: &&&str| sent_task(&local, id)["command"]["session"]["close_when_done"] == true;
        ids.iter()
            .filter(closes)
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        closing(vec![("a", opens(), &[]), ("b", opens(), &[])]),
        "a b"
    );
    assert_eq!(
        closing(vec![
            ("a", opens(), &[]),
            ("b", goes_on(), &["a"]),
            ("c", goes_on(), &["b"]),
        ]),
        "c"
    );
    assert_eq!(
        closing(vec![
            ("a", opens(), &[]),
            ("b", opens(), &[]),
            ("c", goes_on(), &["a", "b"]),
        ]),
        "c"
    );
    assert_eq!(
        closing(vec![
            ("a", opens(), &[]),
            ("b", goes_on(), &["a"]),
            ("c", goes_on(), &["b"]),
            ("d", goes_on(), &["a"]),
        ]),
        ""
    );
}

#[test]
fn a_submission_key_names_the_task_run_that_placed_it() {
    let attempt = crate::task::attempt::attempt_id(&"tr-1".to_string(), 2);
    let key = submission_key(&attempt, 7);
    assert_eq!(key, format!("placed:tr-1#2:{:032x}", 7));
    assert_eq!(placed_task_run(&key), Some("tr-1"));
    assert_eq!(
        placed_task_run(&format!("{key}:1766900000000")),
        Some("tr-1")
    );
    for other in ["placed:later", "placed:tr-1:7", "mine:tr-1#2:7", ""] {
        assert_eq!(placed_task_run(other), None, "{other}");
    }
}
