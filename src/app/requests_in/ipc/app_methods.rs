//! 창·플러그인 등 App 자원이 필요한 IPC 메서드를 처리한다.

mod remote;
mod task_await;

use crate::AppEvent;
use crate::adapters::ipc::handler::pipeline::params;
use crate::app::App;
use crate::app::requests_in::ipc::IpcStep;
use crate::app::window_access::engines_mut;
use crate::ipc as host_ipc;
use crate::ipc::server::{IpcCommand, send_response};
use crate::view::main::role::{RoleScope, WindowRole};

impl App {
    pub(crate) fn ipc_step_app_methods(
        &mut self,
        cmd: &IpcCommand,
        caller: &host_ipc::caller::CallerContext,
    ) -> IpcStep {
        // engine 라우터를 거치지 않는 변경도 멱등 키를 확인한다. 맡지 않은 메서드는 다음 단계가 다시 확인한다.
        if let Some(step) = host_ipc::handler::pipeline::idempotency::run_app_layer(
            caller,
            cmd,
            IpcStep::Handled,
            |step| !matches!(step, IpcStep::NotHandled),
            |relayed| self.ipc_step_app_methods(relayed, caller),
        ) {
            return step;
        }
        #[cfg(debug_assertions)]
        if cmd.request.method == "system.shutdown" {
            self.stop_plugin_file_producers();
            let response = host_ipc::protocol::JsonRpcResponse::success(
                cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
                serde_json::json!({"shutdown": true}),
            );
            send_response(&cmd.response_tx, response);
            crate::shortcuts::send_app_event(&self.view.proxy, AppEvent::Shutdown);
            return IpcStep::Shutdown;
        }
        if cmd.request.method == "system.hub_review" {
            use crate::view::ui::View as _;
            let id = cmd.request.id.clone().unwrap_or_default();
            let url = cmd
                .request
                .params
                .get("url")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let response = match crate::boot::hub_link::enqueue(url) {
                Ok(()) => {
                    if let Some(view) = self.notice_window_mut() {
                        view.mark_dirty();
                    }
                    host_ipc::protocol::JsonRpcResponse::success(
                        id,
                        serde_json::json!({"queued":true}),
                    )
                }
                Err(e) => host_ipc::protocol::JsonRpcResponse::invalid_params(id, e.to_string()),
            };
            send_response(&cmd.response_tx, response);
            return IpcStep::Handled;
        }
        if cmd.request.method == "system.gpu_stats" {
            return self.ipc_handle_system_gpu_stats(cmd);
        }
        if let Some(response) = host_ipc::handler::settings_document::dispatch(
            self,
            App::current_settings,
            cmd.request.method.as_str(),
            cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            &cmd.request.params,
        ) {
            self.services.send_handled(&cmd.response_tx, response);
            return IpcStep::Handled;
        }
        if cmd.request.method == "timer.list" {
            return self.ipc_handle_timer_list(cmd);
        }
        if cmd.request.method == "window.create" || cmd.request.method == "view.create" {
            // 이벤트 처리 뒤 창 생성 결과를 회신해 예약 접수와 실제 성공을 구별한다.
            let completion = crate::app::event::IpcCompletion::new(
                cmd.response_tx.clone(),
                cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            );
            crate::shortcuts::send_app_event(
                &self.view.proxy,
                AppEvent::CreateWindow(
                    crate::app::event::WindowRequestOrigin::Agent,
                    Some(completion),
                ),
            );
            return IpcStep::Handled;
        }
        if cmd.request.method == "window.close" || cmd.request.method == "view.close" {
            return self.ipc_handle_window_close(cmd);
        }
        // 포커스 변경은 사용자 입력 재현이므로 debug에만 제공한다.
        #[cfg(debug_assertions)]
        if cmd.request.method == "window.focus" || cmd.request.method == "view.focus" {
            return self.ipc_handle_window_focus(cmd);
        }
        if cmd.request.method == "window.tree" {
            self.read_window_tree(
                crate::app::event::IpcCompletion::new(
                    cmd.response_tx.clone(),
                    cmd.request.id.clone().unwrap_or_default(),
                ),
                false,
            );
            return IpcStep::Handled;
        }
        if cmd.request.method == "pin.list" {
            super::pin_list::Links::reply(cmd, |id| {
                self.engines()
                    .window_pairs()
                    .find(|(w, _, _)| u64::from(*w) == id)
                    .map(|(w, _, _)| self.window_links(w).rows())
            });
            return IpcStep::Handled;
        }
        if cmd.request.method == "window.list" || cmd.request.method == "view.list" {
            return self.ipc_handle_window_list(cmd);
        }
        if cmd.request.method == "ui.screenshot" {
            return self.ipc_handle_ui_screenshot(cmd);
        }
        if cmd.request.method == "clipboard.set_text" {
            return self.ipc_handle_clipboard_set_text(cmd);
        }
        if cmd.request.method.starts_with("plugin.") {
            return self.ipc_dispatch_plugin_method(cmd, caller);
        }
        if cmd.request.method == "approval.await" {
            self.ipc_dispatch_approval_await(cmd);
            return IpcStep::Handled;
        }
        if cmd.request.method == "events.fetch" {
            self.ipc_dispatch_events_fetch(cmd);
            return IpcStep::Handled;
        }
        if cmd.request.method == "agent.task_await" {
            self.ipc_dispatch_task_await(cmd);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.workspaces" {
            self.ipc_dispatch_remote_workspaces(cmd);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.offer_trust" {
            let id = cmd.request.id.clone().unwrap_or_default();
            let response = match self
                .services
                .requests
                .permissions(&cmd.request.params, caller)
            {
                Ok(value) => host_ipc::protocol::JsonRpcResponse::success(id, value),
                Err(reason) => host_ipc::protocol::JsonRpcResponse::invalid_params(id, reason),
            };
            send_response(&cmd.response_tx, response);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.request_offer" {
            let id = cmd.request.id.clone().unwrap_or_default();
            let response = match self.request_offer(&cmd.request.params, caller) {
                Ok(value) => host_ipc::protocol::JsonRpcResponse::success(id, value),
                Err(reason) => host_ipc::protocol::JsonRpcResponse::invalid_params(id, reason),
            };
            send_response(&cmd.response_tx, response);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.offer_surface" {
            self.ipc_dispatch_offer_workspace(cmd, caller, true);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.offer_workspace" {
            self.ipc_dispatch_offer_workspace(cmd, caller, false);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.attach" {
            self.ipc_dispatch_remote_attach(cmd, caller);
            return IpcStep::Handled;
        }
        if cfg!(debug_assertions) && cmd.request.method == "attach.into_gui" {
            self.ipc_dispatch_attach_into_gui(cmd, caller);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.disconnect" {
            self.ipc_dispatch_remote_disconnect(cmd);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.connect" {
            self.ipc_dispatch_remote_connect(cmd, caller);
            return IpcStep::Handled;
        }
        if cmd.request.method == "remote.refusals" {
            self.ipc_dispatch_remote_refusals(cmd);
            return IpcStep::Handled;
        }
        IpcStep::NotHandled
    }

    /// App과 플러그인 매니저가 가진 타이머의 등록 상태를 함께 조회한다.
    fn ipc_handle_timer_list(&self, cmd: &IpcCommand) -> IpcStep {
        let response = host_ipc::protocol::JsonRpcResponse::success(
            cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            self.timer_list_json(std::time::Instant::now()),
        );
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    /// 전체 wgpu 자원 수와 창별 렌더 자원·explorer view 수를 조회한다.
    fn ipc_handle_system_gpu_stats(&self, cmd: &IpcCommand) -> IpcStep {
        let response_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let windows: Vec<_> = self
            .view
            .views
            .iter()
            .map(|(id, w)| {
                serde_json::json!({
                    "window_id": u64::from(*id),
                    "main": w.as_main().is_some(),
                    "stats": w.base().gpu.resource_stats(),
                    "repaint": w.base().state.repaint.totals().to_json(),
                    // explorer store는 MainView에만 있어 다른 창은 null이다.
                    "explorer_views": w.as_main().map(|m| m.state.explorer_views.view_count()),
                })
            })
            .collect();
        // wgpu-core의 재수출 타입에 의존하지 않도록 필드 접근 macro로 JSON을 만든다.
        macro_rules! reg {
            ($r:expr) => {
                serde_json::json!({
                    "allocated": $r.num_allocated,
                    "kept_from_user": $r.num_kept_from_user,
                    "released_from_user": $r.num_released_from_user,
                })
            };
        }
        let wgpu_report = self
            .gpu_instance
            .get()
            .and_then(|instance| instance.generate_report())
            .map(|r| {
                serde_json::json!({
                    "surfaces": reg!(r.surfaces),
                    "hub": {
                        "devices": reg!(r.hub.devices),
                        "queues": reg!(r.hub.queues),
                        "buffers": reg!(r.hub.buffers),
                        "textures": reg!(r.hub.textures),
                        "texture_views": reg!(r.hub.texture_views),
                        "samplers": reg!(r.hub.samplers),
                        "bind_groups": reg!(r.hub.bind_groups),
                        "bind_group_layouts": reg!(r.hub.bind_group_layouts),
                        "pipeline_layouts": reg!(r.hub.pipeline_layouts),
                        "shader_modules": reg!(r.hub.shader_modules),
                        "render_pipelines": reg!(r.hub.render_pipelines),
                        "compute_pipelines": reg!(r.hub.compute_pipelines),
                        "command_buffers": reg!(r.hub.command_buffers),
                        "render_bundles": reg!(r.hub.render_bundles),
                        "query_sets": reg!(r.hub.query_sets),
                    },
                })
            });
        let response = host_ipc::protocol::JsonRpcResponse::success(
            response_id,
            serde_json::json!({
                "windows": windows,
                "wgpu": wgpu_report,
            }),
        );
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    /// ID로 지정한 MainView만 닫는다. 마지막 MainView는 종료 동작이라 거절한다.
    pub(super) fn ipc_handle_window_close(&mut self, cmd: &IpcCommand) -> IpcStep {
        let target_id = params::read_int::<u64>(&cmd.request.params, "id");
        let response_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let response = match target_id {
            Err(msg) => host_ipc::protocol::JsonRpcResponse::error(response_id, -32602, &msg),
            Ok(None) => host_ipc::protocol::JsonRpcResponse::error(
                response_id,
                -32602,
                "Missing 'id' parameter (u64); specify the target window.",
            ),
            Ok(Some(id_u64)) => {
                // 모달·preset은 window.list와 IPC 닫기 대상에 포함하지 않는다. 대상은 작업 공간 창 전부이고, 닫은 뒤
                // 남는 작업 공간 창이 없으면 거절한다.
                let target = self
                    .window_roles()
                    .into_iter()
                    .find(|(w, role)| u64::from(*w) == id_u64 && RoleScope::Workspace.admits(*role))
                    .map(|(w, _)| w);
                match target {
                    Some(tid) if !self.close_keeps_a_workspace_window(tid) => {
                        host_ipc::protocol::JsonRpcResponse::error(
                            response_id,
                            -32000,
                            "Cannot close the last main window via IPC — quitting the app is a user action",
                        )
                    }
                    Some(tid) => {
                        self.close_main_window(tid, tasty_plugin_protocol::LifecycleReason::Ipc);
                        host_ipc::protocol::JsonRpcResponse::success(
                            response_id,
                            serde_json::json!({"closed": true, "id": id_u64}),
                        )
                    }
                    None => host_ipc::protocol::JsonRpcResponse::error(
                        response_id,
                        -32602,
                        format!("Window id {id_u64} not found"),
                    ),
                }
            }
        };
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    /// 사용자 포커스 변경을 재현하는 debug 메서드다.
    #[cfg(debug_assertions)]
    fn ipc_handle_window_focus(&mut self, cmd: &IpcCommand) -> IpcStep {
        let target_id = params::read_int::<u64>(&cmd.request.params, "id");
        let response_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let response = match target_id {
            Err(msg) => host_ipc::protocol::JsonRpcResponse::error(response_id, -32602, &msg),
            Ok(None) => host_ipc::protocol::JsonRpcResponse::error(
                response_id,
                -32602,
                "Missing 'id' parameter (u64)",
            ),
            Ok(Some(id_u64)) => {
                let mut found = false;
                for (id, w) in &self.view.views {
                    if w.as_main().is_none() {
                        continue;
                    }
                    if u64::from(*id) == id_u64 {
                        w.base().winit.focus_window();
                        self.view.focused_view_id = Some(*id);
                        let wid = *id;
                        self.mark_program_focus(wid, crate::app::display::relay::Origin::Script);
                        found = true;
                        break;
                    }
                }
                host_ipc::protocol::JsonRpcResponse::success(
                    response_id,
                    serde_json::json!({"focused": found, "id": id_u64}),
                )
            }
        };
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    /// MainView만 열거한다. parked engine은 슬롯을 점유해도 창 ID가 없어 이 목록에 넣지 않는다.
    fn ipc_handle_window_list(&self, cmd: &IpcCommand) -> IpcStep {
        let list: Vec<_> = self
            .engines()
            .window_pairs()
            .map(|(id, main, engine)| {
                self.window_links(id)
                    .fields(host_ipc::handler::window_info_fields(
                        id,
                        self.view.reports_focus(id),
                        &engine.read(),
                        main.state.active_workspace_index(engine.core),
                        engine.persistence.display,
                    ))
            })
            .collect();
        let response = host_ipc::protocol::JsonRpcResponse::success(
            cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            serde_json::json!(list),
        );
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    /// 터미널 surface는 별도 렌더로, 창은 프레임으로 캡처한다.
    /// 포커스를 바꾸지 않으며 창 ID가 없으면 MainView가 정확히 하나일 때만 선택한다.
    fn ipc_handle_ui_screenshot(&mut self, cmd: &IpcCommand) -> IpcStep {
        let response_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let path = match cmd.request.params.get("path").and_then(|v| v.as_str()) {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::error(
                        response_id,
                        -32602,
                        "Missing 'path' parameter (string)",
                    ),
                );
                return IpcStep::Handled;
            }
        };
        let surface_id = match crate::adapters::ipc::handler::pipeline::params::read_u32(
            &cmd.request.params,
            "surface_id",
        ) {
            Ok(v) => v,
            Err(msg) => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::invalid_params(response_id, msg),
                );
                return IpcStep::Handled;
            }
        };
        let window_id = match params::read_int::<u64>(&cmd.request.params, "window_id") {
            Ok(v) => v,
            Err(msg) => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::error(response_id, -32602, &msg),
                );
                return IpcStep::Handled;
            }
        };

        if let Some(sid) = surface_id {
            return self.ipc_screenshot_surface(cmd, response_id, &path, sid);
        }

        let ids: Vec<_> = self.view.views.keys().copied().collect();
        let kinds: Vec<(u64, Option<WindowRole>)> = ids
            .iter()
            .map(|id| {
                let role = self.view.views.get(id).and_then(|w| w.window_role());
                (u64::from(*id), role)
            })
            .collect();
        let response = match resolve_screenshot_window(&kinds, window_id) {
            Ok(pos) => {
                let tid = ids[pos];
                match self.view.views.get_mut(&tid) {
                    Some(w) => {
                        let base = w.base_mut();
                        base.gpu.pending_screenshot = Some(std::path::PathBuf::from(&path));
                        base.state.dirty = true;
                        base.winit.request_redraw();
                        host_ipc::protocol::JsonRpcResponse::success(
                            response_id,
                            serde_json::json!({
                                "path": path,
                                "window_id": u64::from(tid),
                                "scheduled": true,
                            }),
                        )
                    }
                    None => host_ipc::protocol::JsonRpcResponse::error(
                        response_id,
                        -32603,
                        "Target window disappeared while resolving",
                    ),
                }
            }
            Err((code, msg)) => host_ipc::protocol::JsonRpcResponse::error(response_id, code, msg),
        };
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }
    fn ipc_handle_clipboard_set_text(&mut self, cmd: &IpcCommand) -> IpcStep {
        let response_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let resp = crate::app::services::clipboard_set_text(
            &self.services,
            response_id,
            &cmd.request.params,
        );
        send_response(&cmd.response_tx, resp);
        IpcStep::Handled
    }

    /// surface ID의 소유 창을 찾아 터미널 캡처를 예약한다. 비터미널 surface는 거절한다.
    fn ipc_screenshot_surface(
        &mut self,
        cmd: &IpcCommand,
        response_id: serde_json::Value,
        path: &str,
        sid: u32,
    ) -> IpcStep {
        let owner = self
            .engines_mut()
            .window_pairs()
            .find(|(_, _, engine)| engine.has_surface(sid))
            .map(|(_, m, engine)| (m, engine));
        let response = match owner {
            None => host_ipc::protocol::JsonRpcResponse::error(
                response_id,
                -32602,
                format!("Surface {sid} not found"),
            ),
            Some((m, engine)) => {
                let kind = engine.find_surface_by_id(sid).map(|s| s.kind());
                if kind == Some("terminal") {
                    m.base.gpu.pending_surface_screenshot =
                        Some((sid, std::path::PathBuf::from(path)));
                    m.base.state.dirty = true;
                    m.base.winit.request_redraw();
                    host_ipc::protocol::JsonRpcResponse::success(
                        response_id,
                        serde_json::json!({
                            "path": path,
                            "surface_id": sid,
                            "scheduled": true,
                        }),
                    )
                } else {
                    host_ipc::protocol::JsonRpcResponse::error(
                        response_id,
                        -32000,
                        format!(
                            "Surface {sid} is kind '{}' — only terminal surfaces can be captured (egui panels / plugin / webview are out of scope)",
                            kind.unwrap_or("unknown")
                        ),
                    )
                }
            }
        };
        send_response(&cmd.response_tx, response);
        IpcStep::Handled
    }

    fn ipc_dispatch_plugin_method(
        &mut self,
        cmd: &IpcCommand,
        caller: &host_ipc::caller::CallerContext,
    ) -> IpcStep {
        let id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        // 읽기 전용 메서드 표는 헤드리스와 공유한다.
        let surface_registry = self.services.registries.surface_registry.clone();
        if let Some(response) = host_ipc::handler::extensions::plugin::dispatch_readonly(
            &self.services,
            self.plugin_manager.as_ref(),
            &surface_registry,
            cmd.request.method.as_str(),
            id.clone(),
            &cmd.request.params,
        ) {
            // 조회 핸들러는 writer 결과를 기다릴 수 있다.
            self.services.send_handled(&cmd.response_tx, response);
            return IpcStep::Handled;
        }
        let response = match cmd.request.method.as_str() {
            "plugin.install" => {
                let path = match cmd.request.params.get("path").and_then(|v| v.as_str()) {
                    Some(p) => std::path::PathBuf::from(p),
                    None => {
                        send_response(
                            &cmd.response_tx,
                            host_ipc::protocol::JsonRpcResponse::invalid_params(
                                id,
                                "Missing 'path' parameter",
                            ),
                        );
                        return IpcStep::Handled;
                    }
                };
                // 미인증 플러그인은 호출자가 allow_unverified 로 명시적으로 고른 경우에만 설치한다.
                let choice = if cmd
                    .request
                    .params
                    .get("allow_unverified")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    crate::app::plugins::plugin_glue::install_trust::InstallChoice::AllowUnverified
                } else {
                    crate::app::plugins::plugin_glue::install_trust::InstallChoice::VerifiedOnly
                };
                let reply = crate::app::plugins::plugin_file_lifecycle::Reply::default();
                let done = reply.clone();
                if let Err(error) =
                    self.enqueue_plugin_install(path, choice, None, true, move |_, result| {
                        done.finish(result)
                    })
                {
                    reply.finish(Err(error));
                }
                self.plugin_file_reply(id, reply)
            }
            "plugin.remove" => {
                let plugin_id = match cmd.request.params.get("id").and_then(|v| v.as_str()) {
                    Some(s) => s.to_string(),
                    None => {
                        send_response(
                            &cmd.response_tx,
                            host_ipc::protocol::JsonRpcResponse::invalid_params(
                                id,
                                "Missing 'id' parameter",
                            ),
                        );
                        return IpcStep::Handled;
                    }
                };
                let reply = crate::app::plugins::plugin_file_lifecycle::Reply::default();
                let done = reply.clone();
                if let Err(error) =
                    self.enqueue_plugin_remove(plugin_id, move |_, result| done.finish(result))
                {
                    reply.finish(Err(error));
                }
                self.plugin_file_reply(id, reply)
            }
            // 상태 변경은 헤드리스와 공유하고 결과 이벤트의 전달만 빌드별로 처리한다.
            "plugin.enable" | "plugin.disable" => {
                host_ipc::handler::extensions::plugin::dispatch_lifecycle_toggle(
                    self,
                    cmd.request.method.as_str(),
                    id,
                    &cmd.request.params,
                )
                .expect("plugin toggle method")
            }
            "plugin.grant_agent_permission" => {
                host_ipc::handler::terminals::session::handle_grant_agent_permission(
                    &self.services,
                    id,
                    &cmd.request.params,
                )
            }
            "plugin.revoke_agent_permission" => {
                host_ipc::handler::terminals::session::handle_revoke_agent_permission(
                    &self.services,
                    id,
                    &cmd.request.params,
                )
            }
            "plugin.upgrade_builtins" => {
                let force = cmd
                    .request
                    .params
                    .get("force")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let restore_removed: Vec<String> = cmd
                    .request
                    .params
                    .get("restore_removed")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let restore_all = cmd
                    .request
                    .params
                    .get("restore_all")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let restart_running = cmd
                    .request
                    .params
                    .get("restart_running")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let reply = crate::app::plugins::plugin_file_lifecycle::Reply::default();
                let done = reply.clone();
                if let Err(error) = self.enqueue_builtin_upgrade(
                    force,
                    restore_removed,
                    restore_all,
                    restart_running,
                    move |_, result| {
                        done.finish(result.and_then(|report| {
                            serde_json::to_value(report).map_err(
                                crate::app::plugins::plugin_file_lifecycle::Failure::before,
                            )
                        }))
                    },
                ) {
                    reply.finish(Err(error));
                }
                self.plugin_file_reply(id, reply)
            }
            "plugin.audit_follow" => host_ipc::handler::observe::audit::handle_follow(
                &self.services,
                id,
                &cmd.request.params,
            ),
            "plugin.audit_clear" => host_ipc::handler::observe::audit::handle_clear(
                &self.services,
                id,
                &cmd.request.params,
            ),
            "plugin.request_permission" => {
                // 창 생성 경로가 approval_store Arc를 공유하므로 첫 MainView를 사용한다.
                // 창이 없으면 승인 popup을 표시할 수 없어 거절한다.
                let core = &mut self.services;
                let main = engines_mut!(self).window_pairs().next();
                match main {
                    Some((_, m, mut engine)) => {
                        let mut scope = crate::ipc::request_scope::RequestScope::capture(
                            &m.state,
                            engine.core,
                            None,
                        );
                        let response =
                            host_ipc::handler::terminals::session::handle_request_permission(
                                core,
                                &mut scope,
                                &mut engine,
                                caller,
                                id,
                                &cmd.request.params,
                            );
                        scope.finish().apply(&mut m.state, engine.core);
                        response
                    }
                    None => host_ipc::protocol::JsonRpcResponse::error(
                        id,
                        -32603,
                        "no main window available for elevation popup",
                    ),
                }
            }
            other => host_ipc::protocol::JsonRpcResponse::method_not_found(id, other),
        };
        let dirty = matches!(
            cmd.request.method.as_str(),
            "plugin.install"
                | "plugin.remove"
                | "plugin.enable"
                | "plugin.disable"
                | "plugin.upgrade_builtins"
        );
        // 감사 화면·agent 권한 핸들러는 writer 결과를 기다릴 수 있다.
        self.services.send_handled(&cmd.response_tx, response);
        if dirty {
            IpcStep::HandledDirty
        } else {
            IpcStep::Handled
        }
    }
    /// wait_ms가 있으면 워커에서 기다려 이벤트 루프를 막지 않는다. 버스 사본은 같은 링을 공유한다.
    fn ipc_dispatch_events_fetch(&mut self, cmd: &IpcCommand) {
        let id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let Some(mgr) = self.plugin_manager.as_ref() else {
            send_response(
                &cmd.response_tx,
                crate::ipc::handler::observe::events::no_bus(id),
            );
            return;
        };
        let bus = mgr.event_bus.clone();
        let args = match crate::ipc::handler::observe::events::FetchParams::parse(
            &cmd.request.params,
            &id,
        ) {
            Ok(a) => a,
            Err(resp) => {
                send_response(&cmd.response_tx, resp);
                return;
            }
        };
        if args.wait.is_zero() {
            send_response(
                &cmd.response_tx,
                crate::ipc::handler::observe::events::fetch(&bus, &args, id),
            );
            return;
        }
        let response_tx = cmd.response_tx.clone();
        std::thread::spawn(move || {
            let resp = crate::ipc::handler::observe::events::fetch(&bus, &args, id);
            send_response(&response_tx, resp);
        });
    }

    /// Approval await has process ownership and remains available without a MainView.
    fn ipc_dispatch_approval_await(&mut self, cmd: &IpcCommand) {
        crate::ipc::handler::approval::spawn_approval_await(
            self.services.approval_store.clone(),
            self.services.memory_access().clone(),
            cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            cmd.request.params.clone(),
            &cmd.response_tx,
        );
    }
}

/// 명시한 창 ID는 디스플레이 윈도우·모달·preset도 허용한다. ID가 없으면 메인 창 하나만 자동 선택한다.
/// 포커스나 열린 모달을 대체 대상으로 쓰지 않는다. 반환값은 입력 목록의 인덱스다.
/// 캡처 허용 범위가 window.list·window.close의 범위를 넓히는 것은 아니다.
/// docs/ai-verification/screenshot-methods.md 참조.
fn resolve_screenshot_window(
    windows: &[(u64, Option<WindowRole>)],
    requested: Option<u64>,
) -> Result<usize, (i32, String)> {
    match requested {
        Some(wid) => windows
            .iter()
            .position(|(id, _)| *id == wid)
            .ok_or_else(|| (-32602, format!("Window id {wid} not found"))),
        None => {
            let mains: Vec<usize> = windows
                .iter()
                .enumerate()
                .filter(|(_, (_, role))| RoleScope::MainOnly.admits(*role))
                .map(|(i, _)| i)
                .collect();
            match mains.len() {
                1 => Ok(mains[0]),
                0 => Err((-32000, "No main window open; specify 'window_id'".to_string())),
                _ => Err((
                    -32000,
                    "Multiple windows open; specify 'window_id' (focus-independent). Use 'window.list' to enumerate.".to_string(),
                )),
            }
        }
    }
}

#[cfg(test)]
mod screenshot_target_tests {
    use super::resolve_screenshot_window;
    use crate::view::main::role::WindowRole;

    const MAIN: Option<WindowRole> = Some(WindowRole::Main);

    /// MainView 두 개와 모달 두 개.
    const MIXED: &[(u64, Option<WindowRole>)] = &[(10, MAIN), (20, None), (11, MAIN), (21, None)];
    /// MainView 한 개와 모달 한 개.
    const ONE_MAIN: &[(u64, Option<WindowRole>)] = &[(10, MAIN), (20, None)];

    #[test]
    fn an_explicit_id_can_name_a_modal_window() {
        assert_eq!(resolve_screenshot_window(MIXED, Some(20)), Ok(1));
        assert_eq!(resolve_screenshot_window(MIXED, Some(21)), Ok(3));
        assert_eq!(resolve_screenshot_window(ONE_MAIN, Some(20)), Ok(1));
    }

    #[test]
    fn an_explicit_id_still_names_a_main_window() {
        assert_eq!(resolve_screenshot_window(MIXED, Some(10)), Ok(0));
        assert_eq!(resolve_screenshot_window(MIXED, Some(11)), Ok(2));
    }

    #[test]
    fn an_unknown_id_is_a_parameter_error_naming_the_id() {
        let (code, msg) = resolve_screenshot_window(MIXED, Some(999)).unwrap_err();
        assert_eq!(code, -32602);
        assert!(
            msg.contains("999"),
            "메시지가 문제의 id 를 담아야 한다: {msg}"
        );
    }

    #[test]
    fn without_an_id_a_lone_main_window_is_picked_and_the_modal_is_not() {
        assert_eq!(resolve_screenshot_window(ONE_MAIN, None), Ok(0));
    }

    #[test]
    fn without_an_id_a_modal_is_never_the_automatic_target() {
        let only_modals: &[(u64, Option<WindowRole>)] = &[(20, None), (21, None)];
        let (code, _) = resolve_screenshot_window(only_modals, None).unwrap_err();
        assert_eq!(code, -32000);
    }

    #[test]
    fn without_an_id_multiple_mains_is_an_error_not_a_focus_fallback() {
        let (code, msg) = resolve_screenshot_window(MIXED, None).unwrap_err();
        assert_eq!(code, -32000);
        assert!(
            msg.contains("window_id"),
            "무엇을 하라는 것인지 메시지가 말해야 한다: {msg}"
        );
    }

    #[test]
    fn screenshot_default_is_main_window() {
        let display = Some(WindowRole::Display);
        // ID가 없으면 디스플레이 윈도우는 자동 대상이 아니다.
        assert_eq!(
            resolve_screenshot_window(&[(30, display), (10, MAIN)], None),
            Ok(1)
        );
        let (code, _) = resolve_screenshot_window(&[(30, display)], None).unwrap_err();
        assert_eq!(code, -32000);
        // ID를 주면 디스플레이 윈도우도 고른다.
        assert_eq!(
            resolve_screenshot_window(&[(30, display), (10, MAIN)], Some(30)),
            Ok(0)
        );
    }

    #[test]
    fn no_window_at_all_is_an_error() {
        let (code, _) = resolve_screenshot_window(&[], None).unwrap_err();
        assert_eq!(code, -32000);
        let (code, _) = resolve_screenshot_window(&[], Some(10)).unwrap_err();
        assert_eq!(code, -32602);
    }
}

#[cfg(test)]
mod plugin_reply_tests {
    /// plugin 메서드의 조회·감사 화면·agent 권한 핸들러는 writer 결과를 기다릴 수 있다. 이 경로는
    /// `handle_checked_request` 밖이라 응답을 [`AppServices::send_handled`]로 보내야 원 호출자가
    /// 자리표시 대신 결과를 받는다. GUI App을 시험에서 만들 수 없어 송신 호출을 소스에서 확인한다.
    ///
    /// [`AppServices::send_handled`]: crate::app::services::AppServices::send_handled
    #[test]
    fn plugin_method_replies_go_through_send_handled() {
        let src = include_str!("app_methods.rs");
        let body = src
            .split_once("fn ipc_dispatch_plugin_method(")
            .and_then(|(_, rest)| rest.split_once("fn ipc_dispatch_events_fetch("))
            .map(|(body, _)| body)
            .expect("ipc_dispatch_plugin_method body");
        let (_, after_readonly) = body
            .split_once("dispatch_readonly(")
            .expect("read only dispatch");
        let readonly_send = after_readonly
            .split_once("return IpcStep::Handled;")
            .map(|(send, _)| send)
            .expect("read only return");
        assert!(readonly_send.contains("self.services.send_handled(&cmd.response_tx, response)"));
        assert!(!readonly_send.contains("send_response("));
        let (_, tail) = body
            .rsplit_once("\"plugin.upgrade_builtins\"\n")
            .expect("dirty methods");
        assert!(tail.contains("self.services.send_handled(&cmd.response_tx, response)"));
        assert!(!tail.contains("send_response("));
        for method in [
            "\"plugin.audit_follow\"",
            "\"plugin.audit_clear\"",
            "\"plugin.grant_agent_permission\"",
            "\"plugin.revoke_agent_permission\"",
        ] {
            let arm = body
                .split_once(method)
                .map(|(_, arm)| {
                    arm.split_once("\n            \"")
                        .map_or(arm, |(arm, _)| arm)
                })
                .expect("arm");
            assert!(
                !arm.contains("send_response("),
                "{method} must answer through the final send"
            );
        }
    }
}
