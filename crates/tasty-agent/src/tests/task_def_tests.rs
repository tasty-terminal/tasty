use serde_json::json;

use super::*;

fn run_task() -> Value {
    json!({
        "name": "check",
        "command": {"kind": "run", "command": ["sh", "-c", "true"]},
        "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
        "input_mapping": {"stdin": true},
        "metadata": {"resources": {"cpu": "2"}}
    })
}

/// 같은 내용은 키를 적은 순서와 관계없이 같은 판 id 를 받고, 내용이 다르면 다른 id 를 받는다.
#[test]
fn the_version_id_follows_the_content_and_not_the_key_order() {
    let a: Value = serde_json::from_str(
        r#"{"name":"check","command":{"kind":"run","command":["true"]},"metadata":{"b":1,"a":2}}"#,
    )
    .unwrap();
    let b: Value = serde_json::from_str(
        r#"{"metadata":{"a":2,"b":1},"command":{"command":["true"],"kind":"run"},"name":"check"}"#,
    )
    .unwrap();
    assert_eq!(version_id(&a), version_id(&b));
    assert_eq!(version_id(&a).len(), VERSION_ID_LEN);
    assert!(valid_version_id(&version_id(&a)));

    let mut other = a.clone();
    other["command"]["command"] = json!(["false"]);
    assert_ne!(version_id(&a), version_id(&other));
    // 배열의 순서는 내용이다.
    assert_ne!(
        version_id(&json!({"x": [1, 2]})),
        version_id(&json!({"x": [2, 1]}))
    );
    assert_eq!(content_id(&a), format!("t-{}", version_id(&a)));
}

/// 글에 든 따옴표나 키 이름이 다른 내용과 같은 글로 합쳐지지 않는다.
#[test]
fn different_contents_do_not_share_a_canonical_text() {
    assert_ne!(
        version_id(&json!({"a": "b\",\"c\":\"d"})),
        version_id(&json!({"a": "b", "c": "d"}))
    );
    assert_ne!(version_id(&json!({"a": 1})), version_id(&json!({"a": "1"})));
}

#[test]
fn a_definition_holds_only_what_the_task_does_and_its_contract() {
    check(&run_task()).unwrap();
    check(&json!({"command": {"kind": "run", "command": ["true"]}})).unwrap();
    let mut placed = run_task();
    placed["labels"] = json!(["linux"]);
    check(&placed).unwrap();
    placed["local"] = json!(false);
    check(&placed).unwrap();
    let mut bound = run_task();
    bound["local"] = json!(true);
    check(&bound).unwrap();

    let location = |content: Value| match check(&content).unwrap_err() {
        TaskDefError::Invalid { location, .. } => location,
        other => panic!("{other}"),
    };
    // 자리가 적는 것은 정의에 쓸 수 없다.
    for key in [
        "id",
        "depends_on",
        "bindings",
        "on_failure",
        "transitions",
        "use",
        "task",
        "placement",
    ] {
        let mut content = run_task();
        content[key] = json!({});
        assert_eq!(location(content), format!("/{key}"), "{key}");
    }
    assert_eq!(location(json!({"name": "no-command"})), "");
    assert_eq!(location(json!([1])), "");
    // 명령은 workspace 를 가리키지 않는다.
    let mut content = run_task();
    content["command"]["workspace_id"] = json!(3);
    assert_eq!(location(content), "/command/workspace_id");
    let mut content = run_task();
    content["metadata"] = json!(3);
    assert_eq!(location(content), "/metadata");
    let mut content = run_task();
    content["local"] = json!("yes");
    assert_eq!(location(content), "/local");
    // 라벨은 다른 머신을 고르는 조건이다.
    placed["local"] = json!(true);
    assert_eq!(location(placed), "/labels");
}

/// 다른 task 를 가리키는 내용은 task 정의가 아니다.
#[test]
fn a_definition_names_no_other_task() {
    for command in [
        json!({"kind": "workflow", "definition": "other", "job": "main"}),
        json!({"kind": "reduce", "inputs": ["a"], "strategy": {"kind": "all"}}),
        json!({"kind": "agent", "provider": "claude",
            "session": {"kind": "from_task", "task": "a"}, "instruction": "go"}),
    ] {
        let refused = check(&json!({ "command": command })).unwrap_err();
        assert!(matches!(refused, TaskDefError::Invalid { .. }), "{command}");
    }
    let new_session = json!({"command": {"kind": "agent", "provider": "claude",
        "session": {"kind": "new"}, "instruction": "go"}});
    check(&new_session).unwrap();
}

/// 읽을 task 를 적지 않은 reduce 는 정의다. 합칠 레코드는 입력으로 받고 그 타입은 정해져 있다.
#[test]
fn a_reduce_definition_has_only_its_strategy() {
    let reduce = json!({"command": {"kind": "reduce", "strategy": {"kind": "merge_json"}}});
    check(&reduce).unwrap();
    let mut typed = reduce.clone();
    typed["input_schema"] = json!({"type": "json"});
    assert!(matches!(
        check(&typed).unwrap_err(),
        TaskDefError::Invalid { reason: Refusal::ReduceInputType, location } if location == "/input_schema"
    ));
    let mut unknown = reduce;
    unknown["command"]["limit"] = json!(3);
    assert!(matches!(
        check(&unknown).unwrap_err(),
        TaskDefError::Invalid { location, .. } if location == "/command/limit"
    ));
}

/// id 를 주지 않으면 내용에서 만든다. 내용에서 만든 id 의 모양은 그 내용에만 쓸 수 있다.
#[test]
fn an_id_of_the_content_form_belongs_to_that_content() {
    let content = run_task();
    let made = content_id(&content);
    assert_eq!(id_for(None, &content).unwrap(), made);
    assert_eq!(id_for(Some("build"), &content).unwrap(), "build");
    assert_eq!(id_for(Some(&made), &content).unwrap(), made);

    let other = format!("t-{}", "0".repeat(VERSION_ID_LEN));
    assert!(matches!(
        id_for(Some(&other), &content).unwrap_err(),
        TaskDefError::IdNotOfContent { expected, .. } if expected == made
    ));
    // 그 모양이 아닌 `t-` 는 보통 id 다.
    assert_eq!(id_for(Some("t-build"), &content).unwrap(), "t-build");
    for bad in ["", "Build", "a/b", "..", &"x".repeat(MAX_TASK_ID_LEN + 1)] {
        assert_eq!(
            id_for(Some(bad), &content).unwrap_err(),
            TaskDefError::BadId(bad.to_string())
        );
    }
}

/// 타입을 이름으로만 적은 내용은 그 이름을 풀 `types` 가 없으므로 까닭과 위치를 알리고 거절한다.
#[test]
fn a_definition_that_only_names_a_type_is_refused() {
    let mut task = run_task();
    task["input_schema"]["fields"]["sha"] = json!({"ref": "Sha"});
    let TaskDefError::Invalid { reason, location } = check(&task).unwrap_err() else {
        panic!("not an invalid definition");
    };
    assert_eq!(location, "/input_schema/fields/sha");
    assert_eq!(reason, Refusal::TypeNameOnly("Sha".into()));
}

/// 다른 머신에 맡기는 실행은 엔진만 만든다. 바꾼 내용은 실행으로 읽을 수 있다.
#[test]
fn a_definition_cannot_name_the_method_that_places_a_run() {
    use crate::task::task_run::RunDefinition;
    let content = json!({"command": {"kind": "custom", "ipc_method": "machines.run"}});
    let folder = tempfile::tempdir().expect("a folder");
    for refused in [
        check(&content).expect_err("refused"),
        files::save(folder.path(), None, &content).expect_err("refused"),
    ] {
        let TaskDefError::Invalid { location, .. } = refused else {
            panic!("{refused}");
        };
        assert_eq!(location, "/command/ipc_method");
    }
    assert!(RunDefinition::read(&content).is_err());
    assert!(RunDefinition::read_runnable(&content).is_ok());
    // 대조: 다른 메서드는 받는다.
    let other = json!({"command": {"kind": "custom", "ipc_method": "system.ping"}});
    assert!(check(&other).is_ok());
}
