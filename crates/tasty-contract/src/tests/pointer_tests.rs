use serde_json::json;

use super::*;

#[test]
fn pointer_tokens_unescape_rfc6901_and_reject_bad_escapes() {
    assert_eq!(pointer_tokens("").unwrap(), Vec::<String>::new());
    assert_eq!(pointer_tokens("/a~1b").unwrap(), vec!["a/b"]);
    assert_eq!(pointer_tokens("/a~0b").unwrap(), vec!["a~b"]);
    assert_eq!(pointer_tokens("/x/0").unwrap(), vec!["x", "0"]);
    assert!(pointer_tokens("a").is_err());
    assert!(pointer_tokens("/a~2").is_err());
    assert!(pointer_tokens("/a~").is_err());
}

#[test]
fn schema_at_walks_fields_lists_and_json_and_reports_absence() {
    let defs = TypeDefs::default();
    let s = TypeSchema::from_json(&json!({"type": "object", "fields": {
        "count": {"type": "int64"},
        "note": {"type": "string", "optional": true},
        "kept": {"type": "string", "optional": true, "default": "x"},
        "rows": {"type": "list", "items": {"type": "boolean"}},
        "raw": {"type": "json"}
    }}))
    .unwrap();
    assert_eq!(
        schema_at(&defs, &s, "/count").unwrap(),
        (TypeSchema::int64(), false)
    );
    assert!(schema_at(&defs, &s, "/note").unwrap().1);
    assert!(!schema_at(&defs, &s, "/kept").unwrap().1);
    assert_eq!(
        schema_at(&defs, &s, "/rows/3").unwrap().0,
        TypeSchema::new(TypeKind::Boolean)
    );
    assert_eq!(
        schema_at(&defs, &s, "/raw/any/thing").unwrap().0,
        TypeSchema::json()
    );
    let e = schema_at(&defs, &s, "/missing").unwrap_err();
    assert_eq!(e.kind, TypeErrorKind::MissingField);
    assert_eq!(e.path, "/missing");
    assert_eq!(
        schema_at(&defs, &s, "/count/x").unwrap_err().kind,
        TypeErrorKind::TypeMismatch
    );
    assert!(schema_at(&defs, &s, "/rows/01").is_err());
}
