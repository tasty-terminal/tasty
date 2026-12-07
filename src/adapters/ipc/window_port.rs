//! Request-local presentation queries and output collection for engine handlers.
//! RequestScope owns the captured defaults and returned intents; it exposes no View or lifecycle methods.
//! Explicit GUI/debug routes run separately after the engine phase.

#[cfg(feature = "gui")]
use crate::runtime::engine_access::EngineRef;

use crate::core::CoreState;
use crate::intent::DispatchedIntent;

/// Compatibility query names over request values. Implemented by RequestScope.
pub(crate) trait IpcWindow {
    fn gate_scope(&mut self) -> &mut super::request_scope::GateScope;
    fn presentation(&self) -> &dyn crate::model::StructurePresentation;
    /// 이 창의 활성 workspace 인덱스. 대상 생략 호환 경로나 응답의 활성 표시에서 쓴다.
    /// 명시 대상이 있는 요청은 그 대상의 소속을 우선한다(docs/design/policies/focus.md).
    fn active_workspace_index(&self, engine: &CoreState) -> usize;

    /// 이 창이 기억하는 최근 파일(최신순).
    fn recent_files(&self, kind: &str) -> Vec<String>;

    /// 발행된 capability 승인 요청을 이 창의 승인 팝업 큐에 넣는다. `belonging`은 승인 알림이
    /// 레코드의 workspace에 속하는지다(활성 workspace 기본값이면 `Placed`).
    #[cfg(feature = "gui")]
    fn enqueue_approval_popup(
        &mut self,
        engine: &CoreState,
        record: &tasty_approval::ApprovalRecord,
        belonging: crate::app::command::NotificationBelonging,
    );

    /// 호출 플러그인이 소유한 열린 팝업이 사용자의 확정 입력을 받았는지 확인한다.
    #[cfg(feature = "gui")]
    fn plugin_popup_user_activated(&self, plugin_id: &str, instance_id: u64) -> bool;

    /// 호출 플러그인의 webview에서 기록한 사용자 URL인지 확인하고 기록을 소비한다.
    /// 같은 navigation은 한 번만 사용자 요청 근거로 사용할 수 있다(docs/features/file-handler/index.md).
    #[cfg(feature = "gui")]
    fn take_webview_user_navigation(
        &mut self,
        engine: &EngineRef<'_>,
        plugin_id: &str,
        surface_id: u32,
        url: &str,
    ) -> bool;

    /// 에이전트가 요청한 html surface 히스토리 이동을 이 창의 큐에 넣는다. 다음 redraw에서 적용한다.
    #[cfg(feature = "gui")]
    fn enqueue_webview_history(&mut self, surface: u32, step: crate::webview::WebViewHistoryStep);
}

/// Ordered effects produced by engine IPC handlers. Window-local popup payloads never cross here.
#[derive(Debug, Default)]
pub(crate) struct IntentOutbox(Vec<Effect>);

#[derive(Debug)]
struct Effect {
    admitted: std::time::Instant,
    body: EffectBody,
    origin: crate::intent::IntentOrigin,
    completion: Option<u64>,
}

#[derive(Debug)]
enum EffectBody {
    Domain(Box<crate::app::command::DomainIntent>),
    #[cfg(feature = "gui")]
    Convert {
        surface_id: u32,
        target: crate::intent::ConvertTarget,
    },
}

impl IntentOutbox {
    #[cfg(feature = "gui")]
    pub(super) fn apply_terminal_marks(
        &mut self,
        engine: &mut crate::runtime::engine_access::EngineMut<'_>,
    ) {
        self.0.retain(|effect| {
            if let EffectBody::Domain(intent) = &effect.body
                && let crate::app::command::DomainIntent::SetTerminalMark { surface_id } =
                    intent.as_ref()
                && effect.completion.is_none()
            {
                if let Some(terminal) = engine.find_terminal_by_id_mut(*surface_id) {
                    terminal.set_mark();
                }
                return false;
            }
            true
        });
    }

    pub(crate) fn push(&mut self, command: crate::app::command::DomainIntent) {
        self.push_effect(EffectBody::Domain(Box::new(command)), Self::agent(), None);
    }

    fn agent() -> crate::intent::IntentOrigin {
        crate::intent::IntentOrigin::Agent {
            source: crate::intent::AgentSource::Ipc,
        }
    }

    #[cfg(feature = "gui")]
    fn file_origin(
        origin: crate::file::dispatch::FileDispatchOrigin,
    ) -> crate::intent::IntentOrigin {
        use crate::file::dispatch::FileDispatchOrigin;
        match origin {
            FileDispatchOrigin::User => crate::intent::IntentOrigin::User {
                source: crate::intent::UserSource::Menu("plugin_popup"),
            },
            FileDispatchOrigin::Agent | FileDispatchOrigin::PluginUnverified => Self::agent(),
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn dispatch_file(
        &mut self,
        command: crate::app::command::DomainIntent,
        origin: crate::file::dispatch::FileDispatchOrigin,
    ) {
        self.push_effect(
            EffectBody::Domain(Box::new(command)),
            Self::file_origin(origin),
            None,
        );
    }

    #[cfg(feature = "gui")]
    pub(crate) fn convert(
        &mut self,
        surface_id: u32,
        target: crate::intent::ConvertTarget,
        origin: crate::file::dispatch::FileDispatchOrigin,
        run: u64,
    ) {
        self.push_effect(
            EffectBody::Convert { surface_id, target },
            Self::file_origin(origin),
            Some(run),
        );
    }

    fn push_effect(
        &mut self,
        body: EffectBody,
        origin: crate::intent::IntentOrigin,
        completion: Option<u64>,
    ) {
        self.0.push(Effect {
            body,
            origin,
            completion,
            admitted: std::time::Instant::now(),
        });
    }

    pub(crate) fn into_intents(self) -> impl Iterator<Item = DispatchedIntent> {
        self.0.into_iter().map(|e| DispatchedIntent {
            body: match e.body {
                EffectBody::Domain(command) => crate::intent::Intent::Domain(*command),
                #[cfg(feature = "gui")]
                EffectBody::Convert { surface_id, target } => {
                    crate::intent::Intent::ConvertSurface { surface_id, target }
                }
            },
            admitted: e.admitted,
            origin: e.origin,
            completion: e.completion,
            trace_id: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn into_vec(self) -> Vec<DispatchedIntent> {
        self.into_intents().collect()
    }

    #[cfg(any(feature = "gui", test))]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
