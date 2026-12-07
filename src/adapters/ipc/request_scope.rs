//! One synchronous request's fixed presentation and outputs, independent of a View's execution APIs.
#[cfg(feature = "gui")]
pub(crate) mod popup_activations;
use super::window_port::{IntentOutbox, IpcWindow};
#[cfg(feature = "gui")]
use crate::runtime::engine_access::EngineRef;
use crate::{core::CoreState, model::StructurePresentation};
/// Inputs and deferred output for a single admission attempt. This value owns no window handle.
pub(crate) struct GateScope {
    workspace: Option<u32>,
    outputs: GateOutputs,
}

impl GateScope {
    pub(crate) fn capture(state: &crate::state::RequestContext, engine: &CoreState) -> Self {
        Self::at_workspace(
            engine
                .workspace_at(state.active_workspace_index(engine))
                .map(|w| w.id),
        )
    }

    fn at_workspace(workspace: Option<u32>) -> Self {
        Self {
            workspace,
            outputs: GateOutputs::default(),
        }
    }

    pub(crate) fn finish(self) -> GateOutputs {
        self.outputs
    }

    pub(crate) fn active_workspace_index(&self, engine: &CoreState) -> usize {
        self.workspace
            .and_then(|id| {
                engine
                    .workspaces()
                    .into_iter()
                    .position(|workspace| workspace.id == id)
            })
            .unwrap_or(0)
    }
    pub(crate) fn notify(&mut self, notice: crate::app::command::NotificationPush) {
        self.outputs
            .notices
            .push((std::time::Instant::now(), notice));
    }

    #[cfg(feature = "gui")]
    pub(crate) fn enqueue_approval_popup(
        &mut self,
        record: &tasty_approval::ApprovalRecord,
        belonging: crate::app::command::NotificationBelonging,
    ) {
        self.outputs.approvals.push((record.clone(), belonging));
    }
}

/// Stable handles to an originating window's presentation and user evidence. The session
/// still owns the selected node values, terminal contents, permissions and journal.
#[derive(Clone)]
pub(crate) struct RequestPresentation {
    navigation: crate::state::navigation::NavigationState,
    workspace: Option<u32>,
    recent: crate::recent_files::RecentFiles,
    #[cfg(feature = "gui")]
    popup_proofs: popup_activations::ActivationReader,
    #[cfg(feature = "gui")]
    navigation_proofs: Option<std::sync::Arc<crate::app::html_runtime::NavigationProofs>>,
    #[cfg(feature = "gui")]
    view: std::sync::Weak<()>,
}

impl RequestPresentation {
    pub(crate) fn capture(
        state: &crate::state::RequestContext,
        engine: &CoreState,
        #[cfg(feature = "gui")] navigation_proofs: Option<
            std::sync::Arc<crate::app::html_runtime::NavigationProofs>,
        >,
    ) -> Self {
        Self {
            navigation: state.navigation.clone(),
            workspace: engine
                .workspace_at(state.active_workspace_index(engine))
                .map(|workspace| workspace.id),
            recent: state.recent_files.clone(),
            #[cfg(feature = "gui")]
            popup_proofs: state.plugin_popup_user_activated.reader(),
            #[cfg(feature = "gui")]
            navigation_proofs,
            #[cfg(feature = "gui")]
            view: state.webview_identity.clone(),
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn journal_targets(
        &self,
        core: &CoreState,
        draft_selected: bool,
    ) -> (Option<u32>, Option<u32>) {
        let Some(workspace) =
            core.workspace_at(self.navigation.workspace_index(&core.workspaces()))
        else {
            return (None, None);
        };
        let selected = self.navigation.pane_id(workspace);
        let surface = selected
            .and_then(|pane| {
                let layout = workspace.pane_layout();
                let pane = layout.find_pane(pane).or_else(|| layout.first_pane())?;
                let tab = pane.tabs.get(self.navigation.tab_index(pane))?;
                self.navigation.surface_id(tab)
            })
            .filter(|_| !draft_selected);
        (Some(selected.unwrap_or(0)), surface)
    }

    /// A committed first session has no native document or popup authorization evidence yet.
    #[cfg(feature = "gui")]
    pub(crate) fn initial(
        core: &CoreState,
        restored: Option<&crate::model::RestoredPresentation>,
    ) -> Self {
        let mut navigation = crate::state::navigation::NavigationState::default();
        navigation.reconcile(&core.workspaces());
        if let Some(restored) = restored {
            navigation.restore(&core.workspaces(), restored);
        }
        Self {
            workspace: core
                .workspace_at(navigation.workspace_index(&core.workspaces()))
                .map(|w| w.id),
            navigation,
            recent: crate::recent_files::RecentFiles::load(),
            popup_proofs: Default::default(),
            navigation_proofs: None,
            view: Default::default(),
        }
    }
    pub(crate) fn begin(self) -> RequestScope {
        RequestScope {
            gate: GateScope::at_workspace(self.workspace),
            inputs: self,
            #[cfg(feature = "gui")]
            webview_history: Vec::new(),
        }
    }
}

pub(crate) struct RequestScope {
    inputs: RequestPresentation,
    gate: GateScope,
    #[cfg(feature = "gui")]
    webview_history: Vec<(u32, crate::webview::WebViewHistoryStep)>,
}

impl RequestScope {
    pub(crate) fn capture(
        state: &crate::state::RequestContext,
        engine: &CoreState,
        #[cfg(feature = "gui")] navigation_proofs: Option<
            std::sync::Arc<crate::app::html_runtime::NavigationProofs>,
        >,
    ) -> Self {
        RequestPresentation::capture(
            state,
            engine,
            #[cfg(feature = "gui")]
            navigation_proofs,
        )
        .begin()
    }

    pub(crate) fn finish(self) -> RequestOutputs {
        self.finish_with(IntentOutbox::default())
    }

    pub(crate) fn finish_with(self, intents: IntentOutbox) -> RequestOutputs {
        RequestOutputs {
            intents,
            gate: self.gate.finish(),
            #[cfg(feature = "gui")]
            webview_history: self.webview_history,
        }
    }
}
/// 승인 팝업에 넣을 레코드와 그 승인 알림의 소속.
#[cfg(feature = "gui")]
type QueuedApproval = (
    tasty_approval::ApprovalRecord,
    crate::app::command::NotificationBelonging,
);
pub(crate) struct RequestOutputs {
    gate: GateOutputs,
    intents: IntentOutbox,

    #[cfg(feature = "gui")]
    webview_history: Vec<(u32, crate::webview::WebViewHistoryStep)>,
}
impl RequestOutputs {
    /// A published local session owns the terminal between window callbacks. Apply its mark
    /// before returning to the transport so a subsequent read sees the same output cursor.
    #[cfg(feature = "gui")]
    pub(crate) fn apply_terminal_marks(
        &mut self,
        engine: &mut crate::runtime::engine_access::EngineMut<'_>,
    ) {
        self.intents.apply_terminal_marks(engine);
    }

    #[cfg(feature = "gui")]
    pub(crate) fn is_empty(&self) -> bool {
        self.intents.is_empty()
            && self.gate.notices.is_empty()
            && self.gate.approvals.is_empty()
            && self.webview_history.is_empty()
    }

    pub(crate) fn apply(self, state: &mut crate::state::RequestContext, engine: &CoreState) {
        state.pending_intents.extend(self.intents.into_intents());
        self.gate.apply(state, engine);
        #[cfg(feature = "gui")]
        state.webview_agent_nav.extend(self.webview_history);
    }
}
#[derive(Default)]
pub(crate) struct GateOutputs {
    notices: Vec<(std::time::Instant, crate::app::command::NotificationPush)>,
    #[cfg(feature = "gui")]
    approvals: Vec<QueuedApproval>,
}

impl GateOutputs {
    pub(crate) fn apply(self, state: &mut crate::state::RequestContext, engine: &CoreState) {
        #[cfg(not(feature = "gui"))]
        let _ = engine; // 이유: 승인 팝업을 넣는 GUI 경로에서만 엔진이 필요하다.
        state
            .pending_intents
            .extend(self.notices.into_iter().map(|(admitted, notice)| {
                crate::app::command::DomainIntent::from(notice).from_system_at(admitted)
            }));
        #[cfg(feature = "gui")]
        for (record, belonging) in self.approvals {
            crate::adapters::ui::popup::approval::enqueue_approval(
                state, engine, &record, belonging,
            );
        }
    }
}
impl IpcWindow for RequestScope {
    fn gate_scope(&mut self) -> &mut GateScope {
        &mut self.gate
    }
    fn presentation(&self) -> &dyn StructurePresentation {
        &self.inputs.navigation
    }
    fn active_workspace_index(&self, engine: &CoreState) -> usize {
        self.inputs.navigation.workspace_index(&engine.workspaces())
    }
    fn recent_files(&self, kind: &str) -> Vec<String> {
        self.inputs.recent.get(kind)
    }
    #[cfg(feature = "gui")]
    fn enqueue_approval_popup(
        &mut self,
        _engine: &CoreState,
        record: &tasty_approval::ApprovalRecord,
        belonging: crate::app::command::NotificationBelonging,
    ) {
        self.gate.enqueue_approval_popup(record, belonging);
    }
    #[cfg(feature = "gui")]
    fn enqueue_webview_history(&mut self, surface: u32, step: crate::webview::WebViewHistoryStep) {
        self.webview_history.push((surface, step));
    }
    #[cfg(feature = "gui")]
    fn plugin_popup_user_activated(&self, plugin: &str, instance: u64) -> bool {
        self.inputs.popup_proofs.confirmed(plugin, instance)
    }
    #[cfg(feature = "gui")]
    fn take_webview_user_navigation(
        &mut self,
        engine: &EngineRef<'_>,
        plugin: &str,
        surface: u32,
        url: &str,
    ) -> bool {
        self.inputs
            .navigation_proofs
            .as_ref()
            .is_some_and(|proofs| proofs.take(&self.inputs.view, engine, plugin, surface, url))
    }
}
