//! 원격 workspace 조회·attach의 블로킹 연결 준비를 워커에서 수행한다.

use crate::AppEvent;
use crate::adapters::ipc::handler::params;
use crate::app::App;
use crate::ipc as host_ipc;
use crate::ipc::server::{IpcCommand, send_response};
use tasty_remote::self_instance::{TunnelVerdict, refuse_this_instance_over};

impl App {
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
        use crate::app::attach_client::workspace_close::MirrorDisconnect;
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
    /// 자기 자신이 대상이면 loopback 표기는 여기서 동기 오류로 끝난다. SSH 경로의 새 workspace는
    /// 생성 전에 터널 너머 `system.info`로 판정해 같은 오류로 응답한다. 기존 workspace는 즉시
    /// 응답한 뒤 attach 끝점을 열어 handshake가 판정하고, 자기 자신이면 비동기로 거절해
    /// `remote.refusals`에 남긴다.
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

        // loopback 대상은 포트가 인자(또는 프로필)로 정해지므로 원격에 workspace를 만들거나
        // 연결 시도를 시작하기 전에 자기 포트인지 판정한다.
        if let Some(port) = conn.loopback_port()
            && let Some(refused) = crate::ipc::handler::attach::refuse_own_port(
                self.services.own_ipc_port(),
                port,
                rpc_id.clone(),
            )
        {
            send_response(&cmd.response_tx, refused);
            return;
        }
        // 같은 연결 대상의 저장된 원격 행이 있으면 새 mirror를 만들지 않고 그 행을 연결한다.
        if let RemoteAttachTarget::Existing(remote_ws) = &target
            && let Some(profile) = conn.profile.as_deref()
            && let Some(row) = self.saved_row_for_binding(&crate::model::RemoteBinding {
                profile: profile.to_owned(),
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
            RemoteAttachTarget::Existing(remote_ws) => Some(format!(
                "profile {:?} ssh {:?} workspace {remote_ws}",
                conn.profile, conn.ssh
            )),
            RemoteAttachTarget::Create { .. } => None,
        };
        let target_binding = match self.mirror_install_target(None, None, None, false) {
            Ok(target) => crate::app::attach_client::pending::PendingMirrorInstall {
                manual,
                profile: conn.profile.clone(),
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
    /// 대상이 loopback 직결이면 그 포트. 프로필은 파일에서 읽어 해석하며, 해석에 실패하면
    /// 판정하지 않고 워커의 해석 오류에 맡긴다.
    fn loopback_port(&self) -> Option<u16> {
        let (target, ..) = tasty_remote::browse::resolve_connection_spec(
            self.profile.as_deref(),
            self.ssh.as_deref(),
            &self.remote_tasty,
            &self.remote_port_mode,
        )
        .ok()?;
        tasty_remote::browse::parse_loopback_port(&target.destination)
    }
    /// SSH 접속 준비는 블로킹하므로 워커에서 호출한다.
    /// attach 경로: loopback 직결이면 그 포트, 아니면 SSH 경로.
    fn attach_way(&self) -> anyhow::Result<tasty_remote::transport::AttachWay> {
        let (target, rt, pm, pf) = tasty_remote::browse::resolve_connection_spec(
            self.profile.as_deref(),
            self.ssh.as_deref(),
            &self.remote_tasty,
            &self.remote_port_mode,
        )?;
        tasty_remote::transport::AttachWay::resolve(target, &rt, &pm, pf)
    }

    /// 새 workspace 생성(JSON-RPC)에 쓰는 터널 또는 loopback 포트.
    fn resolve_endpoint(&self) -> anyhow::Result<(Option<tasty_ssh::SshTunnel>, u16)> {
        let (target, rt, pm, pf) = tasty_remote::browse::resolve_connection_spec(
            self.profile.as_deref(),
            self.ssh.as_deref(),
            &self.remote_tasty,
            &self.remote_port_mode,
        )?;
        tasty_remote::browse::resolve_endpoint(&target, &rt, &pm, pf.as_deref())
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

/// 새 workspace를 만들기 전에 엔드포인트를 준비한다. 실패하면 호출자에게 보낼 응답과
/// 시도 결과로 남길 오류를 함께 돌려준다. 해석은 시험에서 바꿔 끼울 수 있게 받는다. 성공하면 생성에
/// 쓸 상대의 인스턴스 ID도 준다(뒤에 따로 여는 attach 연결의 상대와 대조한다).
#[allow(clippy::type_complexity)] // reason: 터널·포트·인스턴스 ID와 실패 쌍(응답, 오류)을 그대로 돌려주는 워커 내부 함수다
fn prepare_create_endpoint<T: TunnelVerdict>(
    rpc_id: &serde_json::Value,
    attempt: &tasty_remote::outbound::AttemptToken,
    resolve: impl FnOnce() -> anyhow::Result<(Option<T>, u16)>,
) -> Result<(Option<T>, u16, Option<String>), (host_ipc::protocol::JsonRpcResponse, anyhow::Error)>
{
    let (tunnel, port) = resolve().map_err(|e| {
        (
            host_ipc::protocol::JsonRpcResponse::error(
                rpc_id.clone(),
                -32050,
                // 중첩 오류의 접속 실패 원인도 응답에 포함한다.
                format!("remote endpoint resolve failed: {e:#}"),
            ),
            anyhow::anyhow!("remote attach preparation failed: {e:#}"),
        )
    })?;
    if !attempt.is_active() {
        return Err((
            host_ipc::protocol::JsonRpcResponse::error(
                rpc_id.clone(),
                -32050,
                "remote connection attempt cancelled",
            ),
            anyhow::anyhow!("remote connection attempt cancelled"),
        ));
    }
    // 호스트명·LAN IP로 자기 머신을 가리킨 SSH 대상은 원격(=자기)에 workspace를 만들기 전에 거절한다.
    let instance = match refuse_this_instance_over(tunnel.as_ref(), port, Some(attempt)) {
        Ok(instance) => instance,
        Err(e) => {
            let response = if e
                .downcast_ref::<tasty_remote::self_instance::ThisInstance>()
                .is_some()
            {
                host_ipc::protocol::JsonRpcResponse::invalid_params(rpc_id.clone(), e.to_string())
            } else {
                host_ipc::protocol::JsonRpcResponse::error(
                    rpc_id.clone(),
                    -32050,
                    format!("remote system.info failed: {e:#}"),
                )
            };
            return Err((
                response,
                anyhow::anyhow!("remote attach preparation failed: {e:#}"),
            ));
        }
    };
    Ok((tunnel, port, instance))
}

/// 새 workspace의 생성 결과를 응답하고 attach를 요청한다. 실패하면 attach 요청은 보내지 않는다.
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
        || conn.resolve_endpoint(),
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
fn create_then_attach<T: TunnelVerdict>(
    request: CreateRequest,
    response_tx: &std::sync::mpsc::SyncSender<host_ipc::protocol::JsonRpcResponse>,
    attempt: tasty_remote::outbound::AttemptToken,
    resolve: impl FnOnce() -> anyhow::Result<(Option<T>, u16)>,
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
    let (tunnel, port, instance) = match prepare_create_endpoint(&rpc_id, &attempt, resolve) {
        Ok(v) => v,
        Err((response, error)) => {
            send_response(response_tx, response);
            deliver(attempt, 0, Err(error));
            return;
        }
    };
    let verdict = tunnel.as_ref().and_then(TunnelVerdict::listener_verdict);
    let created = match tasty_remote::create::create_via_port(port, name.as_deref(), cwd.as_deref())
    {
        Ok(c) => c,
        Err(e) => {
            let e = tasty_remote::browse::explain_channel_failure(verdict.as_ref(), e);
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
    drop(tunnel);
    let result = created_attach_endpoint(open(&attempt), instance);
    deliver(attempt, created.id, result);
}

/// 방금 만든 workspace에 붙을 끝점. 생성한 상대의 인스턴스 ID(`instance`)를 달아, 다시 연 연결의 상대가
/// 다르면 붙지 않게 한다.
fn created_attach_endpoint(
    opened: anyhow::Result<tasty_remote::transport::AttachEndpoint>,
    instance: Option<String>,
) -> anyhow::Result<tasty_remote::transport::AttachEndpoint> {
    opened.map(|endpoint| endpoint.expecting_instance(instance))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::auto_attach::fake_peer;

    fn attempt() -> (
        tasty_remote::outbound::Remote,
        tasty_remote::outbound::AttemptToken,
    ) {
        let mut remote = tasty_remote::outbound::Remote::new();
        let attempt = remote.begin_attempt(None, None).expect("attempt");
        (remote, attempt)
    }

    fn this_instance() -> serde_json::Value {
        serde_json::json!({ "instance_id": tasty_ipc::instance::instance_id() })
    }

    /// 생성 뒤 attach 끝점은 생성한 상대의 인스턴스 ID를 단다. 끝점을 열지 못했으면 그 오류 그대로다.
    #[test]
    fn the_attach_after_creation_expects_the_instance_that_created_it() {
        let endpoint = created_attach_endpoint(
            Ok(tasty_remote::transport::AttachEndpoint::profile(
                "rv".to_owned(),
            )),
            Some("created".to_owned()),
        )
        .expect("an endpoint");
        assert_eq!(endpoint.expected_instance(), Some("created"));
        let Err(error) =
            created_attach_endpoint(Err(anyhow::anyhow!("no route")), Some("created".to_owned()))
        else {
            panic!("an endpoint that could not open stays an error");
        };
        assert_eq!(error.to_string(), "no route");
    }

    /// Given SSH 대상의 상대가 생성 준비 때 인스턴스 ID를 알려 주고 workspace를 만들 때, When 생성 워커가
    /// attach 끝점을 열면, Then 넘기는 끝점은 그 상대의 ID를 기대한다. 받은 ID를 넘기지 않는 워커 변경을 잡는다.
    #[test]
    fn the_create_worker_attaches_expecting_the_instance_that_answered_it() {
        let (port, server) = fake_peer::serve_each(vec![
            serde_json::json!({ "instance_id": "created-peer" }),
            serde_json::json!({ "id": 9, "name": "made", "index": 1 }),
        ]);
        let (_remote, attempt) = attempt();
        let (response_tx, response_rx) = std::sync::mpsc::sync_channel(4);
        let delivered = std::cell::RefCell::new(None);
        create_then_attach(
            CreateRequest {
                rpc_id: serde_json::json!(5),
                name: Some("made".to_owned()),
                cwd: None,
            },
            &response_tx,
            attempt,
            || Ok((Some(()), port)),
            |_| {
                Ok(tasty_remote::transport::AttachEndpoint::profile(
                    "rv".to_owned(),
                ))
            },
            |_, remote_ws, result| *delivered.borrow_mut() = Some((remote_ws, result)),
        );
        let requests = server.join().expect("server");
        assert!(requests[0].contains("\"system.info\""), "{requests:?}");
        assert!(requests[1].contains("\"workspace.create\""), "{requests:?}");
        let response = response_rx.try_recv().expect("a creation response");
        assert!(response.error.is_none(), "{response:?}");
        let (remote_ws, result) = delivered.into_inner().expect("an attach outcome");
        assert_eq!(remote_ws, 9);
        let endpoint = result.expect("an endpoint");
        assert_eq!(endpoint.expected_instance(), Some("created-peer"));
    }

    #[test]
    fn a_new_workspace_is_refused_with_invalid_params_before_creation() {
        let (port, server) = fake_peer::serve_once(this_instance());
        let (_remote, attempt) = attempt();
        let rpc_id = serde_json::json!(7);
        let Err((response, _)) =
            prepare_create_endpoint(&rpc_id, &attempt, || Ok((Some(()), port)))
        else {
            panic!("this instance must be refused");
        };
        assert!(server.join().expect("server").contains("\"system.info\""));
        let error = response.error.expect("error response");
        assert_eq!(error.code, -32602);
        assert!(
            error.message.contains("attaching to itself is refused"),
            "{}",
            error.message
        );
        assert_eq!(response.id, rpc_id);
    }

    /// 새 workspace attach도 생성 전 자기 인스턴스 검사의 끊김을 리스너 없음으로 응답한다.
    #[test]
    fn a_new_workspace_attach_reports_a_missing_remote_listener() {
        tasty_i18n::init("en");
        let (port, server) = fake_peer::close_after_request();
        let (_remote, attempt) = attempt();
        let verdict = tasty_ssh::ListenerVerdict::with_observation(4321, true);
        let Err((response, error)) =
            prepare_create_endpoint(&serde_json::json!(3), &attempt, || {
                Ok((Some(verdict), port))
            })
        else {
            panic!("the dropped self check must fail");
        };
        server.join().expect("server");
        let expected = tasty_ssh::RemoteListenerAbsent { remote_port: 4321 }.to_string();
        let message = response.error.expect("error response").message;
        assert!(message.contains(&expected), "{message}");
        assert!(format!("{error:#}").contains(&expected), "{error:#}");
    }

    #[test]
    fn a_new_workspace_on_a_direct_endpoint_is_not_asked() {
        let (_remote, attempt) = attempt();
        let port = fake_peer::free_port();
        let prepared =
            prepare_create_endpoint(&serde_json::json!(1), &attempt, || Ok((None::<()>, port)));
        assert_eq!(prepared.map(|(_, p, _)| p).ok(), Some(port));
    }
}
