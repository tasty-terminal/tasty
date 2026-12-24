//! 작업 출력 캡처와 실행 결과의 직렬화·저장·조회.

use super::run_stop::HANDLE_STARTED_AT_FIELD;
use super::store_keys::delete_slots;
use super::*;
use crate::reason::RUN_STREAMS;

/// 출력 뒤쪽의 실패 요약을 보존한다. 앞부분의 오류는 빠질 수 있으며 ANSI escape는 유지한다.
/// 두 tail의 JSON 이스케이프를 고려해 기본 저장소 항목 상한보다 작게 잡았다. 더 낮은 설정에서는 저장이 실패할 수 있다.
pub(super) const CAPTURE_TAIL_CAP: usize = 64 * 1024;

/// 스트림 뒤쪽의 제한된 바이트와 잘린 양. 읽기 오류도 종료로 처리해 출력이 불완전할 수 있다.
#[derive(Debug, Default)]
pub(crate) struct DrainedStream {
    pub(super) data: Vec<u8>,
    pub(super) truncated: bool,
    pub(super) dropped_bytes: u64,
}

impl DrainedStream {
    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }

    pub(super) fn to_json(&self) -> serde_json::Value {
        json!({
            "text": self.text(),
            "truncated": self.truncated,
            "dropped_bytes": self.dropped_bytes,
        })
    }
}

/// task 오류에 저장할 poll 응답 요약의 바이트 상한.
pub(super) const POLL_FAILURE_SUMMARY_CAP: usize = 2 * 1024;

/// Failed는 문자열 하나만 전달하므로 응답 JSON을 길이 제한한 진단에 포함한다.
pub(super) fn summarize_poll_response(resp: &serde_json::Value) -> String {
    let mut text = resp.to_string();
    if text.len() > POLL_FAILURE_SUMMARY_CAP {
        // UTF-8 문자 중간을 자르지 않는다.
        let mut cut = POLL_FAILURE_SUMMARY_CAP;
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("...(truncated)");
    }
    text
}

/// EOF나 읽기 오류까지 읽고 마지막 CAPTURE_TAIL_CAP 바이트만 남긴다.
/// 파이프가 찬 자식의 종료를 기다리는 교착을 피하려고 child.wait와 별도 스레드에서 실행한다.
pub(super) fn drain_capped<R: std::io::Read>(reader: R) -> DrainedStream {
    drain_capped_observed(reader, |_| {})
}

/// [`drain_capped`] 와 같되 읽은 바이트를 잘라내기 전에 `observe` 에 보인다.
pub(super) fn drain_capped_observed<R: std::io::Read>(
    mut reader: R,
    mut observe: impl FnMut(&[u8]),
) -> DrainedStream {
    let mut data = Vec::with_capacity(CAPTURE_TAIL_CAP);
    let mut dropped_bytes: u64 = 0;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                observe(&chunk[..n]);
                data.extend_from_slice(&chunk[..n]);
                if data.len() > CAPTURE_TAIL_CAP {
                    let excess = data.len() - CAPTURE_TAIL_CAP;
                    data.drain(0..excess);
                    dropped_bytes += excess as u64;
                }
            }
            Err(_) => break,
        }
    }
    if dropped_bytes > 0 {
        // 글자 중간에서 잘렸으면 그 글자의 남은 바이트도 버린다.
        let rest = data.iter().take(3).take_while(|b| **b & 0xC0 == 0x80);
        let rest = rest.count();
        data.drain(..rest);
        dropped_bytes += rest as u64;
    }
    DrainedStream {
        truncated: dropped_bytes > 0,
        dropped_bytes,
        data,
    }
}

/// 성공은 구조화된 출력으로 반환한다. 실패도 같은 출력과 종료 코드를 싣고, 종료 코드와 출력
/// tail 을 담은 오류 문자열을 실패 사유로 둔다.
pub(crate) fn shell_outcome_from_status(
    pid: u32,
    code: Option<i32>,
    success: bool,
    stdout: DrainedStream,
    stderr: DrainedStream,
) -> PollOutcome {
    let output = json!({
        "pid": pid,
        "stdout": stdout.to_json(),
        "stderr": stderr.to_json(),
    });
    if success {
        PollOutcome::Done(TaskResult {
            exit_code: code,
            output: Some(output),
            error: None,
        })
    } else {
        let (stdout_tail, stdout_note) = failure_tail(&stdout);
        let (stderr_tail, stderr_note) = failure_tail(&stderr);
        PollOutcome::Exited(TaskResult {
            exit_code: code,
            error: Some(format!(
                "{}{RUN_STREAMS}{stdout_note} ---\n{stdout_tail}\n--- stderr{stderr_note} ---\n{stderr_tail}",
                exit_summary(code),
            )),
            output: Some(output),
        })
    }
}

/// 실패 메시지에 넣는 줄기별 출력 꼬리의 바이트 상한. 전체 꼬리(최대 [`CAPTURE_TAIL_CAP`])는
/// 결과의 출력에 있다. 메시지는 task 레코드의 상태·실패·v1 결과 세 곳에 복사되므로 짧게 둔다.
/// 길게 두면 출력 사본이 넷이 되어 이스케이프가 많은 출력(빈 줄·ANSI·NUL)에서 레코드가 memory
/// 값 상한을 넘고 완료를 기록하지 못한다.
pub(super) const FAILURE_MESSAGE_TAIL_CAP: usize = POLL_FAILURE_SUMMARY_CAP;

/// 메시지에 넣을 꼬리와 줄기 머리의 잘림 표시. 버린 바이트는 수집 때 버린 것과 메시지에서 뺀 것의 합이다.
fn failure_tail(stream: &DrainedStream) -> (String, String) {
    let text = stream.text();
    let mut start = text.len().saturating_sub(FAILURE_MESSAGE_TAIL_CAP);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    let dropped = stream.dropped_bytes + start as u64;
    let note = if dropped > 0 {
        format!(" (truncated, {dropped} bytes dropped)")
    } else {
        String::new()
    };
    (text[start..].to_string(), note)
}

/// 실패한 실행의 첫 줄. 종료 코드가 없으면(Unix 에서 신호로 끝남) 그렇게 적는다.
fn exit_summary(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("Run exited with code {c}"),
        None => "Run ended without an exit code (terminated by a signal)".to_string(),
    }
}

/// 자식 종료와 출력 수집 뒤 결과를 그 프로세스(PID 와 시작 시각)와 함께 저장한다. 실패하면 경고하지만 cell에는 결과를 계속 전달한다.
pub(crate) fn persist_run_result(
    memory: &tasty_memory::writer::MemoryAccess,
    _workspace_id: u32,
    task_id: &str,
    proc: RunProc,
    outcome: &PollOutcome,
) {
    let mut value = run_outcome_to_value(outcome);
    value["pid"] = proc.pid.into();
    value[HANDLE_STARTED_AT_FIELD] = proc.started_at.into();
    let value = MemoryValue::Json(value);
    let key = run_result_key(task_id);
    let res = crate::store_call::blocking(memory, move |mem| {
        mem.put(
            HOST_OWNER,
            &Scope::Global,
            &key,
            &value,
            &PutOpts::default(),
        )
    });
    if let Err(e) = res {
        tracing::warn!("persist run_result {task_id}: {e}");
    }
}

fn is_result_of(record: &serde_json::Value, proc: RunProc) -> bool {
    let number = |key| record.get(key).and_then(|v| v.as_u64());
    number("pid") == Some(proc.pid.into())
        && (proc.started_at.is_none() || number(HANDLE_STARTED_AT_FIELD) == proc.started_at)
}

/// `proc` 이 남긴 결과. PID 나 시작 시각이 다르면 같은 task 의 다른 실행이 남긴 결과라 쓰지 않는다. 시작
/// 시각을 모르는 실행은 PID 만 본다. 읽지 못하면 오류다.
pub(crate) fn load_run_result(
    ctx: &RunnerContext,
    _workspace_id: u32,
    task_id: &str,
    proc: RunProc,
) -> tasty_agent::Result<Option<PollOutcome>> {
    let key = run_result_key(task_id);
    ctx.with_memory(move |mem| {
        let entry = mem.get(&Scope::Global, &key)?;
        Ok(match entry.map(|entry| entry.value) {
            Some(MemoryValue::Json(v)) if is_result_of(&v, proc) => run_outcome_from_value(&v),
            _ => None,
        })
    })
}

/// 실행 결과와 함께 후처리 결과도 지운다.
pub(crate) fn evict_run_result(ctx: &RunnerContext, workspace_id: u32, task_id: &str) {
    super::postprocess::evict_postprocess_result(ctx, workspace_id, task_id);
    let key = run_result_key(task_id);
    let res = ctx.with_memory(move |mem| mem.delete(HOST_OWNER, &Scope::Global, &key, None));
    if let Err(e) = res {
        tracing::warn!("evict run_result {task_id}: {e}");
    }
}

/// executor 밖의 삭제·GC도 정리할 수 있도록 task와 workspace ID로 handle을 지운다.
pub(crate) fn evict_handle_key(ctx: &RunnerContext, _workspace_id: u32, task_id: &str) {
    let key = handle_key(task_id);
    let res = ctx.with_memory(move |mem| mem.delete(HOST_OWNER, &Scope::Global, &key, None));
    if let Err(e) = res {
        tracing::warn!("evict handle {task_id}: {e}");
    }
}

/// 정상 종료를 거치지 않고 task를 삭제해도 handle과 실행 결과 키를 함께 지운다.
pub(crate) fn evict_task_side_keys(ctx: &RunnerContext, workspace_id: u32, task_id: &str) {
    evict_handle_key(ctx, workspace_id, task_id);
    evict_run_result(ctx, workspace_id, task_id);
    let id = task_id.to_string();
    if let Err(e) = ctx.with_memory(move |mem| delete_slots(mem, &id)) {
        tracing::warn!("evict slots {task_id}: {e}");
    }
}

/// [`evict_task_side_keys`]를 받은 저장소에서 한다. 키마다 실패를 로그로 남기고 다음 키로 간다.
pub(crate) fn evict_task_side_keys_in(
    mem: &mut dyn MemoryStorage,
    _workspace_id: u32,
    task_id: &str,
) {
    let scope = Scope::Global;
    for key in [
        handle_key(task_id),
        run_result_key(task_id),
        super::postprocess::postprocess_result_key(task_id),
    ] {
        if let Err(e) = mem.delete(HOST_OWNER, &scope, &key, None) {
            tracing::warn!("evict {key}: {e}");
        }
    }
    if let Err(e) = delete_slots(mem, task_id) {
        tracing::warn!("evict slots {task_id}: {e}");
    }
}

/// 재시작 뒤 Run 의 종료 결과를 회수할 수 없을 때 Unknown 사유의 머리말.
pub(crate) const RUN_RESULT_LOST: &str = "run result lost";

pub(super) fn run_outcome_to_value(outcome: &PollOutcome) -> serde_json::Value {
    match outcome {
        PollOutcome::Done(r) => json!({
            "kind": "done",
            "exit_code": r.exit_code,
            "output": r.output,
            "error": r.error,
        }),
        PollOutcome::Failed(e) => json!({
            "kind": "failed",
            "error": e,
        }),
        PollOutcome::Exited(r) => json!({
            "kind": "failed",
            "error": r.error,
            "exit_code": r.exit_code,
            "output": r.output,
        }),
        PollOutcome::Lost(reason) => json!({
            "kind": "lost",
            "reason": reason,
        }),
        PollOutcome::Active => json!({ "kind": "active" }),
        // Run 의 결과 셀에는 후처리 보고도 다른 머신에 맡긴 실행의 판정도 들어가지 않는다.
        PollOutcome::Postprocessed(_) | PollOutcome::Unconfirmed(_) => json!({ "kind": "active" }),
    }
}

pub(super) fn run_outcome_from_value(v: &serde_json::Value) -> Option<PollOutcome> {
    match v.get("kind")?.as_str()? {
        "done" => {
            let exit_code = v
                .get("exit_code")
                .and_then(|x| x.as_i64())
                .map(|x| x as i32);
            let output = v.get("output").cloned();
            let error = v
                .get("error")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            Some(PollOutcome::Done(TaskResult {
                exit_code,
                output,
                error,
            }))
        }
        "failed" => {
            let error = v.get("error")?.as_str()?.to_string();
            let exit_code = v
                .get("exit_code")
                .and_then(|x| x.as_i64())
                .map(|x| x as i32);
            let output = v.get("output").filter(|o| !o.is_null()).cloned();
            // 종료 코드·출력을 싣기 전에 저장한 실행 결과에는 둘 다 없다.
            if exit_code.is_none() && output.is_none() {
                Some(PollOutcome::Failed(error))
            } else {
                Some(PollOutcome::Exited(TaskResult {
                    exit_code,
                    output,
                    error: Some(error),
                }))
            }
        }
        "lost" => Some(PollOutcome::Lost(v.get("reason")?.as_str()?.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure_text(code: Option<i32>) -> String {
        match shell_outcome_from_status(
            1,
            code,
            false,
            DrainedStream::default(),
            DrainedStream::default(),
        ) {
            PollOutcome::Exited(r) => r.error.expect("error"),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    /// 실패 문구는 Rust 의 `Option` 표기(`Some(7)`) 없이 종료 코드를 적는다.
    #[test]
    fn a_failed_run_names_its_exit_code_in_plain_words() {
        let e = failure_text(Some(7));
        assert!(e.starts_with("Run exited with code 7\n"), "{e}");
        let e = failure_text(None);
        assert!(e.starts_with("Run ended without an exit code"), "{e}");
        for e in [failure_text(Some(7)), failure_text(None)] {
            assert!(!e.contains("Some(") && !e.contains("None"), "{e}");
        }
    }
}
