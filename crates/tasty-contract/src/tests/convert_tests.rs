use serde_json::json;

use super::*;

#[test]
fn conversions_are_exact_and_refuse_lossy_values() {
    assert_eq!(
        convert_value(Some(Conversion::ToString), json!(9007199254740993_i64)).unwrap(),
        json!("9007199254740993")
    );
    assert_eq!(
        convert_value(Some(Conversion::ToString), json!(false)).unwrap(),
        json!("false")
    );
    assert!(convert_value(Some(Conversion::ToString), json!(1.5)).is_err());
    assert_eq!(
        convert_value(Some(Conversion::Int64ToFloat64), json!(3)).unwrap(),
        json!(3.0)
    );
    let e = convert_value(
        Some(Conversion::Int64ToFloat64),
        json!(9007199254740993_i64),
    )
    .unwrap_err();
    assert_eq!(e.kind, TypeErrorKind::OutOfRange);
    // assert 는 값을 바꾸지 않는다. 검증은 입력 스키마가 한다.
    assert_eq!(
        convert_value(Some(Conversion::Assert), json!({"k": 1})).unwrap(),
        json!({"k": 1})
    );
}
