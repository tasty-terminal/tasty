//! 실패한 task 의 사유와 출력의 끝부분을 다른 머신으로 올릴 모양으로 나눈다. 로컬 실행의 사유에는 출력의 끝부분이
//! 붙어 있고, 붙이는 쪽과 떼는 쪽이 같은 표지를 쓴다.

use serde_json::{Map, Value};
use tasty_agent::task::attempt::{SHRUNK_ERROR_LIMIT, head_within};
use tasty_agent::task::preprocess::PREPROCESS_FAILED;
use tasty_agent::{TaskCommand, TaskStore};
use tasty_memory::MemoryStorage;

/// `run` 의 사유에서 출력이 시작하는 표지.
pub(crate) const RUN_STREAMS: &str = "\n--- stdout";
/// 전처리의 사유에서 표준 오류가 시작하는 표지.
pub(crate) const PREPROCESS_STDERR: &str = "; stderr: ";

/// 다른 머신으로 올릴 사유. 표준 출력과 표준 오류는 따로 올리므로([`failed_streams`]) 떼고, 기록을 줄일 때와 같은 상한으로 자른다.
pub fn without_streams(reason: &str) -> String {
    let mark = if reason.starts_with(PREPROCESS_FAILED) {
        PREPROCESS_STDERR
    } else {
        RUN_STREAMS
    };
    let said = reason.split_once(mark).map_or(reason, |(said, _)| said);
    head_within(said, SHRUNK_ERROR_LIMIT)
}

/// 실패한 실행의 `attempt` 회차가 남긴 표준 출력과 표준 오류의 끝부분 `{stdout, stderr}`. 각각
/// `{text, truncated, dropped_bytes}` 이고 크기는 출력을 모을 때의 상한 안이다. 명령을 실행하지 않았거나 그 회차의
/// 기록이 아니면 없다.
pub fn failed_streams(
    mem: &dyn MemoryStorage,
    task_run: &str,
    attempt: Option<&str>,
) -> tasty_agent::Result<Option<Value>> {
    let Some((task, _)) = TaskStore::locate(mem, &task_run.to_string())? else {
        return Ok(None);
    };
    let now = task.attempt.as_ref().map(|now| now.id.as_str());
    if attempt.is_some() && attempt != now || !matches!(task.command, TaskCommand::Run { .. }) {
        return Ok(None);
    }
    let result = task.typed_result.filter(|result| result.error.is_some());
    Ok(result.and_then(|result| streams_in(&result.raw.execution?)))
}

/// `from` 에서 표준 출력과 표준 오류만 고른다. 어느 것도 없으면 없다.
pub(crate) fn streams_in(from: &Value) -> Option<Value> {
    let found = ["stdout", "stderr"].into_iter().filter_map(|name| {
        let stream = from.get(name).filter(|stream| stream["text"].is_string())?;
        Some((name.to_string(), stream.clone()))
    });
    let found: Map<String, Value> = found.collect();
    (!found.is_empty()).then_some(Value::Object(found))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_reason_is_cut_at_the_limit_of_a_shrunk_record() {
        assert_eq!(without_streams("agent_exited: gone"), "agent_exited: gone");
        let cut = without_streams(&"가".repeat(SHRUNK_ERROR_LIMIT));
        assert!(cut.len() <= SHRUNK_ERROR_LIMIT, "{}", cut.len());
        assert!(cut.starts_with("가가"));
    }
}
