//! Normal transport admission for a published session. Window work retains its original
//! response channel. Requests with application-wide ordering or remote state return to App.
use super::Domain;
use crate::app::dispatch::list_global::SessionList;
use crate::app::requests_in::request_gate::{Gated, admit_on_session};
use crate::ipc::handler::{AdmittedIpc, Handled, IpcAdmission, pipeline::gate::GateProgress};
use crate::ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use crate::ipc::request_scope::{RequestOutputs, RequestPresentation};
use crate::ipc::server::{IpcCommand, send_response};
use crate::ipc::window_port::IpcWindow;
use crate::runtime::engine::engine_session::EngineId;
use std::collections::VecDeque;

pub(in crate::app) struct WindowCall {
    admitted: AdmittedIpc,
    progress: GateProgress,
}

impl WindowCall {
    pub(in crate::app) fn resume(
        self,
        app: &mut crate::app::App,
    ) -> crate::app::requests_in::ipc::IpcStep {
        let cmd = self.admitted.command();
        if expired_after_claim(cmd) {
            return crate::app::requests_in::ipc::IpcStep::Handled;
        }
        // The journal may have halted after the session thread admitted this request.
        if let Some(response) = app.journal.reject_halted_request(&cmd.request) {
            send_response(&cmd.response_tx, response);
            return crate::app::requests_in::ipc::IpcStep::Handled;
        }
        app.dispatch_admitted(self.admitted, self.progress)
    }

    fn reject(self) {
        let cmd = self.admitted.command();
        send_response(
            &cmd.response_tx,
            crate::ipc::handler::pipeline::gate::shutting_down(
                cmd.request.id.clone().unwrap_or_default(),
            ),
        );
    }
}

/// Admission has already claimed this command. A timeout here must preserve the
/// transport's post-claim outcome, including work already submitted by the gate.
fn expired_after_claim(cmd: &IpcCommand) -> bool {
    if let Some(bound) = cmd
        .request
        .response_timeout_ms
        .filter(|ms| *ms > 0)
        .map(std::time::Duration::from_millis)
        && cmd.queue_wait() >= bound
    {
        send_response(
            &cmd.response_tx,
            JsonRpcResponse::error(
                cmd.request.id.clone().unwrap_or_default(),
                crate::ipc::protocol::ERR_RESPONSE_TIMEOUT_OUTCOME_UNKNOWN,
                "request deadline passed after admission",
            ),
        );
        return true;
    }
    false
}

#[derive(Default)]
pub(in crate::app) struct WindowCalls {
    calls: VecDeque<WindowCall>,
    bytes: usize,
}
impl WindowCalls {
    fn push(&mut self, admitted: AdmittedIpc, progress: GateProgress) {
        let cmd = admitted.command();
        let bytes = cmd.wire_bytes();
        if self.calls.len() >= crate::adapters::production::tcp_ipc_server::DRAIN_BUDGET_PER_ROUND
            || self.bytes.saturating_add(bytes) > tasty_ipc::admission::QUEUED_BYTES_LIMIT
        {
            send_response(
                &cmd.response_tx,
                JsonRpcResponse::error(
                    cmd.request.id.clone().unwrap_or_default(),
                    crate::ipc::protocol::ERR_COMMAND_QUEUE_FULL,
                    "native window request queue is full",
                ),
            );
            return;
        }
        tracing::debug!(target: "tasty::ipc::presentation", method = %cmd.request.method, request_seq = %cmd.request_seq(), "queued native display request");
        self.bytes += bytes;
        self.calls.push_back(WindowCall { admitted, progress });
    }
    pub(super) fn deadline(&self) -> Option<std::time::Instant> {
        self.calls
            .iter()
            .filter_map(|call| call.admitted.command().response_deadline())
            .min()
    }
    fn expire(&mut self) {
        self.calls.retain(|call| {
            let cmd = call.admitted.command();
            if expired_after_claim(cmd) {
                self.bytes -= cmd.wire_bytes();
                false
            } else {
                true
            }
        });
    }
    /// Refuse the requests a halted journal no longer runs, so they stop holding back later ones.
    fn refuse_halted(&mut self, journal: &crate::app::journal::JournalApplication) {
        self.calls.retain(|call| {
            let cmd = call.admitted.command();
            let Some(response) = journal.reject_halted_request(&cmd.request) else {
                return true;
            };
            send_response(&cmd.response_tx, response);
            self.bytes -= cmd.wire_bytes();
            false
        });
    }
    pub(in crate::app) fn blocks_session(&self) -> bool {
        self.calls.iter().any(|call| {
            !matches!(
                call.admitted.command().request.method.as_str(),
                "ui.screenshot" | "system.gpu_stats"
            )
        })
    }
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }
    pub(in crate::app) fn next(&mut self) -> Option<WindowCall> {
        let call = self.calls.pop_front()?;
        self.bytes -= call.admitted.command().wire_bytes();
        Some(call)
    }
    pub(in crate::app) fn reject_all(&mut self) {
        while let Some(call) = self.next() {
            call.reject();
        }
    }
}

pub(super) struct SessionPresentation {
    pub(super) links: crate::app::requests_in::ipc::pin_list::Links,
    pub(super) window: Option<winit::window::WindowId>,
    /// `window.list`의 `focused`(`ViewRegistry::reports_focus`). 요청 대상을 고르는 `Domain::focus`와 다를 수 있다.
    pub(super) reports_focus: bool,
    pub(super) draft_selected: bool,
    pub(super) engine: EngineId,
    pub(super) input: RequestPresentation,
}

impl Domain {
    pub(super) fn save_effects(&mut self, id: EngineId, effects: RequestOutputs) {
        if !effects.is_empty() {
            self.effects.push((id, effects));
            if self.effects.len()
                >= crate::adapters::production::tcp_ipc_server::DRAIN_BUDGET_PER_ROUND
            {
                self.blocked = true;
            }
        }
    }

    /// Only requests whose session handler has no earlier App, global-list or namespace
    /// interception enter dispatch_engine here. Journal requests still go through admit_ipc.
    fn local_handler(request: &JsonRpcRequest) -> bool {
        matches!(
            request.method.as_str(),
            "system.info"
                | "tab.list"
                | "surface.cursor_position"
                | "surface.foreground_process"
                | "surface.is_typing"
                | "surface.send_wait_idle"
                | "terminal.tell"
                | "terminal.broadcast"
                | "terminal.respawn"
                | "pty.write"
                | "pty.send_key"
                | "pty.read"
                | "pty.wait"
                | "surface.send"
                | "surface.send_key"
                | "surface.send_combo"
                | "surface.send_to"
                | "surface.screen_text"
                | "surface.read_since_mark"
                | "surface.read_since_scan_mark"
                | "surface.parse_since_mark"
                | "surface.set_mark"
        )
    }

    fn native_observation(request: &JsonRpcRequest) -> bool {
        matches!(
            request.method.as_str(),
            "ui.screenshot"
                | "system.gpu_stats"
                | "window.list"
                | "view.list"
                | "pin.list"
                | "window.tree"
        )
    }

    /// External and plugin callers read the same rows from every published session.
    pub(super) fn collect_list(
        &self,
        list: SessionList,
        request: &JsonRpcRequest,
    ) -> JsonRpcResponse {
        let rows = self.presentations.iter().filter_map(|view| {
            let session = self.sessions.get(view.engine)?.as_ref();
            Some((
                view.window.map(u64::from),
                view.input.clone().begin(session.core),
                session,
            ))
        });
        list.collect(
            request.id.clone().unwrap_or_default(),
            &request.params,
            &self.journal,
            rows,
        )
    }

    fn poll_command(&mut self, cmd: IpcCommand, mut progress: GateProgress) {
        let list = SessionList::for_method(&cmd.request.method);
        let observation = Self::native_observation(&cmd.request);
        let Some(auth) = self.presentations.first() else {
            self.blocked = true;
            self.waiting = Some((cmd, progress));
            return;
        };
        let auth_id = auth.engine;
        let input = auth.input.clone();
        let session = self.sessions.get_mut(auth_id).expect("published session");
        let mut scope = input.begin(&session.core_state);
        let decision = admit_on_session(
            &mut self.services,
            &self.journal,
            session,
            scope.gate_scope(),
            cmd,
            &mut progress,
        );
        self.save_effects(auth_id, scope.finish());
        let admitted = match decision {
            IpcAdmission::Answered => return,
            IpcAdmission::Pending(cmd) => {
                self.waiting = Some((cmd, progress));
                return;
            }
            IpcAdmission::Admitted(admitted) => admitted,
        };
        if observation {
            if admitted.command().request.method == "pin.list" {
                crate::app::requests_in::ipc::pin_list::Links::reply(admitted.command(), |id| {
                    self.presentations
                        .iter()
                        .find(|p| p.window.map(u64::from) == Some(id))
                        .map(|p| p.links.rows())
                });
                return;
            }
            if matches!(
                admitted.command().request.method.as_str(),
                "window.list" | "view.list"
            ) {
                let rows: Vec<_> = self
                    .presentations
                    .iter()
                    .filter_map(|p| {
                        let window = p.window?;
                        let session = self.sessions.get(p.engine)?;
                        let active = p
                            .input
                            .clone()
                            .begin(&session.core_state)
                            .active_workspace_index(&session.core_state);
                        Some(p.links.fields(crate::ipc::handler::window_info_fields(
                            window,
                            p.reports_focus,
                            &session.read(),
                            active,
                            session.persistence.display,
                        )))
                    })
                    .collect();
                let cmd = admitted.command();
                send_response(
                    &cmd.response_tx,
                    JsonRpcResponse::success(
                        cmd.request.id.clone().unwrap_or_default(),
                        serde_json::Value::Array(rows),
                    ),
                );
                return;
            }
            self.window_calls.push(admitted, progress);
            return;
        }
        let command = admitted.command();
        let request = &command.request;
        if tasty_ipc::method_meta::method_meta(tasty_ipc::alias::canonicalize(&request.method))
            .is_none()
            && !self
                .plugins
                .as_ref()
                .is_some_and(|mgr| mgr.owns_namespace(&request.method))
        {
            send_response(
                &command.response_tx,
                JsonRpcResponse::unrouted_for_external_caller(
                    request.id.clone().unwrap_or_default(),
                    &request.method,
                ),
            );
            return;
        }
        if !(list.is_some()
            || Self::local_handler(request)
            || crate::app::journal::commands::handles_request(request))
        {
            self.window_calls.push(admitted, progress);
            return;
        }
        let row = self.sessions.request_row_target(request);
        let remote = row.is_some_and(|row| {
            self.sessions.ordered().any(|s| {
                s.core_state
                    .find_workspace_index_for_id(row)
                    .and_then(|i| s.core_state.workspace_at(i))
                    .is_some_and(|w| w.mirror || w.remote_row.is_some())
            })
        });
        if remote {
            self.window_calls.push(admitted, progress);
            return;
        }
        let checked = admitted.checked();
        if self.journal.admit_ipc(command, checked.caller()) {
            return;
        }
        if self
            .plugins
            .as_ref()
            .is_some_and(|mgr| mgr.owns_namespace(&request.method))
        {
            self.window_calls.push(admitted, progress);
            return;
        }
        if let Some(list) = list {
            send_response(&command.response_tx, self.collect_list(list, request));
            return;
        }
        if request.method != "system.info"
            && crate::core::request_target::request_resource_id(&request.method, &request.params)
                .is_none()
        {
            self.window_calls.push(admitted, progress);
            return;
        }
        let target = match self.sessions.structural_target(
            self.windows.iter().copied(),
            self.main_count,
            self.focus,
            None,
            request,
        ) {
            Ok(id) => id,
            Err(message) => {
                send_response(
                    &command.response_tx,
                    JsonRpcResponse::invalid_params(
                        request.id.clone().unwrap_or_default(),
                        message,
                    ),
                );
                return;
            }
        };
        let Some(view) = self.presentations.iter().find(|v| v.engine == target) else {
            self.window_calls.push(admitted, progress);
            return;
        };
        let input = view.input.clone();
        let session = self.sessions.get_mut(target).expect("resolved session");
        let scope = input.begin(&session.core_state);
        if self
            .journal
            .defer_live_ipc(command, &checked, target, &session.as_ref())
        {
            return;
        }
        let (reply, effects) = crate::ipc::handler::dispatch_engine(
            &mut self.services,
            scope,
            &mut session.borrow_mut(),
            &checked,
        );
        let reply = reply.finish(&mut self.services, |_, request, id| {
            JsonRpcResponse::unrouted_for_external_caller(id, &request.method)
        });
        if let Some(mut effects) = effects {
            effects.apply_terminal_marks(&mut session.borrow_mut());
            self.save_effects(target, effects);
        }
        match reply {
            Handled::Now(response) => send_response(&command.response_tx, response),
            Handled::Later(deferred) => self.services.defer_reply(
                deferred.asked_by(command),
                crate::ipc::handler::ReplyTo::Ipc(command.response_tx.clone()),
            ),
            // 플러그인 호출자만 접수 결과를 받는다.
            Handled::Accepted(accepted) => {
                send_response(&command.response_tx, accepted.outside_plugin_call());
            }
        }
    }

    pub(super) fn poll_ipc(&mut self, published: &std::sync::atomic::AtomicBool) -> bool {
        self.services.poll_memory_writer();
        for session in self.sessions.ordered_mut() {
            session.runtime.terminals.adopt_started();
        }
        self.services.poll_memory_replies(self.plugins.as_mut());
        self.window_calls.expire();
        self.window_calls.refuse_halted(&self.journal);
        if self.blocked || self.window_calls.blocks_session() || self.journal.holds_requests() {
            return false;
        }
        if !published.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        if let Some((cmd, mut progress)) = self.waiting.take() {
            if expired_after_claim(&cmd) {
                // Continue with the next request.
            } else if !progress.poll(&self.services) {
                self.waiting = Some((cmd, progress));
                return false;
            } else {
                self.poll_command(cmd, progress);
            }
        }
        let mut round = crate::app::requests_in::ipc_round::IpcRound::begin();
        while published.load(std::sync::atomic::Ordering::Acquire)
            && !self.blocked
            && !self.window_calls.blocks_session()
            && self.waiting.is_none()
            && !self.journal.holds_requests()
        {
            if self.can_resume_gate() {
                let Some(gated) = self.gates.pop_ready(&self.services) else {
                    break;
                };
                match gated {
                    Gated::Ipc { cmd, progress } => self.poll_command(cmd, progress),
                    Gated::Plugin {
                        call,
                        request,
                        progress,
                    } => {
                        self.resume_plugin_call(call, request, progress);
                    }
                }
                self.services.expect_no_parked_reply();
                continue;
            }
            // A plugin call at the front waits for the window. External requests pass it, the
            // queued ones first and then new ones, in the order they arrived.
            if let Some((cmd, mut progress)) = self.gates.take_first_ipc() {
                if !progress.poll(&self.services) {
                    self.waiting = Some((cmd, progress));
                    break;
                }
                self.poll_command(cmd, progress);
                self.services.expect_no_parked_reply();
                continue;
            }
            let Some(cmd) = round.next(self.server.as_deref()) else {
                break;
            };
            if let Some(plugins) = self.plugins.as_mut() {
                plugins.set_closing_surfaces(
                    self.journal
                        .closing_surfaces(&self.sessions.ordered().collect::<Vec<_>>()),
                );
            }
            let observed = crate::app::requests_in::ipc_round::CommandObservation::begin(
                self.services.pressure(),
                &cmd,
            );
            self.poll_command(cmd, Default::default());
            self.services.expect_no_parked_reply();
            observed.finish(self.services.slow_requests());
        }
        round.finish(self.services.pressure(), self.services.dispatch())
            != tasty_ipc::dispatch::RoundEnd::Drained
            || !published.load(std::sync::atomic::Ordering::Acquire)
    }
}

impl crate::app::App {
    pub(super) fn capture_session_presentations(&self) -> Vec<SessionPresentation> {
        self.engines()
            .window_pairs()
            .filter_map(|(window, main, engine)| {
                Some((
                    self.engines.of_window(window)?,
                    Some(window),
                    &main.state,
                    engine,
                ))
            })
            .chain(
                self.engines
                    .parked_sessions()
                    .map(|(engine, view, owner)| (engine, None, view, owner)),
            )
            .map(|(engine, window, view, owner)| SessionPresentation {
                links: window.map(|w| self.window_links(w)).unwrap_or_default(),
                window,
                reports_focus: window.is_some_and(|w| self.view.reports_focus(w)),
                engine,
                draft_selected: view.draft_selected(owner.core),
                input: RequestPresentation::capture(
                    view,
                    Some(self.services.navigation_proofs.clone()),
                ),
            })
            .collect()
    }

    /// 시험용: 작업 스레드에 싣는 창마다의 포커스 표시.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::app) fn published_focus_for_test(&self) -> Vec<(winit::window::WindowId, bool)> {
        self.capture_session_presentations()
            .iter()
            .filter_map(|p| Some((p.window?, p.reports_focus)))
            .collect()
    }

    pub(super) fn receive_domain_results(
        &mut self,
        waiting: Option<(IpcCommand, GateProgress)>,
        calls: WindowCalls,
        effects: Vec<(EngineId, RequestOutputs)>,
    ) {
        if waiting.is_some() || !calls.is_empty() || !self.gate_queue.is_empty() {
            crate::shortcuts::send_app_event(&self.view.proxy, crate::AppEvent::IpcReady);
        }
        if let Some((cmd, progress)) = waiting {
            self.gate_queue.park(Gated::Ipc { cmd, progress }, true);
        }
        self.native_calls = calls;
        for (engine, effects) in effects {
            if let Some(target) = self.engines_mut().resolve(engine) {
                effects.apply(target.state, target.engine.core);
            }
        }
    }
}
