//! One synchronous request's fixed presentation and outputs, independent of a View's execution APIs.
use super::window_port::{IntentOutbox, IpcWindow};
use crate::{core::CoreState, model::StructurePresentation, runtime::engine_access::EngineRef};
pub(crate) struct RequestScope<'a> {
    presentation: &'a dyn StructurePresentation,
    workspace: Option<u32>,
    surface: Option<u32>,
    recent: &'a crate::recent_files::RecentFiles,
    intents: Vec<crate::intent::DispatchedIntent>,
    #[cfg(feature = "gui")]
    approvals: Vec<QueuedApproval>,
    #[cfg(feature = "gui")]
    webview_history: Vec<(u32, crate::webview::WebViewHistoryStep)>,
    #[cfg(feature = "gui")]
    popup_proofs: &'a std::collections::HashMap<u64, String>,
    #[cfg(feature = "gui")]
    navigation_proofs: Option<std::sync::Arc<crate::app::html_runtime::NavigationProofs>>,
    #[cfg(feature = "gui")]
    view: std::sync::Weak<()>,
}
impl<'a> RequestScope<'a> {
    pub(crate) fn capture(
        state: &'a mut crate::state::RequestContext,
        engine: &CoreState,
        #[cfg(feature = "gui")] navigation_proofs: Option<
            std::sync::Arc<crate::app::html_runtime::NavigationProofs>,
        >,
    ) -> Self {
        Self {
            presentation: &state.navigation,
            workspace: engine
                .workspace_at(state.active_workspace_index(engine))
                .map(|workspace| workspace.id),
            surface: state.focused_surface_id(engine),
            recent: &state.recent_files,
            intents: Vec::new(),
            #[cfg(feature = "gui")]
            approvals: Vec::new(),
            #[cfg(feature = "gui")]
            webview_history: Vec::new(),
            #[cfg(feature = "gui")]
            popup_proofs: &state.plugin_popup_user_activated,
            #[cfg(feature = "gui")]
            navigation_proofs,
            #[cfg(feature = "gui")]
            view: state.webview_identity.clone(),
        }
    }
    pub(crate) fn finish(self) -> RequestOutputs {
        RequestOutputs {
            intents: self.intents,
            #[cfg(feature = "gui")]
            approvals: self.approvals,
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
    intents: Vec<crate::intent::DispatchedIntent>,
    #[cfg(feature = "gui")]
    approvals: Vec<QueuedApproval>,
    #[cfg(feature = "gui")]
    webview_history: Vec<(u32, crate::webview::WebViewHistoryStep)>,
}
impl RequestOutputs {
    pub(crate) fn apply(self, state: &mut crate::state::RequestContext, engine: &CoreState) {
        // gui 가 꺼지면 승인 popup 이 없어 engine 을 읽는 쪽이 사라진다.
        #[cfg(not(feature = "gui"))]
        let _ = engine;
        state.pending_intents.extend(self.intents);
        #[cfg(feature = "gui")]
        for (record, belonging) in self.approvals {
            crate::adapters::ui::popup::approval::enqueue_approval(
                state, engine, &record, belonging,
            );
        }
        #[cfg(feature = "gui")]
        state.webview_agent_nav.extend(self.webview_history);
    }
}
impl IpcWindow for RequestScope<'_> {
    fn presentation(&self) -> &dyn StructurePresentation {
        self.presentation
    }
    fn active_workspace_index(&self, engine: &CoreState) -> usize {
        self.workspace
            .and_then(|id| {
                engine
                    .workspaces()
                    .into_iter()
                    .position(|workspace| workspace.id == id)
            })
            .unwrap_or(0)
    }
    fn resolve_inherit_cwd_from_surface(
        &self,
        engine: &EngineRef<'_>,
        surface: u32,
    ) -> Option<std::path::PathBuf> {
        engine
            .runtime
            .settings
            .general
            .inherit_cwd
            .then(|| engine.local_surface_cwd(surface))
            .flatten()
    }
    fn resolve_inherit_cwd(&self, engine: &EngineRef<'_>) -> Option<std::path::PathBuf> {
        self.resolve_inherit_cwd_from_surface(engine, self.surface?)
    }
    fn recent_files(&self, kind: &str) -> Vec<String> {
        self.recent.get(kind)
    }
    fn enqueue_intents(&mut self, intents: IntentOutbox) {
        self.intents.extend(intents.into_vec());
    }
    #[cfg(feature = "gui")]
    fn enqueue_approval_popup(
        &mut self,
        _engine: &CoreState,
        record: &tasty_approval::ApprovalRecord,
        belonging: crate::app::command::NotificationBelonging,
    ) {
        self.approvals.push((record.clone(), belonging));
    }
    #[cfg(feature = "gui")]
    fn enqueue_webview_history(&mut self, surface: u32, step: crate::webview::WebViewHistoryStep) {
        self.webview_history.push((surface, step));
    }
    #[cfg(feature = "gui")]
    fn plugin_popup_user_activated(&self, plugin: &str, instance: u64) -> bool {
        self.popup_proofs
            .get(&instance)
            .is_some_and(|owner| owner == plugin)
    }
    #[cfg(feature = "gui")]
    fn take_webview_user_navigation(
        &mut self,
        engine: &EngineRef<'_>,
        plugin: &str,
        surface: u32,
        url: &str,
    ) -> bool {
        self.navigation_proofs
            .as_ref()
            .is_some_and(|proofs| proofs.take(&self.view, engine, plugin, surface, url))
    }
}
