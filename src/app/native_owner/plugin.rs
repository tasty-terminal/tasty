//! Resume plugin calls that need only the published session or the plugin manager.
//! Calls that need a native window keep their place until the window owner returns. External
//! requests pass them meanwhile, and the plugin calls behind them wait.
use super::Domain;
use crate::app::dispatch::{
    list_global::SessionList,
    plugin_ipc::{finish_plugin_call, send_accepted_reply},
    plugin_popup_ipc::declare_popup,
};
use crate::app::requests_in::request_gate::Gated;
use crate::ipc::handler::{self, Handled, pipeline::gate};
use crate::ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::ipc::window_port::IpcWindow;
use tasty_host_plugin::manager::PendingPluginCall;
use tasty_plugin_protocol::METHOD_POPUP_DECLARE;

const INITIALIZE_INPUT_RULE: &str = "settings.initialize_input_rule";

/// 회신을 보낸 접수 결과와 그 요청을 처리한 engine. 창 스레드가 도메인을 되찾는 자리에서 접수 순서대로 적용한다.
pub(super) type AcceptedChanges = Vec<(
    crate::runtime::engine::engine_session::EngineId,
    handler::Accepted,
)>;

/// 대상을 지정한 호출은 소유 창·원격 행 판정이 필요하므로 창 스레드가 처리한다.
fn initializes_without_target(request: &JsonRpcRequest) -> bool {
    request.method == INITIALIZE_INPUT_RULE
        && request.params.get("workspace").is_none()
        && crate::core::request_target::request_resource_id(&request.method, &request.params)
            .is_none()
}

impl Domain {
    pub(super) fn can_resume_gate(&self) -> bool {
        match self.gates.front() {
            Some(Gated::Ipc { .. }) => true,
            // A halted journal refuses the call, which needs neither a session nor a window.
            Some(Gated::Plugin { request, .. })
                if self.journal.reject_halted_request(request).is_some() =>
            {
                true
            }
            Some(Gated::Plugin { request, .. }) => {
                !self.presentations.is_empty()
                    && (SessionList::for_method(&request.method).is_some()
                        || request.method == "popup.declare"
                        || request.method == "banner.declare"
                        || request.method == "window.declare"
                        || request.method == "window.undeclare"
                        || initializes_without_target(request)
                        || (matches!(
                            request.method.as_str(),
                            "surface.meta.get" | "surface.meta.list"
                        ) && handler::surface_id_param(&request.params).is_ok()))
            }
            None => false,
        }
    }

    /// Whether this thread can advance some queued request: the front one, or an external request
    /// that passes a plugin call waiting for the window.
    pub(super) fn can_advance_gate(&self) -> bool {
        self.can_resume_gate() || self.gates.has_ipc()
    }

    pub(super) fn resume_plugin_call(
        &mut self,
        call: PendingPluginCall,
        mut request: JsonRpcRequest,
        mut progress: gate::GateProgress,
    ) {
        self.plugin_calls_resumed = true;
        if !self
            .plugins
            .as_ref()
            .is_some_and(|mgr| mgr.plugin_call_is_current(&call))
        {
            return;
        }
        // Same answer and same place as prepare_ipc: before the gate consumes anything.
        if let Some(refusal) = self.journal.reject_halted_request(&request) {
            finish_plugin_call(
                &mut self.services,
                self.plugins.as_mut(),
                &call,
                Handled::Now(refusal),
            );
            return;
        }
        let caller = crate::app::App::plugin_caller(&call);
        let decision = match gate::prepare(&self.services, &mut request, &caller, &mut progress) {
            gate::Step::Pending => gate::Step::Pending,
            gate::Step::Ready(()) => {
                let auth = &self.presentations[0];
                let auth_id = auth.engine;
                let scope = auth.input.clone();
                let session = self.sessions.get_mut(auth_id).expect("published session");
                let mut scope = scope.begin(&session.core_state);
                let decision = gate::decide_scoped(
                    &mut self.services,
                    scope.gate_scope(),
                    &mut session.borrow_mut(),
                    &request,
                    &caller,
                    &mut progress,
                );
                self.save_effects(auth_id, scope.finish());
                decision
            }
        };
        let id = serde_json::Value::from(call.call_id);
        let handled = match decision {
            gate::Step::Pending => {
                self.gates.park(
                    Gated::Plugin {
                        call,
                        request,
                        progress,
                    },
                    true,
                );
                return;
            }
            gate::Step::Ready(Err(response)) => Handled::Now(response),
            gate::Step::Ready(Ok(_))
                if call.method == tasty_plugin_protocol::METHOD_BANNER_DECLARE =>
            {
                let result = self
                    .plugins
                    .as_mut()
                    .ok_or_else(|| "plugin manager unavailable".to_string())
                    .and_then(|mgr| {
                        crate::app::dispatch::plugin_banner::declare_banner(mgr, &call)
                    });
                Handled::Now(match result {
                    Ok(()) => JsonRpcResponse::success(id, serde_json::json!({})),
                    Err(e) => JsonRpcResponse::error(id, -32602, format!("banner.declare: {e}")),
                })
            }
            gate::Step::Ready(Ok(_)) if call.method == METHOD_POPUP_DECLARE => {
                match declare_popup(self.plugins.as_mut(), &call) {
                    Ok(()) => {
                        self.tool_registry_dirty = true;
                        Handled::Now(JsonRpcResponse::success(id, serde_json::json!({})))
                    }
                    Err((code, message)) => Handled::Now(JsonRpcResponse::error(id, code, message)),
                }
            }
            gate::Step::Ready(Ok(_)) if call.method == "window.declare" => {
                let result = self
                    .window_declarations
                    .declare(self.plugins.as_ref(), &call);
                Handled::Now(match result {
                    Ok(()) => JsonRpcResponse::success(id, serde_json::json!({})),
                    Err(e) => JsonRpcResponse::error(id, -32602, e),
                })
            }
            gate::Step::Ready(Ok(_)) if call.method == "window.undeclare" => {
                Handled::Now(match self.window_declarations.undeclare(&call) {
                    Ok(()) => JsonRpcResponse::success(id, serde_json::json!({})),
                    Err(e) => JsonRpcResponse::error(id, -32602, e),
                })
            }
            gate::Step::Ready(Ok(checked)) if call.method == INITIALIZE_INPUT_RULE => {
                if let Some(refusal) = handler::refuse_outside_plugin_start(
                    &call.method,
                    call.start_phase,
                    &caller,
                    id,
                ) {
                    Handled::Now(refusal)
                } else {
                    match self.dispatch_to_session(&checked) {
                        (Handled::Accepted(accepted), Some(engine)) => {
                            self.finish_accepted(&call, accepted, engine);
                            return;
                        }
                        (handled, _) => handled,
                    }
                }
            }
            gate::Step::Ready(Ok(checked)) => {
                if self
                    .plugins
                    .as_mut()
                    .is_some_and(|mgr| mgr.forward_plugin_call_to_other_namespace(&call, false))
                {
                    return;
                }
                // can_resume_gate admits lists by the same lookup, so the two cannot disagree.
                match SessionList::for_method(&checked.request().method) {
                    Some(list) => Handled::Now(self.collect_list(list, checked.request())),
                    None => self.dispatch_to_session(&checked).0,
                }
            }
        };
        finish_plugin_call(&mut self.services, self.plugins.as_mut(), &call, handled);
    }

    /// 요청의 대상 engine에서 처리하고, 처리한 engine을 함께 돌려준다.
    fn dispatch_to_session(
        &mut self,
        checked: &handler::CheckedRequest<'_>,
    ) -> (
        Handled,
        Option<crate::runtime::engine::engine_session::EngineId>,
    ) {
        let request = checked.request();
        let target = match self.sessions.structural_target(
            self.windows.iter().copied(),
            self.main_count,
            self.focus,
            None,
            request,
        ) {
            Ok(engine) => engine,
            Err(message) => {
                let id = request.id.clone().unwrap_or_default();
                return (
                    Handled::Now(JsonRpcResponse::invalid_params(id, message)),
                    None,
                );
            }
        };
        let view = self
            .presentations
            .iter()
            .find(|v| v.engine == target)
            .expect("published presentation");
        let session = self.sessions.get_mut(target).expect("published session");
        let (response, effects) = handler::dispatch_engine(
            &mut self.services,
            view.input.clone().begin(&session.core_state),
            &mut session.borrow_mut(),
            checked,
        );
        let handled = response.finish(&mut self.services, |_, request, id| {
            JsonRpcResponse::unrouted_for_external_caller(id, &request.method)
        });
        if let Some(effects) = effects {
            self.save_effects(target, effects);
        }
        (handled, Some(target))
    }

    /// 창 스레드의 `App::finish_accepted`와 같이 회신을 큐에 넣은 때만 변경을 남긴다.
    fn finish_accepted(
        &mut self,
        call: &PendingPluginCall,
        accepted: handler::Accepted,
        engine: crate::runtime::engine::engine_session::EngineId,
    ) {
        let response = accepted.response.clone();
        if send_accepted_reply(self.plugins.as_mut(), call, response) {
            self.accepted.push((engine, accepted));
        } else {
            accepted.withdraw();
        }
    }
}
