use serde_json::json;

use super::*;

fn run(command: &str) -> Value {
    json!({"kind": "run", "command": [command]})
}

fn slots(definition: &Value) -> &Vec<Value> {
    definition
        .pointer("/jobs/0/graph/tasks")
        .and_then(Value::as_array)
        .expect("job tasks")
}

/// 자리에 직접 적은 task 는 내용에서 만든 id 를 받고, 자리에는 연결과 그 id 만 남는다. 풀면 처음과 같다.
#[test]
fn a_task_written_on_a_job_task_becomes_a_reference_and_resolves_back() {
    let definition = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "name": "first", "command": run("true"),
         "output_schema": {"type": "int64"}, "metadata": {"resources": {"cpu": "1"}}},
        {"id": "b", "depends_on": ["a"], "command": run("false"),
         "bindings": {}, "transitions": {"on": []}, "placement": "network", "labels": ["linux"]},
        {"id": "c", "task": {"command": run("true"), "name": "first",
         "output_schema": {"type": "int64"}, "metadata": {"resources": {"cpu": "1"}}}}]}}]});
    let out = extract(&definition).unwrap();
    let got = slots(&out.definition);
    assert_eq!(out.tasks.len(), 2, "같은 내용은 한 task 다");
    assert_eq!(got[0], json!({"id": "a", "task": out.tasks[0].id}));
    assert_eq!(got[2], json!({"id": "c", "task": out.tasks[0].id}));
    assert_eq!(
        got[1],
        json!({"id": "b", "depends_on": ["a"], "bindings": {}, "transitions": {"on": []},
               "task": out.tasks[1].id})
    );
    assert_eq!(
        out.tasks[1].content,
        json!({"command": run("false"), "placement": "network", "labels": ["linux"]})
    );
    assert!(out.tasks[0].id.starts_with("t-"));
    assert_eq!(
        out.tasks[0].id,
        tasty_agent::task_def::content_id(&out.tasks[0].content)
    );
    assert!(out.declared.is_empty());
    // 이미 참조인 정의에서는 꺼낼 것이 없다.
    let again = extract(&out.definition).unwrap();
    assert_eq!(again.definition, out.definition);
    assert!(again.tasks.is_empty());
    assert_eq!(
        references(&out.definition),
        out.tasks.iter().map(|t| t.id.clone()).collect()
    );

    let mut resolved = out.definition.clone();
    let read = |id: &str| {
        out.tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.content.clone())
            .ok_or_else(|| format!("no task {id}"))
    };
    resolve(&mut resolved, &read).unwrap();
    // 자리에 적었던 것과 `task` 에 적었던 것 모두, 내용이 자리에 직접 놓인 모양이 된다.
    let mut expected = definition.clone();
    let direct = definition["jobs"][0]["graph"]["tasks"][0].clone();
    let mut third = direct.clone();
    third["id"] = json!("c");
    expected["jobs"][0]["graph"]["tasks"][2] = third;
    assert_eq!(resolved, expected);
}

/// 최상위 `tasks` 의 선언은 이름을 `name` 에 두고 꺼내며, `use` 는 그 task id 참조가 된다. 정의에는
/// `tasks` 와 `use` 가 남지 않는다. 쓰이지 않은 선언도 꺼낸다.
#[test]
fn declarations_and_their_uses_become_task_references() {
    let definition = json!({"contract_version": 2,
        "tasks": {
            "check": {"command": run("true"), "input_mapping": {"stdin": true},
                      "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}}},
            "named": {"name": "given", "command": run("true")},
            "unused": {"command": run("false")}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "check", "bindings": {"sha": {"literal": "x"}}},
            {"id": "b", "use": "check", "depends_on": ["a"], "bindings": {"sha": {"literal": "y"}}},
            {"id": "c", "use": "named"}]}}]});
    let out = extract(&definition).unwrap();
    assert!(out.definition.get("tasks").is_none());
    assert_eq!(out.tasks.len(), 3);
    let id = |name: &str| out.declared[name].clone();
    let content = |name: &str| {
        let id = id(name);
        out.tasks
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .content
            .clone()
    };
    assert_eq!(content("check")["name"], "check");
    assert_eq!(content("named")["name"], "given");
    assert_eq!(content("unused")["name"], "unused");
    let got = slots(&out.definition);
    assert_eq!(
        got[0],
        json!({"id": "a", "task": id("check"), "bindings": {"sha": {"literal": "x"}}})
    );
    assert_eq!(got[1]["task"], json!(id("check")));
    assert_eq!(got[2], json!({"id": "c", "task": id("named")}));
    assert!(!references(&out.definition).contains(&id("unused")));
}

/// 실패 때 만들어질 inline fallback 정의(중첩 포함)의 내용도 꺼낸다. 언제 무엇 다음에 도는지는 남는다.
#[test]
fn nested_fallback_definitions_are_taken_out_too() {
    let definition = json!({"contract_version": 2, "jobs": [{"id": "main", "graph": {"tasks": [
        {"id": "a", "command": run("false"),
         "on_failure": {"kind": "fallback", "inline": {
            "name": "retry", "command": run("true"), "metadata": {"resources": {"cpu": "1"}},
            "depends_on_override": [],
            "on_failure": {"kind": "fallback", "inline": {"name": "last", "command": run("true")}}}}}]}}]});
    let out = extract(&definition).unwrap();
    assert_eq!(out.tasks.len(), 3);
    let inline = &slots(&out.definition)[0]["on_failure"]["inline"];
    let by_name = |name: &str| {
        out.tasks
            .iter()
            .find(|t| t.content["name"] == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    assert_eq!(inline["task"], json!(by_name("retry").id));
    assert_eq!(inline["depends_on_override"], json!([]));
    assert!(inline.get("command").is_none() && inline.get("name").is_none());
    assert_eq!(
        inline["on_failure"]["inline"],
        json!({"task": by_name("last").id})
    );
    assert_eq!(
        by_name("retry").content,
        json!({"name": "retry", "command": run("true"), "metadata": {"resources": {"cpu": "1"}}})
    );
    assert_eq!(references(&out.definition).len(), 3);

    let mut resolved = out.definition.clone();
    let read = |id: &str| {
        Ok(out
            .tasks
            .iter()
            .find(|task| task.id == id)
            .unwrap()
            .content
            .clone())
    };
    resolve(&mut resolved, &read).unwrap();
    assert_eq!(resolved, definition);
}

/// 다른 task 나 workflow 를 가리키는 내용은 자리에 남는다. 하위 호출이 품은 정의 안의 task 는 꺼낸다.
#[test]
fn content_that_names_another_task_or_workflow_stays_on_the_job_task() {
    let inner = json!({"contract_version": 2,
        "tasks": {"work": {"command": run("true")}},
        "jobs": [{"id": "inner", "graph": {"tasks": [{"id": "w", "use": "work"}]}}]});
    let definition = json!({"contract_version": 2,
        "tasks": {"loop": {"command": {"kind": "workflow", "definition": inner, "job": "inner"}}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "command": run("true")},
            {"id": "sum", "depends_on": ["a"],
             "command": {"kind": "reduce", "inputs": ["a"], "strategy": {"kind": "concat"}}},
            {"id": "call", "command": {"kind": "workflow", "definition": "stored@1", "job": "x"}},
            {"id": "each", "use": "loop"},
            {"id": "talk", "command": {"kind": "agent", "provider": "claude",
                "session": {"kind": "from_task", "task": "a"}, "instruction": "go"}}]}}]});
    let out = extract(&definition).unwrap();
    let got = slots(&out.definition);
    assert_eq!(out.tasks.len(), 2, "a 와 하위 정의의 work");
    assert!(
        out.declared.is_empty(),
        "하위 호출 선언은 task 정의가 아니다"
    );
    assert!(got[0].get("task").is_some());
    for kept in [1, 2, 4] {
        assert_eq!(got[kept], definition["jobs"][0]["graph"]["tasks"][kept]);
    }
    // 하위 호출 선언은 쓰는 자리에 내용으로 놓이고, 그 안의 정의는 참조로 바뀌어 있다.
    assert!(got[3].get("use").is_none() && got[3].get("task").is_none());
    let nested = &got[3]["command"]["definition"];
    assert!(nested.get("tasks").is_none());
    let work = &nested["jobs"][0]["graph"]["tasks"][0];
    assert_eq!(work["id"], "w");
    assert!(work["task"].as_str().unwrap().starts_with("t-"));
    assert_eq!(references(&out.definition).len(), 2);

    let mut resolved = out.definition.clone();
    let read = |id: &str| {
        Ok(out
            .tasks
            .iter()
            .find(|task| task.id == id)
            .unwrap()
            .content
            .clone())
    };
    resolve(&mut resolved, &read).unwrap();
    let work = &resolved["jobs"][0]["graph"]["tasks"][3]["command"]["definition"]["jobs"][0]["graph"]
        ["tasks"][0];
    assert_eq!(
        work,
        &json!({"id": "w", "name": "work", "command": run("true")})
    );
}

/// 틀린 자리는 그 위치와 함께 거절한다.
#[test]
fn a_wrong_job_task_is_refused_where_it_is() {
    let at = |tasks: Value, slot: Value| {
        let definition = json!({"contract_version": 2, "tasks": tasks,
            "jobs": [{"id": "main", "graph": {"tasks": [slot]}}]});
        extract(&definition).unwrap_err().1
    };
    let decl = json!({"check": {"command": run("true")}});
    assert_eq!(
        at(decl.clone(), json!({"id": "a", "use": "missing"})),
        "/jobs/0/graph/tasks/0/use"
    );
    assert_eq!(
        at(
            decl.clone(),
            json!({"id": "a", "use": "check", "command": run("x")})
        ),
        "/jobs/0/graph/tasks/0/command"
    );
    assert_eq!(
        at(
            json!({}),
            json!({"id": "a", "task": "t-1", "command": run("x")})
        ),
        "/jobs/0/graph/tasks/0/command"
    );
    assert_eq!(
        at(json!({}), json!({"id": "a", "task": 3})),
        "/jobs/0/graph/tasks/0/task"
    );
    assert_eq!(
        at(json!({}), json!({"id": "a", "task": "../x"})),
        "/jobs/0/graph/tasks/0/task"
    );
    assert_eq!(
        at(json!({}), json!({"id": "a", "command": {"kind": "run"}})),
        "/jobs/0/graph/tasks/0"
    );
    assert_eq!(
        at(
            json!({}),
            json!({"id": "a", "command": {"kind": "run", "command": ["x"], "workspace_id": 1}})
        ),
        "/jobs/0/graph/tasks/0/command/workspace_id"
    );
    assert_eq!(
        at(
            json!({"check": {"command": run("x"), "bindings": {}}}),
            json!({"id": "a"})
        ),
        "/tasks/check/bindings"
    );
    assert_eq!(at(json!([]), json!({"id": "a"})), "/tasks");

    // 가리킨 task 가 없으면 푸는 쪽이 그 자리를 알린다.
    let mut definition = json!({"jobs": [{"graph": {"tasks": [{"id": "a", "task": "gone"}]}}]});
    let error = resolve(&mut definition, &|id| Err(format!("no task {id}"))).unwrap_err();
    assert_eq!(
        error,
        ("no task gone".into(), "/jobs/0/graph/tasks/0/task".into())
    );
}
