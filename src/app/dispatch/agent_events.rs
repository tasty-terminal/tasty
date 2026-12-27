//! GUI가 가진 모든 엔진의 에이전트 이벤트를 모아 공통 전달 함수로 보낸다.

use crate::app::App;
use crate::app::command::NotificationPush;
use crate::app::ticks::task_questions::QuestionHost;
use crate::runtime::engine::engine_session::EngineId;

impl App {
    /// 창뿐 아니라 아직 App에 있거나 parked 상태인 CoreState도 포함한다.
    pub(crate) fn dispatch_pending_agent_events(&mut self) {
        use crate::app::ticks::agent_events::{emit, take_from};

        let mut events = Vec::new();
        let mut dropped = 0u64;
        let engines = self.engines();
        // 임시 engine을 창·parked보다 먼저 본다.
        for engine in engines
            .pending()
            .into_iter()
            .chain(engines.windowed_and_parked())
        {
            take_from(engine.task_scope.event_queue(), &mut events, &mut dropped);
        }
        let mut notices = std::mem::take(&mut self.task_questions);
        let events = notices.handle(self, events);
        self.task_questions = notices;
        emit(self.plugin_manager.as_mut(), events, dropped);
    }

    /// 대상이 없는 질문 알림을 저장할 엔진. 창이 없으면 남아 있는 엔진이 받는다.
    fn question_engine(&self) -> Option<EngineId> {
        self.notice_window_id()
            .and_then(|window| self.engines.of_window(window))
            .or_else(|| self.engines().parked_with_ids().next().map(|(id, _)| id))
    }
}

impl QuestionHost for App {
    fn ready(&self) -> bool {
        self.question_engine().is_some()
    }

    fn workspace_of_surface(&self, surface_id: u32) -> Option<u32> {
        self.engines().windowed_and_parked().find_map(|engine| {
            let (index, _) = engine.core.find_workspace_index_for_surface(surface_id)?;
            Some(engine.core.workspace_at(index)?.id)
        })
    }

    fn has_workspace(&self, workspace_id: u32) -> bool {
        self.engines()
            .windowed_and_parked()
            .any(|engine| engine.has_workspace(workspace_id))
    }

    fn post(&mut self, notice: NotificationPush) -> Option<u64> {
        let destination = self.question_engine()?;
        self.cascade_notification_pushed(destination, notice)
    }

    fn mark_read(&mut self, notification: u64) {
        self.cascade_notification_read(notification);
    }

    /// 전역 훅은 엔진마다 등록하므로 모든 엔진의 것을 실행한다.
    fn fire_hooks(&mut self, question: &serde_json::Value) {
        for engine in self.engines().windowed_and_parked() {
            engine.hooks.fire_task_question(question);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/task_question_notice_tests.rs"]
mod task_question_notice_tests;
