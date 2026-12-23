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
    placed["placement"] = json!("network");
    placed["labels"] = json!(["linux"]);
    check(&placed).unwrap();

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
    // 엔진이 적는 metadata 는 정의에 없다.
    for key in ["workflow_run", "workflow_job", "workflow", "fallback_of"] {
        let mut content = run_task();
        content["metadata"][key] = json!("x");
        assert_eq!(location(content), format!("/metadata/{key}"));
    }
    let mut content = run_task();
    content["metadata"] = json!(3);
    assert_eq!(location(content), "/metadata");
}

/// 다른 task 나 workflow 를 가리키는 내용은 task 정의가 아니다.
#[test]
fn a_definition_names_no_other_task_or_workflow() {
    let call = json!({"command": {"kind": "workflow", "definition": "other", "job": "main"}});
    let reduce =
        json!({"command": {"kind": "reduce", "inputs": ["a"], "strategy": {"kind": "concat"}}});
    let session = json!({"command": {"kind": "agent", "provider": "claude",
        "session": {"kind": "from_task", "task": "a"}, "instruction": "go"}});
    for (content, at) in [
        (call, "/command"),
        (reduce, "/command"),
        (session, "/command/session"),
    ] {
        assert_eq!(refers_elsewhere(&content).map(|(_, at)| at), Some(at));
        assert!(matches!(
            check(&content).unwrap_err(),
            TaskDefError::Invalid { location, .. } if location == at
        ));
    }
    assert_eq!(refers_elsewhere(&run_task()), None);
    let new_session = json!({"command": {"kind": "agent", "provider": "claude",
        "session": {"kind": "new"}, "instruction": "go"}});
    assert_eq!(refers_elsewhere(&new_session), None);
}

/// 읽을 task 를 적지 않은 reduce 는 정의다. 합칠 레코드는 입력으로 받고 그 타입은 정해져 있다.
#[test]
fn a_reduce_definition_has_only_its_strategy() {
    let reduce = json!({"command": {"kind": "reduce", "strategy": {"kind": "merge_json"}}});
    assert_eq!(refers_elsewhere(&reduce), None);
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

/// 이름은 선언으로 바뀌고, 이름 옆의 `nullable`·`optional`·`default` 는 남는다. 선언 안의 이름도 푼다.
#[test]
fn named_types_are_written_out_with_what_stands_beside_the_name() {
    let types = json!({
        "Sha": {"type": "string", "max_len": 40},
        "Any": {"type": "json"},
        "Slot": {"type": "pool_element", "pool": "p"},
        "Commit": {"type": "object", "fields": {"sha": {"ref": "Sha"}}}
    });
    let field = |schema: Value| {
        let mut content = json!({"input_schema": {"type": "object", "fields": {"x": schema}}});
        named_types::write_out(&mut content, Some(&types))
            .map(|()| content["input_schema"]["fields"]["x"].clone())
    };
    assert_eq!(
        field(json!({"ref": "Sha", "nullable": true, "optional": true, "default": "a"})).unwrap(),
        json!({"type": "string", "max_len": 40, "nullable": true, "optional": true, "default": "a"})
    );
    // json 은 null 을 이미 받는다. `nullable` 을 붙이면 잘못된 스키마가 된다.
    assert_eq!(
        field(json!({"ref": "Any", "nullable": true})).unwrap(),
        json!({"type": "json"})
    );
    // 풀 요소도 `nullable` 을 직접 적을 수 없다. 이름에 붙인 것은 전부터 받았으므로 떼고 푼다.
    let slot = field(json!({"ref": "Slot", "nullable": true, "optional": true})).unwrap();
    assert_eq!(
        slot,
        json!({"type": "pool_element", "pool": "p", "optional": true})
    );
    let mut task = run_task();
    task["input_schema"]["fields"]["slot"] = slot;
    check(&task).unwrap();
    let commit = json!({"type": "object", "fields": {"sha": {"type": "string", "max_len": 40}}});
    assert_eq!(
        field(json!({"type": "list", "items": {"ref": "Commit"}})).unwrap(),
        json!({"type": "list", "items": commit})
    );
    assert_eq!(
        field(json!({"type": "pool_element", "pool": "p", "value": {"ref": "Commit"}})).unwrap(),
        json!({"type": "pool_element", "pool": "p", "value": commit})
    );
    assert_eq!(
        field(json!({"ref": "Nope"})).unwrap_err().1,
        "/input_schema/fields/x/ref"
    );
    assert_eq!(
        field(json!({"ref": "Sha", "max_len": 3})).unwrap_err().1,
        "/input_schema/fields/x/max_len"
    );
    let looped = json!({"A": {"type": "list", "items": {"ref": "A"}}});
    let mut content = json!({"output_schema": {"ref": "A"}});
    let (reason, _) = named_types::write_out(&mut content, Some(&looped)).unwrap_err();
    assert_eq!(reason, Refusal::RecursiveType("A".into()));
}
