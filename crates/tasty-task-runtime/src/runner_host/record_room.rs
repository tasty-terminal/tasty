//! 결과 전 task 레코드 상한을 실행 직전에 적용한다. 상한을 넘는 정의는 결과를 줄여도 저장할 몫이 없으므로 실행하지 않는다.

use tasty_agent::Task;
use tasty_agent::task::record_limit;

use super::HostExecutor;

impl HostExecutor {
    /// 레코드가 memory 값 상한에 맞춘 결과 전 상한 안인가. 넘으면 사유를 돌려준다.
    pub(super) fn record_fits(&self, task: &Task, what: &str) -> Result<(), String> {
        // 설정값만 읽는다. writer 가 답하지 않으면(종료 중) 기본 상한으로 판정한다.
        let limit = self
            .ctx
            .store(|mem| record_limit::limit_for(mem.config().entry_max_bytes))
            .unwrap_or_else(|_| {
                record_limit::limit_for(tasty_memory::MemoryConfig::default().entry_max_bytes)
            });
        record_limit::check(task, what, limit)
    }
}
