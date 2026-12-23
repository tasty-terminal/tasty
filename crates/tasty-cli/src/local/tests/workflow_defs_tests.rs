use super::*;

fn definition(version: &str) -> Value {
    json!({"contract_version": 2, "name": "build-check", "version": version, "jobs": []})
}

/// 저장한 정의가 목록에 나오고, 버전을 생략하면 가장 최근에 저장한 것이 잡힌다. 같은 버전을
/// 다시 저장하면 덮어쓴다.
#[test]
fn a_saved_definition_is_listed_and_the_latest_save_is_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    let (first, _) = save(root, &tasks, &definition("1"), None, None).unwrap();
    assert_eq!(
        first.path,
        root.join_local("build-check").join_local("1.json")
    );
    tasty_utils::time::sleep(std::time::Duration::from_millis(20));
    save(root, &tasks, &definition("2"), None, None).unwrap();
    let listed: Vec<(String, String)> = list(root)
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.version))
        .collect();
    assert_eq!(
        listed,
        [
            ("build-check".to_string(), "1".to_string()),
            ("build-check".to_string(), "2".to_string())
        ]
    );
    assert_eq!(resolve(root, "build-check").unwrap().version, "2");
    assert_eq!(resolve(root, "build-check@1").unwrap().version, "1");
    assert!(resolve(root, "build-check@9").is_err());
    assert!(resolve(root, "other").is_err());
    // 이름과 버전은 인자가 정의보다 먼저다. 저장한 파일에 그 값이 적힌다.
    let (renamed, _) = save(
        root,
        &tasks,
        &definition("1"),
        Some("nightly"),
        Some("2026.12"),
    )
    .unwrap();
    let text = std::fs::read_to_string(&renamed.path).unwrap();
    let stored: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(stored["name"], "nightly");
    assert_eq!(stored["version"], "2026.12");
    assert_eq!(list(root).unwrap().len(), 3);
}

/// 이름과 버전으로 저장 폴더 밖을 가리킬 수 없다.
#[test]
fn a_name_or_version_cannot_leave_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    for (name, version) in [
        ("../x", "1"),
        ("a/b", "1"),
        ("ok", "../1"),
        ("ok", ".hidden"),
        ("", "1"),
    ] {
        assert!(
            save(root, &tasks, &definition("1"), Some(name), Some(version)).is_err(),
            "{name}@{version}"
        );
    }
    assert!(resolve(root, "../x").is_err());
    assert!(delete(root, "ok@../1", false).is_err());
    assert!(list(root).unwrap().is_empty());
}

/// 버전을 적지 않은 삭제는 `all` 이 있어야 한다. 마지막 버전을 지우면 이름도 목록에서 빠진다.
#[test]
fn deleting_needs_a_version_or_all() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    save(root, &tasks, &definition("1"), None, None).unwrap();
    save(root, &tasks, &definition("2"), None, None).unwrap();
    assert!(delete(root, "build-check", false).is_err());
    assert_eq!(
        list(root).unwrap().len(),
        2,
        "거절한 삭제는 아무것도 지우지 않는다"
    );
    assert_eq!(delete(root, "build-check@1", false).unwrap().len(), 1);
    assert_eq!(delete(root, "build-check", true).unwrap().len(), 1);
    assert!(list(root).unwrap().is_empty());
    assert!(!root.join_local("build-check").exists());
}

fn written_form() -> Value {
    json!({"contract_version": 2, "name": "review", "version": "1",
        "inputs": {"sha": {"type": "string"}},
        "tasks": {"check": {
            "input_schema": {"type": "object", "fields": {"sha": {"type": "string"}}},
            "command": {"kind": "run", "command": ["true"]},
            "input_mapping": {"stdin": true}}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "use": "check", "bindings": {"sha": {"from_input": "sha"}}},
            {"id": "b", "depends_on": ["a"], "task": {"command": {"kind": "run", "command": ["false"]}}}]}}]})
}

fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let rel = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(rel);
            }
        }
    }
    out.sort();
    out
}

/// 저장하면 정의 안에 적힌 task 가 `tasks` 폴더로 나오고, 저장된 정의는 자리마다 task id 만 적는다.
#[test]
fn saving_moves_the_tasks_written_in_a_definition_to_the_task_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    let (stored, taken) = save(root, &tasks, &written_form(), None, None).unwrap();
    assert_eq!(taken.len(), 2);
    let text = std::fs::read_to_string(&stored.path).unwrap();
    let saved: Value = serde_json::from_str(&text).unwrap();
    assert!(saved.get("tasks").is_none(), "{saved}");
    let slots = saved.pointer("/jobs/0/graph/tasks").unwrap();
    for (slot, task) in slots.as_array().unwrap().iter().zip(&taken) {
        assert_eq!(slot["task"], json!(task.id));
        assert!(slot.get("use").is_none());
        let kept = tasty_agent::task_def::files::find(&tasks, &task.id, None).unwrap();
        assert_eq!(
            tasty_agent::task_def::files::read(&kept).unwrap(),
            task.content
        );
    }
    assert_eq!(slots[0]["bindings"], json!({"sha": {"from_input": "sha"}}));
    assert_eq!(slots[1]["depends_on"], json!(["a"]));
    assert_eq!(files_under(root), ["review/1.json"]);
    assert_eq!(load(&stored).unwrap(), saved);
    assert_eq!(std::fs::read_to_string(&stored.path).unwrap(), text);
}

/// task 정의가 아닌 내용이 적힌 정의는 아무것도 저장하지 않고 위치와 함께 거절한다.
#[test]
fn a_definition_with_a_broken_task_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    let mut broken = written_form();
    broken["jobs"][0]["graph"]["tasks"][1]["task"]["command"] = json!({"kind": "run"});
    let error = save(root, &tasks, &broken, None, None).unwrap_err();
    let error = error.to_string();
    assert!(error.contains("/jobs/0/graph/tasks/1/task"), "{error}");
    assert!(
        files_under(dir.path()).is_empty(),
        "{:?}",
        files_under(dir.path())
    );
}

/// 자리가 task id 도 호출도 아닌 저장 파일은 그 파일과 자리의 위치를 알리고 거절한다. 파일은 그대로다.
#[test]
fn a_stored_file_whose_tasks_are_not_named_by_id_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let run = json!({"kind": "run", "command": ["true"]});
    let call = |slot: Value| json!({"job": "m", "definition": {"jobs": [{"id": "m", "graph": {"tasks": [slot]}}]}});
    let first = "/jobs/0/graph/tasks/0";
    let path = root.join_local("review").join_local("1.json");
    let store = |slot: Value| {
        let definition = json!({"tasks": {"check": {"command": run}},
            "jobs": [{"id": "main", "graph": {"tasks": [slot]}}]});
        put(&path, definition.to_string().as_bytes());
        (load(&resolve(root, "review").unwrap()), definition)
    };
    for (slot, location) in [
        (json!({"id": "a", "command": run}), first.to_string()),
        (json!({"id": "a", "use": "check"}), first.to_string()),
        (
            json!({"id": "a", "task": {"command": run}}),
            first.to_string(),
        ),
        (json!({"id": "a", "task": "../x"}), first.to_string()),
        (
            json!({"id": "a", "call": call(json!({"id": "in", "use": "check"}))}),
            format!("{first}/call/definition{first}"),
        ),
    ] {
        let (read, definition) = store(slot);
        let error = read.unwrap_err().to_string();
        assert!(error.contains(path.to_str().unwrap()), "{error}");
        assert!(
            error.contains(&format!("{location}:")),
            "{location}: {error}"
        );
        assert_eq!(files_under(dir.path()), ["workflows/review/1.json"]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            definition.to_string()
        );
    }
    for slot in [
        json!({"id": "a", "task": "check"}),
        json!({"id": "a", "call": call(json!({"id": "in", "task": "check"}))}),
        json!({"id": "a", "call": {"job": "m", "definition": "other@1"}}),
    ] {
        assert!(store(slot).0.is_ok());
    }
}

/// 같은 정의를 동시에 저장해도 서로의 옆 파일을 건드리지 않아 모두 성공한다.
#[test]
fn saving_the_same_definition_at_the_same_time_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = &dir.path().join_local("tasks");
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..50 {
                    save(root, tasks, &written_form(), None, None).unwrap();
                }
            });
        }
    });
    assert_eq!(files_under(root), ["review/1.json"]);
    assert!(load(&resolve(root, "review").unwrap()).is_ok());
}

fn put(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// 풀 요소 타입의 이름에 `nullable` 을 붙인 정의도 저장된다.
#[test]
fn a_nullable_name_of_a_pool_element_type_is_still_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().join_local("workflows");
    let tasks = dir.path().join_local("tasks");
    let definition = json!({"contract_version": 2, "name": "pooled",
        "types": {"Slot": {"type": "pool_element", "pool": "p"}},
        "jobs": [{"id": "main", "graph": {"tasks": [
            {"id": "a", "task": {"command": {"kind": "run", "command": ["true"]},
             "input_schema": {"type": "object", "fields": {
                "slot": {"ref": "Slot", "nullable": true}}}}}]}}]});
    let (_, taken) = save(root, &tasks, &definition, None, None).unwrap();
    assert_eq!(
        taken[0].content["input_schema"]["fields"]["slot"],
        json!({"type": "pool_element", "pool": "p"})
    );
}
