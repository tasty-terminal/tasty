//! 후처리 선언이 제출로 들어오고, 그 진행이 task 조회에 나온다.

use serde_json::{Value, json};
use tasty_agent::TaskResult;
use tasty_agent::task::Completion;
use tasty_agent::task::postprocess::{PostprocessCause, PostprocessReport};

use super::host::{Host, WS};

fn judge(postprocess: Value) -> Value {
    json!({"output_schema": {"type": "enum", "values": ["pass", "revise"]},
        "command": {"kind": "run", "command": ["true"]}, "postprocess": postprocess})
}

fn phase(host: &mut Host, task_run: &str) -> Value {
    let got = host.ok("agent.task_get", json!({ "id": task_run }));
    got["task"]["postprocess"].clone()
}

#[test]
fn a_task_carries_the_postprocess_declaration_and_reports_its_phase() {
    let mut host = Host::new();
    let task_run = host.task_run(judge(json!({"command": ["judge-cli", "--json"],
        "timeout_ms": 60000,
        "stdin": {"draft": {"from": "raw", "pointer": "/execution/stdout/text"}},
        "stdout": {"pointer": "/verdict"},
        "retry": {"max_retries": 1, "delay_ms": 1000}})));
    // 본 작업이 끝나기 전에는 후처리 단계가 아니다.
    assert_eq!(phase(&mut host, &task_run), Value::Null);

    // 러너가 본 작업을 끝낸 상태를 저장소로 만든다.
    host.start(&task_run);
    let main = TaskResult {
        exit_code: Some(0),
        output: None,
        error: None,
    };
    host.store(|s| s.complete(WS, &task_run, Completion::succeeded(None, main), 2))
        .expect("main completion");
    assert_eq!(phase(&mut host, &task_run)["state"], "pending");

    // 1번째 실행 실패 → 재시도 대기, 2번째 실행 실패 → 예산 소진으로 task 실패.
    let report = |host: &Host, run: u32, cause, exit_code| {
        let attempt = format!("{task_run}#1");
        let at = 10 * u64::from(run);
        let failed = PostprocessReport {
            exit_code,
            ..PostprocessReport::failed(run, cause, "boom")
        };
        host.store(|s| {
            s.begin_postprocess_run(WS, &task_run, &attempt, run, at)
                .expect("begin");
            let done = Completion::postprocessed(Some(attempt.clone()), failed);
            s.complete(WS, &task_run, done, at + 5).expect("report");
        });
    };
    report(&host, 1, PostprocessCause::Timeout, None);
    assert_eq!(phase(&mut host, &task_run)["run"], 2);
    report(&host, 2, PostprocessCause::NonzeroExit, Some(3));
    let got = host.ok("agent.task_get", json!({ "id": task_run }));
    assert_eq!(got["task"]["state"]["kind"], "failed", "{got}");
}

#[test]
fn an_invalid_postprocess_is_rejected_at_its_location() {
    let mut host = Host::new();
    let task = judge(json!({"command": ["judge-cli"], "timeout_ms": 0}));
    let (code, data) = host.refused("agent.task_create", json!({ "task": task }));
    assert_eq!(code, -32602);
    assert_eq!(data["location"], "/task/postprocess/timeout_ms");
}
