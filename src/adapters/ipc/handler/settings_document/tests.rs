//! 설정 문서 메서드의 파라미터 해석.

use tasty_utils::local_path::LocalPathExt as _;

use super::*;

fn code<T: std::fmt::Debug>(result: Result<T, JsonRpcResponse>) -> i32 {
    result.expect_err("refused").error.expect("error").code
}

#[test]
fn only_an_absolute_path_is_accepted() {
    let id = json!(1);
    for params in [json!({}), json!({"path": 3}), json!({"path": "a.toml"})] {
        assert_eq!(code(path(&params, &id)), -32602, "{params}");
    }
    let absolute = std::env::temp_dir().join_local("a.toml");
    let params = json!({ "path": absolute });
    assert_eq!(path(&params, &id).expect("absolute"), absolute);
}

#[test]
fn sections_are_known_names_without_repeats() {
    let id = json!(1);
    assert_eq!(sections(&json!({}), &id).expect("default"), None);
    let chosen = json!({"sections": ["theme", "language", "theme"]});
    assert_eq!(
        sections(&chosen, &id).expect("known"),
        Some(vec![SectionKind::Theme, SectionKind::Language])
    );
    for wrong in [json!([]), json!("theme"), json!(["themes"]), json!([1])] {
        let params = json!({ "sections": wrong });
        assert_eq!(code(sections(&params, &id)), -32602, "{params}");
    }
}

/// 두 메서드는 파일을 새로 만들 수 있어 다시 실행하면 결과가 달라진다. 같은 멱등 키의 재전송에는 첫 결과로 답한다.
#[test]
fn a_repeated_request_with_a_key_is_answered_from_the_first_result() {
    use tasty_ipc::method_meta::{KeyContract, METHOD_TABLE, MethodEffect};
    for name in ["settings.export_document", "settings.import_document"] {
        let (_, meta) = METHOD_TABLE
            .iter()
            .find(|(known, _)| *known == name)
            .expect("listed");
        assert_eq!(meta.effect, MethodEffect::Mutate, "{name}");
        assert!(matches!(meta.key_contract, KeyContract::Kept { .. }));
    }
}

#[test]
fn a_flag_is_a_boolean() {
    let id = json!(1);
    assert!(!flag(&json!({}), "dry_run", &id).expect("default"));
    assert!(flag(&json!({"dry_run": true}), "dry_run", &id).expect("set"));
    assert_eq!(
        code(flag(&json!({"dry_run": "yes"}), "dry_run", &id)),
        -32602
    );
}
