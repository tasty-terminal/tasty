//! workflow workspace 를 담는 engine. 모든 task 가 그 workspace 에서 돈다.
//!
//! 디스플레이 윈도우 레이아웃 0번([`DisplayId::WORKFLOW`])을 쓰는 engine 하나를 첫 창이 뜬 뒤에 창 없이
//! 열어 보관(parked)해 둔다. "Display windows…" 목록에서 열면 디스플레이 윈도우가 이 engine 을 이어받고,
//! 그 창을 닫으면 engine 은 다시 보관으로 돌아간다. 터미널과 task 는 그 사이에 끊기지 않는다.

use std::time::Instant;

use crate::App;
use crate::app::journal::display_ledger::DisplayLedgerEntry;
use crate::runtime::engine::engine_session::EngineId;
use crate::runtime::journaling::journal_product::EngineSelection;
use crate::runtime::journaling::layout_stream::DisplayId;

/// workflow engine 을 여는 단계.
#[derive(Debug, Default)]
pub(crate) enum WorkflowEngine {
    /// 아직 열지 않았다.
    #[default]
    Absent,
    /// 열기를 요청했고 확정을 기다린다.
    Opening {
        engine: EngineId,
        plugin_deadline: Option<Instant>,
        /// 여는 동안 온 창 요청. 임시 engine 자리가 하나뿐이라 지금은 만들 수 없다. 열리거나 실패한 뒤
        /// 온 순서대로 다시 보낸다.
        held: Vec<crate::AppEvent>,
    },
    /// 열려 있다(보관 중이거나 디스플레이 윈도우에 붙어 있다).
    Open,
    /// 열지 못했다. workflow workspace 가 없어 거절된 제출이 있으면 그때 한 번 더 연다.
    Failed,
}

impl WorkflowEngine {
    /// 여는 중인 동안에는 다른 engine 을 새로 열지 않는다. 임시 engine 자리가 하나뿐이기 때문이다.
    pub(crate) fn is_opening(&self) -> bool {
        matches!(self, Self::Opening { .. })
    }

    /// 여는 중이면 창 요청을 맡아 두고 `None` 을, 아니면 그 요청을 그대로 돌려준다.
    pub(crate) fn hold(&mut self, request: crate::AppEvent) -> Option<crate::AppEvent> {
        match self {
            Self::Opening { held, .. } => {
                held.push(request);
                None
            }
            _ => Some(request),
        }
    }

    /// 여는 단계를 끝내고 맡아 둔 창 요청을 온 순서대로 돌려준다.
    fn settle(&mut self, next: Self) -> Vec<crate::AppEvent> {
        match std::mem::replace(self, next) {
            Self::Opening { held, .. } => held,
            _ => Vec::new(),
        }
    }

    /// 열지 못한 뒤에 제출이 거절됐으면(`refused_submission`) 처음부터 다시 연다.
    fn retry_after(&mut self, refused_submission: bool) {
        if matches!(self, Self::Failed) && refused_submission {
            *self = Self::Absent;
        }
    }
}

/// 디스플레이 0번을 이어서 열지(`true`), 비우고 새로 만들지(`false`). 열 수 없으면 `None` 이다.
///
/// workspace 가 하나도 없는 기록(첫 workspace 가 저장되기 전에 끝난 실행이 남긴다)은 손상이 아니다.
/// 비우고 새로 만든다. 레이아웃 복원을 끈 실행도 같은 레이아웃을 비우고 시작한다.
fn resumes(entry: Option<&DisplayLedgerEntry>, restore_layout: bool) -> Option<bool> {
    match entry {
        None => Some(false),
        Some(entry) if entry.retired || entry.damaged => None,
        Some(entry) => Some(entry.summary.is_some() && restore_layout),
    }
}

impl App {
    /// workflow engine 을 한 단계 진행한다. 매 회차 부른다.
    pub(crate) fn poll_workflow_engine(&mut self) {
        match self.workflow_engine {
            WorkflowEngine::Absent => self.begin_workflow_engine(),
            WorkflowEngine::Opening { engine, .. } => self.finish_workflow_engine(engine),
            WorkflowEngine::Open => self.sync_workflow_workspace(),
            WorkflowEngine::Failed => {
                let refused = self.services.tasks.take_workflow_workspace_wanted();
                self.workflow_engine.retry_after(refused);
            }
        }
    }

    fn begin_workflow_engine(&mut self) {
        // 첫 창이 뜬 뒤(GPU가 없어 창 없이 부팅했으면 그 engine을 보관한 뒤), 다른 engine 을 여는 중이 아닐 때 시작한다.
        if self.shows_preboot_screen()
            || self.state.shutdown.is_some()
            || self.pending_window.is_some()
            || self.engines.pending_id().is_some()
            || (self.engines().windows().next().is_none() && !self.gpu_outage.active())
        {
            return;
        }
        let Some(settings) = self
            .any_main_engine()
            .map(|engine| engine.runtime.settings.clone())
        else {
            return;
        };
        let id = DisplayId::WORKFLOW;
        let entry = self.journal.display_ledger().entry(id);
        let Some(resume) = resumes(entry, settings.general.restore_layout) else {
            tracing::error!(?entry, "the workflow workspace layout cannot be opened");
            self.workflow_engine = WorkflowEngine::Failed;
            return;
        };
        if let Err(error) = self.ensure_engine_and_plugins((80, 24), &settings, Some(id)) {
            tracing::error!(%error, "the workflow workspace engine was not created");
            self.workflow_engine = WorkflowEngine::Failed;
            return;
        }
        let Some(engine) = self.engines.pending_id() else {
            self.workflow_engine = WorkflowEngine::Failed;
            return;
        };
        let Some(session) = self.engines.session_mut(engine) else {
            self.workflow_engine = WorkflowEngine::Failed;
            return;
        };
        if let Err(error) = self
            .journal
            .begin_engine(session, EngineSelection::Display { id, resume })
        {
            tracing::error!(%error, "the workflow workspace engine was not opened");
            if self.engines.begin_retiring_pending(engine) {
                self.engines.mark_retiring_release(engine);
            }
            self.workflow_engine = WorkflowEngine::Failed;
            return;
        }
        self.workflow_engine = WorkflowEngine::Opening {
            engine,
            plugin_deadline: None,
            held: Vec::new(),
        };
    }

    /// 창을 기다리는 engine 과 같은 조건이 모두 맞으면 View 상태를 만들어 보관한다.
    fn finish_workflow_engine(&mut self, id: EngineId) {
        if let Some(error) = self.journal.halt_reason().map(str::to_owned) {
            self.fail_workflow_engine(id, &error, false);
            return;
        }
        if let Some(error) = self.journal.take_refused_opening(id) {
            self.fail_workflow_engine(id, &error, false);
            return;
        }
        if self.engines.journal_binding(id).is_none() {
            return;
        }
        let deadline = match &mut self.workflow_engine {
            WorkflowEngine::Opening {
                plugin_deadline, ..
            } => *plugin_deadline.get_or_insert_with(|| {
                Instant::now() + crate::app::startup::boot_machine::PLUGIN_WAIT_DEADLINE
            }),
            _ => return,
        };
        let needed = self.boot_required_plugin_kinds();
        if !self.boot_pump_step_plugins_registered(&needed) && Instant::now() < deadline {
            return;
        }
        let Some(session) = self.engines.session_mut(id) else {
            self.settle_workflow_engine(WorkflowEngine::Failed);
            return;
        };
        if let Err(error) = self.journal.poll_restore_bootstrap(session) {
            self.fail_workflow_engine(id, &error, true);
            return;
        }
        if !self.journal.is_ready(id) {
            return;
        }
        if self
            .engines
            .session_mut(id)
            .is_some_and(|session| session.core_state.workspaces().is_empty())
        {
            let error = match self.journal.take_first_workspace_failure(id) {
                Some(reason) => reason,
                None => "its first workspace was not created".into(),
            };
            self.fail_workflow_engine(id, &error, true);
            return;
        }
        let presentation = self.journal.take_restored_presentation(id);
        let state = match self.assemble_app_state(presentation) {
            Ok(state) => state,
            Err(error) => {
                self.fail_workflow_engine(id, &error, true);
                return;
            }
        };
        if self.engines.park_pending(state).is_none() {
            tracing::error!("the workflow workspace engine left its pending place");
            self.settle_workflow_engine(WorkflowEngine::Failed);
            return;
        }
        self.settle_workflow_engine(WorkflowEngine::Open);
        self.sync_workflow_workspace();
    }

    /// 여는 단계를 끝낸다. 그 동안 맡아 둔 창 요청을 이벤트 루프에 다시 보내 이어서 만들게 한다.
    fn settle_workflow_engine(&mut self, next: WorkflowEngine) {
        for request in self.workflow_engine.settle(next) {
            crate::shortcuts::send_app_event(&self.view.proxy, request);
        }
    }

    fn fail_workflow_engine(&mut self, id: EngineId, error: &str, bound: bool) {
        tracing::error!(%error, "the workflow workspace engine was not opened");
        if bound {
            self.release_failed_pending_window(id);
        } else if self.engines.begin_retiring_pending(id) {
            self.engines.mark_retiring_release(id);
        }
        self.settle_workflow_engine(WorkflowEngine::Failed);
    }

    /// task 런타임에 지금의 workflow workspace id 를 알린다. 안의 workspace 가 새로 만들어졌으면 그
    /// id 로 바뀐다.
    fn sync_workflow_workspace(&mut self) {
        let Some(workspace) = self
            .engines
            .all_sessions()
            .find(|session| session.persistence.is_workflow())
            .and_then(|session| session.core_state.workspace_at(0).map(|w| w.id))
        else {
            return;
        };
        if self.services.tasks.workflow_workspace() != Some(workspace) {
            self.services.tasks.set_workflow_workspace(workspace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayLedgerEntry, WorkflowEngine, resumes};
    use crate::app::journal::display_ledger::DisplaySummary;

    fn kept(summary: bool) -> DisplayLedgerEntry {
        DisplayLedgerEntry {
            summary: summary.then(|| DisplaySummary {
                name: "Workflow".into(),
                subtitle: String::new(),
            }),
            ..Default::default()
        }
    }

    /// 첫 workspace 가 저장되기 전에 끝난 실행이 남긴 빈 기록은 비우고 새로 만든다. 재시작마다 열리지
    /// 않는 채로 남지 않는다.
    #[test]
    fn an_empty_layout_is_reset_instead_of_refused() {
        assert_eq!(resumes(Some(&kept(false)), true), Some(false));
        assert_eq!(resumes(Some(&kept(false)), false), Some(false));
        assert_eq!(resumes(None, true), Some(false));
    }

    #[test]
    fn a_layout_with_a_workspace_resumes_only_when_layouts_are_restored() {
        assert_eq!(resumes(Some(&kept(true)), true), Some(true));
        assert_eq!(resumes(Some(&kept(true)), false), Some(false));
    }

    #[test]
    fn a_retired_or_unreadable_layout_is_not_opened() {
        let damaged = DisplayLedgerEntry {
            damaged: true,
            ..kept(true)
        };
        let retired = DisplayLedgerEntry {
            retired: true,
            ..kept(true)
        };
        assert_eq!(resumes(Some(&damaged), true), None);
        assert_eq!(resumes(Some(&retired), true), None);
    }

    /// 열지 못한 engine 은 거절된 제출이 있을 때 한 번 더 연다. 제출이 없으면 그대로 둔다.
    #[test]
    fn a_failed_engine_is_opened_again_after_a_refused_submission() {
        let mut engine = WorkflowEngine::Failed;
        engine.retry_after(false);
        assert!(matches!(engine, WorkflowEngine::Failed));
        engine.retry_after(true);
        assert!(matches!(engine, WorkflowEngine::Absent));

        let mut open = WorkflowEngine::Open;
        open.retry_after(true);
        assert!(matches!(open, WorkflowEngine::Open));
    }

    fn opening() -> WorkflowEngine {
        WorkflowEngine::Opening {
            engine: crate::runtime::engine::engine_session::EngineId::for_test(),
            plugin_deadline: None,
            held: Vec::new(),
        }
    }

    fn plugin_window(id: u64) -> crate::AppEvent {
        crate::AppEvent::PluginWindow(id)
    }

    fn ids(events: &[crate::AppEvent]) -> Vec<u64> {
        events
            .iter()
            .map(|event| match event {
                crate::AppEvent::PluginWindow(id) => *id,
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    /// 여는 동안 온 창 요청은 버리지 않는다. 열린 뒤에도 실패한 뒤에도 온 순서대로 돌려준다.
    #[test]
    fn window_requests_that_arrive_while_opening_come_back_in_order() {
        for next in [WorkflowEngine::Open, WorkflowEngine::Failed] {
            let mut engine = opening();
            assert!(engine.hold(plugin_window(1)).is_none());
            assert!(engine.hold(plugin_window(2)).is_none());

            assert_eq!(ids(&engine.settle(next)), [1, 2]);
            assert!(!engine.is_opening());
        }
    }

    /// 여는 중이 아니면 요청을 맡지 않고 그대로 돌려준다.
    #[test]
    fn a_window_request_is_not_held_outside_opening() {
        for mut engine in [
            WorkflowEngine::Absent,
            WorkflowEngine::Open,
            WorkflowEngine::Failed,
        ] {
            assert_eq!(
                ids(&[engine.hold(plugin_window(3)).expect("returned")]),
                [3]
            );
            assert!(engine.settle(WorkflowEngine::Open).is_empty());
        }
    }
}
