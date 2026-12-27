//! 원격 workspace 조회·attach의 블로킹 연결 준비를 워커에서 수행한다.

use crate::AppEvent;
use crate::adapters::ipc::handler::pipeline::params;
use crate::app::App;
use crate::ipc as host_ipc;
use crate::ipc::server::{IpcCommand, send_response};
use tasty_ipc::remote_link::AttachTarget;

impl App {
    pub(super) fn ipc_dispatch_offer_workspace(
        &mut self,
        cmd: &IpcCommand,
        caller: &host_ipc::caller::CallerContext,
        single: bool,
    ) {
        use host_ipc::protocol::JsonRpcResponse;
        let id = cmd.request.id.clone().unwrap_or_default();
        let response = match self.offer_workspace(&cmd.request.params, caller, single) {
            Ok(run) => JsonRpcResponse::success(id, serde_json::json!({"offering":true,"run":run})),
            Err(reason) => JsonRpcResponse::invalid_params(id, reason),
        };
        send_response(&cmd.response_tx, response);
    }

    fn offer_workspace(
        &self,
        args: &serde_json::Value,
        caller: &host_ipc::caller::CallerContext,
        single: bool,
    ) -> Result<u64, String> {
        if !matches!(caller, host_ipc::caller::CallerContext::Local { .. }) {
            return Err("local caller required".into());
        }
        let conn = RemoteConnParams::parse(args)?;
        let target = if single {
            AttachTarget::Surface(
                params::read_int::<u32>(args, "surface_id")?.ok_or("surface_id is required")?,
            )
        } else {
            AttachTarget::Workspace(
                params::read_int::<u32>(args, "workspace_id")?.ok_or("workspace_id is required")?,
            )
        };
        let route = tasty_remote::transport::AttachEndpoint::profile(conn.profile.clone());
        self.start_workspace_offer(
            target,
            route,
            Some(conn),
            crate::request_runs::reader_of(caller),
            match args.get("no_reconnect") {
                None | Some(serde_json::Value::Bool(false)) => self.reconnect_window(),
                Some(serde_json::Value::Bool(true)) => std::time::Duration::ZERO,
                _ => return Err("no_reconnect must be boolean".into()),
            },
        )
    }

    pub(crate) fn start_workspace_offer(
        &self,
        target: AttachTarget,
        mut route: tasty_remote::transport::AttachEndpoint,
        not_this_instance: Option<RemoteConnParams>,
        owner: Option<String>,
        reconnect_window: std::time::Duration,
    ) -> Result<u64, String> {
        use crate::adapters::production::tcp_ipc_server::TcpIpcServer;
        use crate::request_runs::{self, RunState};
        let eligible = self.engines.all_sessions().any(|session| {
            let core = &session.core_state;
            match target {
                AttachTarget::Workspace(workspace) => core.find_workspace_index_for_id(workspace),
                AttachTarget::Surface(surface) if session.runtime.terminals.contains(surface) => {
                    core.find_workspace_index_for_surface(surface)
                        .map(|(idx, _)| idx)
                }
                _ => None,
            }
            .and_then(|i| core.workspace_at(i))
            .is_some_and(|row| !row.mirror && row.remote_row.is_none())
        });
        if !eligible {
            return Err("local workspace required".into());
        }
        let ctx = tasty_ipc::stream_hub::StreamContext {
            hub: self.stream_hub.clone(),
            inbound_tx: self.stream_inbound_tx.clone(),
            waker: self.stream_wake.waker(),
            heartbeat_timeout: self.services.attach_heartbeat.clone(),
        };
        let (method, details) = match target {
            AttachTarget::Workspace(id) => (
                "remote.offer_workspace",
                serde_json::json!({"workspace_id":id}),
            ),
            AttachTarget::Surface(id) => {
                ("remote.offer_surface", serde_json::json!({"surface_id":id}))
            }
            AttachTarget::None => return Err("a local target is required".into()),
        };
        let run = request_runs::begin(method, owner, details);
        let own_port = self.services.own_ipc_port();
        let task = std::thread::Builder::new()
            .name("offer-workspace".into())
            .spawn(move || {
                // 프로필 파일을 읽고 접속 대상을 찾으므로 요청을 받은 스레드에서 확인하지 않는다.
                if let Some(conn) = not_this_instance
                    && let Ok(tasty_remote::transport::AttachWay::Loopback(port)) =
                        conn.attach_way()
                    && Some(port) == own_port
                {
                    request_runs::finish(
                        run,
                        RunState::Failed,
                        "cannot offer to this instance",
                        serde_json::Value::Null,
                    );
                    return;
                }
                let timeout = ctx.heartbeat_timeout.get();
                let offered = route.offer_target(target, &ctx.hub, timeout);
                match offered {
                    Ok(provider) => {
                        request_runs::finish(
                            run,
                            RunState::Succeeded,
                            "peer approved the offer",
                            serde_json::json!({"approved":true}),
                        );
                        let device = provider.peer_device_id();
                        let mut current = provider;
                        while TcpIpcServer::run_stream_link(current, &ctx, timeout, None) {
                            let Some(next) =
                                retry_offer(&mut route, target, &ctx, &device, reconnect_window)
                            else {
                                break;
                            };
                            current = next;
                        }
                    }
                    Err(error) => {
                        request_runs::finish(
                            run,
                            RunState::Failed,
                            error.to_string(),
                            serde_json::Value::Null,
                        );
                    }
                }
            });
        if let Err(error) = task {
            request_runs::forget(run);
            return Err(error.to_string());
        }
        Ok(run)
    }

    pub(super) fn ipc_dispatch_remote_workspaces(&mut self, cmd: &IpcCommand) {
        crate::app::services::spawn_remote_workspaces(
            cmd.request.id.clone().unwrap_or(serde_json::Value::Null),
            &cmd.request.params,
            &cmd.response_tx,
        );
    }

    /// 자기 포트라서 연결하지 않은 최근 attach 시도(오래된 것부터)와, 연결하지 못한 저장된
    /// 원격 행의 안내(워크스페이스 ID 순)를 돌려준다.
    pub(super) fn ipc_dispatch_remote_refusals(&mut self, cmd: &IpcCommand) {
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let refusals: Vec<_> = self.remote.refusals.recent().collect();
        let notices: Vec<_> = self
            .remote
            .refusals
            .notices()
            .into_iter()
            .map(|(workspace_id, notice)| {
                serde_json::json!({
                    "workspace_id": workspace_id,
                    "kind": notice.kind,
                    "target": notice.target,
                })
            })
            .collect();
        send_response(
            &cmd.response_tx,
            host_ipc::protocol::JsonRpcResponse::success(
                rpc_id,
                serde_json::json!({ "refusals": refusals, "notices": notices }),
            ),
        );
    }

    /// GUI의 "워크스페이스 연결 끊기"와 같다. 이쪽 mirror·세션·재연결 시도만 정리하고
    /// 원격 workspace와 그 프로세스는 남긴다. 같은 원격 workspace에 다시 attach할 수 있다.
    /// 이미 끊긴 저장된 원격 행은 성공으로 답하되 `disconnected: false`,
    /// `already_disconnected: true`로 이번 호출이 끊은 것이 없음을 알린다.
    pub(crate) fn ipc_dispatch_remote_disconnect(&mut self, cmd: &IpcCommand) {
        use crate::app::attach::attach_client::workspace_close::MirrorDisconnect;
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let workspace_id = match params::require_u32(&cmd.request.params, "workspace_id", &rpc_id) {
            Ok(id) => id,
            Err(response) => {
                send_response(&cmd.response_tx, response);
                return;
            }
        };
        let remote_workspace = self
            .remote
            .sessions
            .iter()
            .find(|session| session.state.local_workspace == workspace_id)
            .map(|session| session.state.remote_workspace)
            // 아직 붙지 않은 저장된 원격 행도 끊을 수 있다. 바뀌는 것은 진행 중인 시도뿐이다.
            .or_else(|| {
                self.saved_row_binding(workspace_id)
                    .map(|binding| binding.remote_workspace)
            });
        let outcome = match remote_workspace {
            Some(_) => self.disconnect_mirror_workspace(workspace_id),
            None => MirrorDisconnect::NotMirror,
        };
        let (disconnected, previous_state) = match outcome {
            MirrorDisconnect::Disconnected { previous_state } => (true, previous_state),
            MirrorDisconnect::AlreadyDisconnected { previous_state } => {
                (false, Some(previous_state))
            }
            MirrorDisconnect::NotMirror => {
                let reason = if self.workspace_exists(workspace_id) {
                    "not_a_mirror"
                } else {
                    "workspace_not_found"
                };
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::error_with_data(
                        rpc_id,
                        -32602,
                        format!("workspace {workspace_id} is not a mirror with an attach session"),
                        serde_json::json!({ "reason": reason, "workspace_id": workspace_id }),
                    ),
                );
                return;
            }
        };
        let mut reply = serde_json::json!({
            "disconnected": disconnected,
            "already_disconnected": !disconnected,
            "workspace_id": workspace_id,
            "remote_workspace": remote_workspace,
        });
        if let Some(previous_state) = previous_state {
            reply["previous_state"] = previous_state.into();
        }
        send_response(
            &cmd.response_tx,
            host_ipc::protocol::JsonRpcResponse::success(rpc_id, reply),
        );
    }

    fn workspace_exists(&self, workspace_id: u32) -> bool {
        self.engines
            .all_sessions()
            .any(|session| session.core_state.has_workspace(workspace_id))
    }

    /// 저장된 원격 행을 명시적으로 연결한다. 사용자가 끊은 행도 붙인다. 포커스는 옮기지 않는다.
    pub(super) fn ipc_dispatch_remote_connect(
        &mut self,
        cmd: &IpcCommand,
        caller: &host_ipc::caller::CallerContext,
    ) {
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        match params::require_u32(&cmd.request.params, "workspace_id", &rpc_id) {
            Ok(row) => self.connect_saved_row_by_request(cmd, caller, row),
            Err(response) => send_response(&cmd.response_tx, response),
        }
    }

    /// mirror를 만들되 로컬·원격 포커스는 옮기지 않는다.
    /// 기존 workspace는 attaching으로 즉시 응답한다. 새 workspace는 생성 결과 ID를 응답한 뒤
    /// mirror 연결을 이어 가므로 두 경우 모두 응답이 mirror 연결 완료를 뜻하지 않는다.
    /// 대상 인스턴스 검사는 handshake에서 수행하며 거절 결과는 remote.refusals에 남긴다.
    pub(super) fn ipc_dispatch_remote_attach(
        &mut self,
        cmd: &IpcCommand,
        caller: &host_ipc::caller::CallerContext,
    ) {
        let rpc_id = cmd.request.id.clone().unwrap_or(serde_json::Value::Null);
        let conn = match RemoteConnParams::parse(&cmd.request.params) {
            Ok(c) => c,
            Err(msg) => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::invalid_params(rpc_id, msg),
                );
                return;
            }
        };
        let target = match RemoteAttachTarget::parse(&cmd.request.params) {
            Ok(t) => t,
            Err(msg) => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::invalid_params(rpc_id, msg),
                );
                return;
            }
        };

        // 같은 연결 대상의 저장된 원격 행이 있으면 새 mirror를 만들지 않고 그 행을 연결한다.
        if let RemoteAttachTarget::Existing(remote_ws) = &target
            && let Some(row) = self.saved_row_for_binding(&tasty_model::RemoteBinding {
                profile: conn.profile.clone(),
                remote_workspace: *remote_ws,
            })
        {
            self.attach_to_saved_row(cmd, caller, row, *remote_ws);
            return;
        }
        let attempt = match self.remote.begin_attempt(None, None) {
            Ok(attempt) => attempt,
            Err(error) => {
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::error(rpc_id, -32050, error),
                );
                return;
            }
        };
        // 기존 workspace 연결은 접수 응답 뒤에 끝나므로 결과를 run으로 남긴다. 새 workspace는
        // 생성 결과를 지연 회신하므로 run을 만들지 않는다.
        let run = match &target {
            RemoteAttachTarget::Existing(remote_ws) => Some(crate::request_runs::begin(
                "remote.attach",
                crate::request_runs::reader_of(caller),
                serde_json::json!({ "remote_workspace": remote_ws, "attempt": attempt.id() }),
            )),
            RemoteAttachTarget::Create { .. } => None,
        };
        let manual = match &target {
            RemoteAttachTarget::Existing(remote_ws) => {
                Some(format!("profile {:?} workspace {remote_ws}", conn.profile))
            }
            RemoteAttachTarget::Create { .. } => None,
        };
        let target_binding = match self.mirror_install_target(None, None, None, false) {
            Ok(target) => crate::app::attach::attach_client::pending::PendingMirrorInstall {
                manual,
                profile: Some(conn.profile.clone()),
                ..target.with_run(run)
            },
            Err(error) => {
                run.into_iter().for_each(crate::request_runs::forget);
                self.remote.finish_attempt(&attempt);
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::invalid_params(rpc_id, error.to_string()),
                );
                return;
            }
        };
        self.state
            .mirror_attempts
            .supersede_manual(&target_binding, &mut self.remote);
        self.state
            .mirror_attempts
            .register_endpoint(attempt.clone(), target_binding);
        let attempt_id = attempt.id();
        let tx = self.remote.tx.clone();
        let proxy = self.view.proxy.clone();
        match target {
            RemoteAttachTarget::Existing(remote_ws) => {
                if let Err(error) = self.remote.spawn_attempt(attempt.clone(), move || {
                    let result = open_attach_endpoint(&conn, &attempt);
                    send_attach_outcome(&tx, &proxy, attempt, remote_ws, result);
                }) {
                    run.into_iter().for_each(crate::request_runs::forget);
                    send_response(
                        &cmd.response_tx,
                        host_ipc::protocol::JsonRpcResponse::internal_error(rpc_id, error),
                    );
                    return;
                }
                send_response(
                    &cmd.response_tx,
                    host_ipc::protocol::JsonRpcResponse::success(
                        rpc_id,
                        serde_json::json!({
                            "attaching": true,
                            "remote_workspace": remote_ws,
                            "attempt": attempt_id,
                            "run": run,
                        }),
                    ),
                );
            }
            RemoteAttachTarget::Create { name, cwd } => {
                let response_tx = cmd.response_tx.clone();
                let failure_id = rpc_id.clone();
                if let Err(error) = self.remote.spawn_attempt(attempt.clone(), move || {
                    remote_attach_create_worker(
                        conn,
                        name,
                        cwd,
                        rpc_id,
                        &response_tx,
                        &tx,
                        &proxy,
                        attempt,
                    );
                }) {
                    send_response(
                        &cmd.response_tx,
                        host_ipc::protocol::JsonRpcResponse::internal_error(failure_id, error),
                    );
                }
            }
        }
    }
}

use crate::app::services::RemoteConnParams;

impl RemoteConnParams {
    /// SSH 접속 준비는 블로킹하므로 워커에서 호출한다.
    /// attach 경로: loopback 직결이면 그 포트, 아니면 SSH 경로.
    fn attach_way(&self) -> anyhow::Result<tasty_remote::transport::AttachWay> {
        let (target, rt, pm, pf) = tasty_remote::browse::resolve_connection_spec(&self.profile)?;
        tasty_remote::transport::AttachWay::resolve(target, &rt, &pm, pf)
    }
}

enum RemoteAttachTarget {
    Existing(u32),
    Create {
        name: Option<String>,
        cwd: Option<String>,
    },
}

impl RemoteAttachTarget {
    fn parse(params: &serde_json::Value) -> Result<Self, String> {
        // 범위 밖 숫자를 잘라 다른 workspace ID로 바꾸지 않는다.
        let remote_ws = params::read_int::<u32>(params, "remote_workspace")?;
        let new_workspace = params
            .get("new_workspace")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let name = params
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let cwd = params
            .get("cwd")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        match (remote_ws, new_workspace) {
            (Some(_), true) => {
                Err("'remote_workspace' and 'new_workspace' are mutually exclusive".to_string())
            }
            (None, false) => Err(
                "one of 'remote_workspace' (u32) or 'new_workspace' (bool) is required".to_string(),
            ),
            (Some(id), false) => {
                if name.is_some() || cwd.is_some() {
                    return Err(
                        "'name'/'cwd' require 'new_workspace': true (they describe the workspace to create)"
                            .to_string(),
                    );
                }
                Ok(Self::Existing(id))
            }
            (None, true) => Ok(Self::Create { name, cwd }),
        }
    }
}

/// 결과 채널에 attach 끝점을 넘기고 메인 루프를 깨운다. mirror 생성은 이후에 수행한다.
fn send_attach_outcome(
    tx: &std::sync::mpsc::Sender<tasty_remote::outbound::AutoAttachOutcome>,
    proxy: &winit::event_loop::EventLoopProxy<AppEvent>,
    attempt: tasty_remote::outbound::AttemptToken,
    remote_ws: u32,
    result: anyhow::Result<tasty_remote::transport::AttachEndpoint>,
) {
    let outcome = tasty_remote::outbound::AutoAttachOutcome {
        attempt,
        row: None,
        remote_ws,
        result,
        is_reconnect: false,
    };
    #[expect(
        clippy::let_underscore_must_use,
        reason = "The receiving session or event loop may have already ended."
    )]
    let _ = tx.send(outcome); // 수신자(메인 루프) drop 시에만 실패 — 무시.
    #[expect(
        clippy::let_underscore_must_use,
        reason = "The receiving session or event loop may have already ended."
    )]
    let _ = proxy.send_event(AppEvent::AutoAttachReady); // event loop 종료 시에만 실패 — 무시
}

/// attach 끝점을 워커에서 연다. loopback 직결이면 그 포트, 아니면 SSH 전송이 연 연결(레코드 발견·포트
/// 발견과 터널의 대상 일치 확인·터널·첫 채널)이다. 상대가 이 인스턴스 자신인지는 연결의 handshake가
/// 판정한다. 시도가 취소되면 SSH 작업이 멈추고, 연 끝점은 이 워커에서 놓는다.
fn open_attach_endpoint(
    conn: &RemoteConnParams,
    attempt: &tasty_remote::outbound::AttemptToken,
) -> anyhow::Result<tasty_remote::transport::AttachEndpoint> {
    let endpoint = conn.attach_way()?.open(attempt.link_cancel())?;
    if !attempt.is_active() {
        anyhow::bail!("remote connection attempt cancelled");
    }
    Ok(endpoint)
}

/// A lost offer can only return to the authenticated device. This comparison
/// never authorizes a proposal: the receiving user must still approve it.
fn retry_offer(
    route: &mut tasty_remote::transport::AttachEndpoint,
    target: AttachTarget,
    ctx: &tasty_ipc::stream_hub::StreamContext,
    device: &str,
    window: std::time::Duration,
) -> Option<tasty_ipc::remote_link::ProviderLink> {
    use tasty_ipc::remote_link::{FailureClass, HandshakeError, LinkError};
    let mut slot = tasty_remote::outbound::ReconnectSlot::new();
    loop {
        let delay = slot.backoff.current();
        if slot.started.elapsed().saturating_add(delay) >= window {
            return None;
        }
        tasty_utils::time::sleep(delay);
        slot.backoff.advance();
        let offered = route.offer_target(target, &ctx.hub, ctx.heartbeat_timeout.get());
        match offered {
            Ok(provider) if provider.peer_device_id() == device => return Some(provider),
            Ok(_) => return None,
            Err(error) => {
                let transient = error
                    .downcast_ref::<LinkError>()
                    .is_some_and(|e| e.class() == FailureClass::Retryable)
                    || error
                        .downcast_ref::<HandshakeError>()
                        .is_some_and(HandshakeError::is_retryable)
                    || error.downcast_ref::<std::io::Error>().is_some();
                if !transient {
                    return None;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)] // reason: spawn_attempt 클로저가 move 로 잡은 값을 그대로 펼친 워커 진입점이다 — 묶으면 캡처를 한 번 더 옮기는 구조체만 생긴다
fn remote_attach_create_worker(
    conn: RemoteConnParams,
    name: Option<String>,
    cwd: Option<String>,
    rpc_id: serde_json::Value,
    response_tx: &std::sync::mpsc::SyncSender<host_ipc::protocol::JsonRpcResponse>,
    tx: &std::sync::mpsc::Sender<tasty_remote::outbound::AutoAttachOutcome>,
    proxy: &winit::event_loop::EventLoopProxy<AppEvent>,
    attempt: tasty_remote::outbound::AttemptToken,
) {
    create_then_attach(
        CreateRequest { rpc_id, name, cwd },
        response_tx,
        attempt,
        |attempt| open_attach_endpoint(&conn, attempt),
        |attempt, remote_ws, result| send_attach_outcome(tx, proxy, attempt, remote_ws, result),
    );
}

/// IPC가 요청한 새 workspace의 요청 id와 이름·작업 폴더.
struct CreateRequest {
    rpc_id: serde_json::Value,
    name: Option<String>,
    cwd: Option<String>,
}

/// 생성 준비(`resolve`), 원격 생성, attach 끝점 열기(`open`)를 차례로 하고 attach 결과를 `deliver`에 넘긴다.
/// 끝점에는 준비 때 상대가 알려 준 인스턴스 ID를 단다. 터널·끝점·전달은 시험이 실제 SSH와 이벤트 루프 없이
/// 바꿔 끼울 수 있다.
fn create_then_attach(
    request: CreateRequest,
    response_tx: &std::sync::mpsc::SyncSender<host_ipc::protocol::JsonRpcResponse>,
    attempt: tasty_remote::outbound::AttemptToken,
    open: impl FnOnce(
        &tasty_remote::outbound::AttemptToken,
    ) -> anyhow::Result<tasty_remote::transport::AttachEndpoint>,
    deliver: impl FnOnce(
        tasty_remote::outbound::AttemptToken,
        u32,
        anyhow::Result<tasty_remote::transport::AttachEndpoint>,
    ),
) {
    let CreateRequest { rpc_id, name, cwd } = request;
    let prepare = || -> anyhow::Result<_> {
        let mut endpoint = open(&attempt)?;
        let client = endpoint.request_with_cancel(
            tasty_remote::create::CREATE_LINK_TIMEOUT,
            attempt.link_cancel(),
        )?;
        // 라이브러리는 handshake가 끝나면 취소 등록을 푼다. 답을 기다리는 동안에도 취소가 채널을 닫게 한다.
        // 이미 취소됐으면 만들기를 보내지 않고 여기서 끝난다.
        attempt.register_closer(client.closer())?;
        let instance = client.peer().instance_id().to_owned();
        let created = tasty_remote::create::create_on(&client, name.as_deref(), cwd.as_deref())?;
        Ok((created, endpoint.expecting_instance(Some(instance))))
    };
    let (created, endpoint) = match prepare() {
        Ok(pair) => pair,
        Err(e) => {
            send_response(
                response_tx,
                host_ipc::protocol::JsonRpcResponse::error(
                    rpc_id,
                    -32050,
                    format!("remote workspace.create failed: {e:#}"),
                ),
            );
            deliver(
                attempt,
                0,
                Err(anyhow::anyhow!("remote attach preparation failed: {e:#}")),
            );
            return;
        }
    };
    send_response(
        response_tx,
        host_ipc::protocol::JsonRpcResponse::success(
            rpc_id,
            serde_json::json!({
                "attaching": true,
                "created": true,
                "remote_workspace": created.id,
                "name": created.name,
                "index": created.index,
                "attempt": attempt.id(),
            }),
        ),
    );
    // 생성에 쓴 터널은 여기서 놓는다. attach는 attach 경로(SSH 전송)로 따로 연다. 프로필을 다시 읽는
    // 사이 대상이 바뀌면 방금 만든 번호가 다른 Tasty를 가리키므로, 생성한 상대의 인스턴스 ID와 대조한다.
    deliver(attempt, created.id, Ok(endpoint));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_request_route_never_queues_an_attach() {
        let mut remote = tasty_remote::outbound::Remote::new();
        let attempt = remote.begin_attempt(None, None).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        create_then_attach(
            CreateRequest {
                rpc_id: serde_json::json!(11),
                name: None,
                cwd: None,
            },
            &tx,
            attempt,
            |_| anyhow::bail!("unavailable route"),
            |_, workspace, result| {
                assert_eq!(workspace, 0);
                assert!(result.is_err());
            },
        );
        assert_eq!(rx.try_recv().unwrap().error.unwrap().code, -32050);
    }
}
