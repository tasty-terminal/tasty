use serde_json::json;
#[cfg(unix)]
use tasty_utils::local_path::LocalPathExt as _;

use super::*;

fn binding(v: Value) -> Result<InputBinding, serde_json::Error> {
    serde_json::from_value(v)
}

#[test]
fn bindings_read_three_forms_and_reject_unknown_or_mixed_fields() {
    assert_eq!(
        binding(json!({"literal": null})).unwrap(),
        InputBinding::Literal(Value::Null)
    );
    let from =
        binding(json!({"from_task": "stage.one", "pointer": "/a~1b", "convert": "to_string"}))
            .unwrap();
    assert_eq!(
        from,
        InputBinding::FromTask {
            source: BindingSource {
                from_task: "stage.one".into(),
                read: SourceRead::Output,
                pointer: "/a~1b".into()
            },
            convert: Some(Conversion::ToString),
        }
    );
    // 직렬화와 왕복한다.
    assert_eq!(binding(serde_json::to_value(&from).unwrap()).unwrap(), from);
    let one_of = binding(json!({"one_of": [{"from_task": "main"}, {"from_task": "fb"}]})).unwrap();
    assert_eq!(one_of.sources().len(), 2);
    assert_eq!(
        binding(serde_json::to_value(&one_of).unwrap()).unwrap(),
        one_of
    );

    assert!(binding(json!({"from_task": "a", "extra": 1})).is_err());
    assert!(binding(json!({"literal": 1, "convert": "assert"})).is_err());
    assert!(binding(json!({"pointer": "/a"})).is_err());
    assert!(binding(json!({"from_task": 3})).is_err());
}

/// 권한이 없어 열 수 없는 파일은 run 입력 파일로 받지 않는다.
#[cfg(unix)]
#[test]
fn an_unreadable_file_is_not_a_file_argument() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join_local("secret");
    std::fs::write(&f, "x").unwrap();
    assert!(check_readable_file(f.to_str().unwrap(), None).is_ok());
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
    // root 는 권한과 관계없이 열 수 있어 이 경우를 만들 수 없다.
    if std::fs::File::open(&f).is_ok() {
        return;
    }
    let why = check_readable_file(f.to_str().unwrap(), None).unwrap_err();
    assert!(why.starts_with("cannot be read"), "{why}");
    let rel = check_readable_file("secret", Some(dir.path())).unwrap_err();
    assert!(rel.starts_with("cannot be read"), "{rel}");
}

/// 심볼릭 링크는 따라가서 대상으로 판정한다. 파일 링크는 받고, 디렉터리 링크와 끊긴 링크는 받지 않는다.
#[cfg(unix)]
#[test]
fn a_symlink_is_judged_by_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join_local("data");
    std::fs::write(&f, "x").unwrap();
    let link = |name: &str, to: &std::path::Path| {
        let l = dir.path().join_local(name);
        std::os::unix::fs::symlink(to, &l).unwrap();
        l.to_str().unwrap().to_string()
    };
    assert!(check_readable_file(&link("file-link", &f), None).is_ok());
    let d = check_readable_file(&link("dir-link", dir.path()), None).unwrap_err();
    assert!(d.contains("not a regular file"), "{d}");
    let b = check_readable_file(&link("broken", &dir.path().join_local("gone")), None).unwrap_err();
    assert!(b.starts_with("cannot be read"), "{b}");
}

/// `read: session` 은 직렬화와 왕복하고, 기본값(출력)은 싣지 않는다.
#[test]
fn a_session_read_round_trips_and_the_default_is_not_written() {
    let v = json!({"from_task": "work", "read": "session", "pointer": "/surface_id"});
    let b = binding(v.clone()).unwrap();
    let InputBinding::FromTask { source, .. } = &b else {
        panic!("from_task");
    };
    assert_eq!(source.read, SourceRead::Session);
    assert_eq!(serde_json::to_value(&b).unwrap(), v);
    let plain = binding(json!({"from_task": "work"})).unwrap();
    assert!(serde_json::to_value(&plain).unwrap().get("read").is_none());
    assert!(binding(json!({"from_task": "work", "read": "files"})).is_err());
}

/// 입력에서 읽은 세션 값은 provider 가 같아야 하고 surface 가 있어야 한다.
#[test]
fn a_session_read_from_the_input_needs_the_same_provider_and_a_surface() {
    use crate::task::agent::session_from_input;
    let input =
        json!({"s": {"provider": "claude", "surface_id": 7}, "bad": {"provider": "claude"}});
    assert_eq!(session_from_input(&input, "/s", "claude"), Ok(7));
    let other = session_from_input(&input, "/s", "codex").unwrap_err();
    assert!(other.contains("provider 'claude', not 'codex'"), "{other}");
    assert!(session_from_input(&input, "/bad", "claude").is_err());
    assert!(session_from_input(&input, "/none", "claude").is_err());
}

/// 세션 값의 타입은 세션 값 자신을 받아들인다. 필드 이름을 바꾸면 값과 타입이 어긋나 잡힌다.
#[test]
fn the_session_type_accepts_a_session_value() {
    let schema = crate::task::agent::session_schema();
    let value = json!({"provider": "claude", "surface_id": 7});
    assert!(TypeDefs::default().validate(&schema, &value).is_ok());
    assert!(
        TypeDefs::default()
            .validate(&schema, &json!({"provider": "claude"}))
            .is_err()
    );
}
