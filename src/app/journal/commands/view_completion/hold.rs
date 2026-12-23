//! 시험이 완료 처리와 사용자 조작의 순서를 정하도록 사용자 요청의 완료를 붙잡아 둔다.
use super::*;

impl JournalApplication {
    pub(in crate::app) fn set_intent_completion_hold(&mut self, hold: bool) {
        self.commands.hold_user_intents = hold;
    }

    /// 아직 처리하지 않은 사용자 요청의 완료 수.
    pub(in crate::app) fn held_intent_completions(&self) -> usize {
        self.commands
            .completed_intents
            .iter()
            .filter(|result| result.origin.is_user())
            .count()
    }

    /// `ready` 에서 붙잡을 완료를 순서대로 대기열에 되돌리고 나머지를 돌려준다.
    pub(super) fn keep_held_intents(&mut self, ready: Vec<IntentResult>) -> Vec<IntentResult> {
        if !self.commands.hold_user_intents {
            return ready;
        }
        let (held, ready) = ready
            .into_iter()
            .partition(|result| result.origin.is_user());
        self.commands.completed_intents = held;
        ready
    }
}
