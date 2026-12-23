use serde_json::json;

use super::*;
use crate::task_def::content_id;

fn content(command: &str) -> Value {
    json!({"name": "check", "command": {"kind": "run", "command": [command]}})
}

/// 저장한 내용은 `<task id>/<판 id>.json` 에 있고, 같은 내용을 다시 저장해도 파일은 하나다.
#[test]
fn the_same_content_is_one_file_however_often_it_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let first = save(root, None, &content("true")).unwrap();
    assert_eq!(first.id, content_id(&content("true")));
    assert_eq!(
        first.path,
        root.join_local(&first.id)
            .join_local(format!("{}.json", first.version))
    );
    let text = std::fs::read_to_string(&first.path).unwrap();
    let again = save(root, None, &content("true")).unwrap();
    assert_eq!((&again.id, &again.version), (&first.id, &first.version));
    assert_eq!(std::fs::read_to_string(&again.path).unwrap(), text);
    assert_eq!(list(root).len(), 1);
    assert_eq!(read(&again).unwrap(), content("true"));
    // 옆에 쓰던 파일은 남지 않는다.
    let left: Vec<_> = std::fs::read_dir(root.join_local(&first.id))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

/// id 를 주어 저장한 task 는 판이 쌓이고, 가장 늦게 저장한 판이 지금 판이다. 앞 판을 다시 저장하면
/// 그 판이 지금 판이 된다.
#[test]
fn the_latest_save_is_the_current_version_of_a_named_task() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let wait = || tasty_utils::time::sleep(std::time::Duration::from_millis(20));
    let one = save(root, Some("build"), &content("true")).unwrap();
    wait();
    let two = save(root, Some("build"), &content("false")).unwrap();
    assert_ne!(one.version, two.version);
    assert_eq!(versions(root, "build").len(), 2);
    assert_eq!(find(root, "build", None).unwrap().version, two.version);
    assert_eq!(
        find(root, "build", Some(&one.version)).unwrap().version,
        one.version
    );
    wait();
    save(root, Some("build"), &content("true")).unwrap();
    assert_eq!(versions(root, "build").len(), 2);
    assert_eq!(find(root, "build", None).unwrap().version, one.version);

    assert_eq!(
        find(root, "build", Some(&"0".repeat(32))).unwrap_err(),
        TaskDefError::NotFound(format!("build@{}", "0".repeat(32)))
    );
    assert_eq!(
        find(root, "missing", None).unwrap_err(),
        TaskDefError::NotFound("missing".into())
    );
}

/// 지우면 모든 판이 함께 없어진다. task 정의가 아닌 내용과 폴더 밖을 가리키는 id 는 저장되지 않는다.
#[test]
fn deleting_removes_every_version_and_bad_input_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    save(root, Some("build"), &content("true")).unwrap();
    save(root, Some("build"), &content("false")).unwrap();
    save(root, None, &content("true")).unwrap();
    assert_eq!(list(root).len(), 3);
    assert_eq!(delete(root, "build").unwrap().len(), 2);
    assert!(!root.join_local("build").exists());
    assert_eq!(list(root).len(), 1);
    assert_eq!(
        delete(root, "build").unwrap_err(),
        TaskDefError::NotFound("build".into())
    );

    let before = list(root);
    assert!(save(root, Some("../x"), &content("true")).is_err());
    assert!(save(root, Some("a/b"), &content("true")).is_err());
    assert!(save(root, None, &json!({"name": "no-command"})).is_err());
    assert!(find(root, "../x", None).is_err());
    assert!(delete(root, "..").is_err());
    assert_eq!(list(root), before);
    assert!(!dir.path().parent().unwrap().join_local("x").exists());
}

/// 판 파일의 내용을 손으로 바꾸면 그 파일의 위치를 알리고 읽지 않는다. 실수가 든 내용은 저장했다 읽어도
/// 같은 판이다.
#[test]
fn a_version_file_whose_content_was_changed_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let stored = save(root, Some("build"), &content("true")).unwrap();
    std::fs::write(&stored.path, content("false").to_string()).unwrap();
    assert_eq!(
        read(&stored).unwrap_err(),
        TaskDefError::Altered(stored.path.display().to_string())
    );
    // 서식만 바꾼 파일은 같은 내용이다.
    std::fs::write(&stored.path, content("true").to_string()).unwrap();
    assert_eq!(read(&stored).unwrap(), content("true"));

    for (i, number) in [
        0.1 + 0.2,
        1.0 / 3.0,
        5e-324,
        1.7976931348623157e308,
        122.416_294_033_786_58,
    ]
    .into_iter()
    .chain((1..2000).map(|n| 1.0 / f64::from(n) * 1e17))
    .enumerate()
    {
        let mut content = content("true");
        content["metadata"] = json!({"weight": number});
        if i < 5 {
            let stored = save(root, Some("float"), &content).unwrap();
            assert_eq!(read(&stored).unwrap(), content);
        }
        let again: Value = serde_json::from_str(&content.to_string()).unwrap();
        assert_eq!(version_id(&again), version_id(&content), "{number}");
    }
}
