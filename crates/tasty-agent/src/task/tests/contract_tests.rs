use serde_json::{Value, json};

use super::*;
use crate::task::runs::{ping, run_of};
use crate::task::types::{TypeErrorKind, TypedValue};

fn contract(v: Value) -> TaskContract {
    serde_json::from_value(v).expect("contract")
}

fn task(id: &str, command: TaskCommand, contract: TaskContract) -> Task {
    Task {
        command,
        contract,
        ..run_of(id, ping(), Value::Null)
    }
}

fn run() -> TaskCommand {
    TaskCommand::Run {
        command: vec!["true".into()],
        cwd: None,
    }
}

fn custom() -> TaskCommand {
    TaskCommand::Custom {
        ipc_method: "system.ping".into(),
        params: Value::Null,
        poll: None,
    }
}

fn reduce(strategy: ReducerStrategy) -> TaskCommand {
    TaskCommand::Reduce { strategy }
}

fn v2() -> TaskContract {
    contract(json!({"contract_version": 2}))
}

#[test]
fn contract_json_rejects_unknown_fields_and_other_versions() {
    assert!(
        serde_json::from_value::<TaskContract>(json!({"contract_version": 2, "output": {}}))
            .is_err()
    );
    let v1 = contract(json!({"contract_version": 1}));
    assert!(check_contract(&v1, &run()).is_err());
    assert!(check_contract(&v2(), &run()).is_ok());
}

#[test]
fn kind_defaults_are_int64_json_unit_and_strategy_specific() {
    assert_eq!(default_output_schema(&run()), TypeSchema::int64());
    assert_eq!(default_output_schema(&custom()), TypeSchema::json());
    assert_eq!(
        default_output_schema(&TaskCommand::WaitBarrier {
            name: Some("b".into())
        }),
        TypeSchema::unit()
    );
    assert_eq!(
        default_output_schema(&reduce(ReducerStrategy::ConcatText)),
        TypeSchema::string()
    );
    assert_eq!(
        default_output_schema(&reduce(ReducerStrategy::All)),
        reduce_all_record_list_schema()
    );
    assert_eq!(v2().input_schema(), TypeSchema::unit());
}

#[test]
fn run_and_barrier_outputs_cannot_be_redeclared() {
    let as_string = contract(json!({"contract_version": 2, "output_schema": {"type": "string"}}));
    assert!(check_contract(&as_string, &run()).is_err());
    assert!(
        check_contract(
            &as_string,
            &TaskCommand::WaitBarrier {
                name: Some("b".into())
            }
        )
        .is_err()
    );
    assert!(check_contract(&as_string, &custom()).is_ok());
    let exit = contract(json!({"contract_version": 2, "allowed_exit_codes": [0, 7]}));
    assert!(check_contract(&exit, &run()).is_ok());
    assert!(check_contract(&exit, &custom()).is_err());
}

/// 레코드의 출력은 json 이라 합친 값은 끝날 때 검사한다. 정의에서는 전략이 낼 수 없는 타입만 거절한다.
#[test]
fn a_reduce_declares_only_a_type_its_strategy_can_make() {
    let declares =
        |schema: Value| contract(json!({"contract_version": 2, "output_schema": schema}));
    let int = declares(json!({"type": "int64"}));
    let string = declares(json!({"type": "string"}));
    let object = declares(json!({"type": "object", "fields": {}}));
    for (strategy, contract, ok) in [
        (ReducerStrategy::FirstSuccess, &int, true),
        (ReducerStrategy::ConcatText, &string, true),
        (ReducerStrategy::ConcatText, &int, false),
        (ReducerStrategy::MergeJson, &object, true),
        (ReducerStrategy::MergeJson, &string, false),
        (ReducerStrategy::All, &string, false),
    ] {
        let command = reduce(strategy.clone());
        assert_eq!(
            check_contract(contract, &command).is_ok(),
            ok,
            "{strategy:?}"
        );
        assert!(check_contract(&v2(), &command).is_ok(), "{strategy:?}");
    }
}

/// 전처리는 run·agent 에만 붙고, 선언은 실행 파일과 유한한 제한 시간을 가져야 한다.
#[test]
fn a_preprocess_applies_to_run_and_needs_a_finite_limit() {
    let with = |timeout_ms: u64| {
        contract(json!({"contract_version": 2,
            "preprocess": {"command": ["fetch"], "timeout_ms": timeout_ms}}))
    };
    assert!(check_contract(&with(10), &run()).is_ok());
    let f = check_contract(&with(0), &run()).unwrap_err();
    assert!(f.message.contains("preprocess timeout_ms"), "{}", f.message);
    let f = check_contract(&with(10), &custom()).unwrap_err();
    assert!(
        f.message.contains("preprocess applies to run and agent"),
        "{}",
        f.message
    );
}

fn reported(exit_code: Option<i32>, output: Option<Value>, error: Option<&str>) -> TaskResult {
    TaskResult {
        exit_code,
        output,
        error: error.map(str::to_string),
    }
}

#[test]
fn run_output_is_the_exit_code_with_streams_kept_as_raw() {
    let t = task("r", run(), v2());
    let streams = json!({"pid": 1, "stdout": {"text": "hi\n"}});
    let r = finalize_result(&t, &reported(Some(7), Some(streams.clone()), None));
    assert!(r.has_output);
    assert_eq!(r.output, TypedValue::Int64(7));
    assert_eq!(r.raw.exit_code, Some(7));
    assert_eq!(r.raw.execution, Some(streams));
    assert_eq!(r.provenance.output_source, "run.exit_code");

    // Task 밖에서 결과만 직렬화해도 int64 는 10진 문자열이다.
    let alone = serde_json::to_value(&r).unwrap();
    assert_eq!(alone["output"], json!("7"));
    assert_eq!(alone["raw"]["exit_code"], json!(7));

    let no_code = finalize_result(&t, &reported(None, None, None));
    assert!(!no_code.has_output);
    assert_eq!(no_code.error.unwrap().stage, FailureStage::Execution);
}

#[test]
fn unit_output_is_a_confirmed_null_not_a_missing_output() {
    let t = task(
        "b",
        TaskCommand::WaitBarrier {
            name: Some("x".into()),
        },
        v2(),
    );
    let r = finalize_result(&t, &reported(None, None, None));
    assert!(r.has_output);
    assert_eq!(r.output, TypedValue::Null);
    let text = serde_json::to_value(&r).unwrap();
    // null 출력도 필드로 직렬화돼 부재와 구별된다.
    assert_eq!(text["has_output"], json!(true));
    assert!(text.as_object().unwrap().contains_key("output"));

    let c = task("c", custom(), v2());
    let none = finalize_result(&c, &reported(None, None, None));
    assert!(!none.has_output);
    assert_eq!(none.error.unwrap().stage, FailureStage::OutputValidation);
}

#[test]
fn business_values_like_false_or_revise_are_valid_outputs_and_bad_values_are_type_errors() {
    let verdict = contract(json!({
        "contract_version": 2,
        "output_schema": {"type": "enum", "values": ["pass", "revise", "review"]}
    }));
    let t = task("v", custom(), verdict.clone());
    let ok = finalize_result(&t, &reported(None, Some(json!("revise")), None));
    assert!(ok.has_output && ok.error.is_none());
    assert_eq!(ok.output, TypedValue::String("revise".into()));

    let bad = finalize_result(&t, &reported(None, Some(json!("unknown")), None));
    assert!(!bad.has_output);
    let e = bad.error.unwrap();
    assert_eq!(e.stage, FailureStage::OutputValidation);
    assert_eq!(e.task_id.as_deref(), Some("v"));
    let te = e.type_error.unwrap();
    assert_eq!(te.kind, TypeErrorKind::UnknownEnumValue);
    assert_eq!(te.expected, "enum(pass|revise|review)");

    let flag = contract(json!({"contract_version": 2, "output_schema": {"type": "boolean"}}));
    let f = task("f", custom(), flag.clone());
    let r = finalize_result(&f, &reported(None, Some(json!(false)), None));
    assert!(r.has_output && r.error.is_none());
}

#[test]
fn int64_submissions_keep_or_reject_without_conversion() {
    let int = contract(json!({"contract_version": 2, "output_schema": {"type": "int64"}}));
    let t = task("i", custom(), int.clone());
    let kind = |v: Value| {
        finalize_result(&t, &reported(None, Some(v), None))
            .error
            .and_then(|e| e.type_error)
            .map(|e| e.kind)
    };
    assert_eq!(kind(json!(42)), None);
    assert_eq!(kind(json!("42")), None);
    assert_eq!(kind(json!("4 2")), Some(TypeErrorKind::TypeMismatch));
    assert_eq!(kind(json!(1.5)), Some(TypeErrorKind::NotInteger));
    assert_eq!(
        kind(serde_json::from_str("9223372036854775808").unwrap()),
        Some(TypeErrorKind::OutOfRange)
    );
}

#[test]
fn execution_failures_keep_the_reported_error_and_project_to_the_untyped_fields() {
    let t = task("x", run(), v2());
    let r = finalize_result(&t, &reported(None, None, Some("spawn failed")));
    assert!(!r.has_output);
    let e = r.error.clone().unwrap();
    assert_eq!(e.stage, FailureStage::Execution);
    assert_eq!(e.message, "spawn failed");
    let plain = project_untyped(&r);
    assert_eq!(plain.output, None);
    assert_eq!(plain.error.as_deref(), Some("spawn failed"));

    let ok = finalize_result(&t, &reported(Some(0), Some(json!({})), None));
    let plain = project_untyped(&ok);
    // 투영은 무타입 JSON 이라 wire 형식이다.
    assert_eq!(plain.output, Some(json!("0")));
    assert_eq!(plain.exit_code, Some(0));
}
