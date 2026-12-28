//! remote/debug attach의 공용 세션 처리. mirror-dump는 화면을 재구성해 출력하고,
//! raw bridge는 stdin과 stdout을 연결한다. Ctrl+\로 detach하며 완전한 raw TTY 설정은 하지 않는다.
//! --send 입력은 attached를 받은 첫 연결에만 보내고, Loss 복구 재attach와 SSH 재연결에서 반복하지 않는다.
//! 핸드셰이크 뒤 attached/attached_workspace 또는 attach_error를 받고, Data로 snapshot과 delta를 받는다.
//! force-detach는 force_detached Control과 Detach로 전달된다.
//! ClientLossNotify를 선언하고 Loss를 받으면 다시 attach해 snapshot을 받는다.
//! 구 서버는 이 선언을 무시하므로 손실 통지 없이 기존 방식으로 동작한다.

mod stdin;
#[cfg(test)]
use stdin::{StdinEofLatch, StdinSlot, route_stdin_chunk, route_stdin_eof};
use stdin::{install_sender, stdin_router};

use std::cell::Cell;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use tasty_ipc::client::{StreamConnection, StreamWriter};
use tasty_ipc::remote_link::{
    self, AttachTarget, AttemptCancel, ConnectError, Connection, Endpoint, HandshakeError,
    LinkError, RawChannel,
};
use tasty_ipc::stream::{self, DEFAULT_LINK_READ_TIMEOUT, StreamControl, StreamFrame, StreamTag};
use tasty_terminal::Terminal;

use crate::out::outln;
use crate::ssh::{self, AttachRoute, Backoff, PortMode, SshTarget};

/// attach할 끝점. 직접 포트(로컬 loopback)는 그 포트와 연결 레코드 토큰, SSH는 라이브러리가 연
/// 연결(터널과 아직 쓰지 않은 첫 채널)이다. 터널은 끝점과 그 위 채널이 쥐고, 마지막 것이 놓이면 끝난다.
pub(crate) struct AttachPoint {
    endpoint: Endpoint,
    /// 첫 링크가 쓸 채널. 쓰면 비고, 다음 링크(손실 뒤 재attach)는 끝점에서 새 채널을 연다.
    first: Cell<Option<RawChannel>>,
    /// 직접 포트. 연결 실패 문구에 쓴다. SSH 경로는 로컬 포트가 드러나지 않는다.
    port: Option<u16>,
}

impl AttachPoint {
    /// 127.0.0.1의 `port`와 그 너머 Tasty의 연결 레코드 토큰. 로컬 loopback attach는 debug 빌드에만 있다.
    #[cfg(debug_assertions)]
    pub(crate) fn direct(port: u16, token: tasty_ipc::connection_record::ConnectionToken) -> Self {
        Self {
            endpoint: remote_link::loopback_endpoint(
                port,
                token,
                remote_link::LOCAL_CONNECT_TIMEOUT,
            ),
            first: Cell::new(None),
            port: Some(port),
        }
    }

    /// SSH 경로가 연 연결([`ssh::connect_attach`]).
    fn over_ssh(connection: Connection) -> Self {
        Self {
            endpoint: connection.endpoint,
            first: Cell::new(Some(connection.channel)),
            port: None,
        }
    }

    /// 다음 링크가 handshake할 연결: 남은 첫 채널, 없으면 끝점의 새 채널.
    fn connection(&self, cancel: &AttemptCancel) -> Result<Connection, LinkError> {
        let channel = match self.first.take() {
            Some(channel) => channel,
            None => self.endpoint.connect_more(cancel)?,
        };
        Ok(Connection {
            channel,
            endpoint: self.endpoint.clone(),
        })
    }
}

/// 상대 Tasty와 판이 맞지 않으면 안내 한 줄을 stderr에 쓰고 종료 코드 1로 끝낸다. 다시 걸지 않는다.
/// 터널은 호출자가 먼저 놓는다(ssh 자식을 남기지 않게).
fn exit_incompatible() -> ! {
    crate::out::errln!("{}", tasty_i18n::t("cli.attach.incompatible"));
    std::process::exit(1);
}

/// 판이 맞지 않는 실패면 [`exit_incompatible`]로 끝낸다. 아니면 오류를 그대로 돌려준다. 쓰는 곳(로컬
/// loopback attach)이 debug 빌드에만 있다.
#[cfg(debug_assertions)]
pub(crate) fn exit_if_incompatible(error: anyhow::Error) -> anyhow::Error {
    if remote_link::is_incompatible(&error) {
        exit_incompatible();
    }
    error
}

/// `point`에 handshake v2 attach 링크를 연다. 연결 자체가 안 되면 종전의 연결 실패 문구로 바꾼다.
pub(crate) fn open_link(
    point: &AttachPoint,
    target: AttachTarget,
) -> Result<(StreamConnection, u32)> {
    let config = remote_link::dial_config(remote_link::device_key()?, DEFAULT_LINK_READ_TIMEOUT);
    let cancel = AttemptCancel::new();
    point
        .connection(&cancel)
        .map_err(anyhow::Error::from)
        .and_then(|connection| {
            let options = remote_link::AttachOptions::default();
            StreamConnection::open_on(connection, &config, target, &options, &cancel)
        })
        .map_err(|error| {
            match (
                point.port,
                remote_link::link_error(&error).map(LinkError::handshake_error),
            ) {
                (Some(port), Some(HandshakeError::Connect(ConnectError::Io(io)))) => {
                    anyhow::anyhow!(
                        "{}",
                        tasty_i18n::t_fmt2(
                            "cli.request.connect_failed",
                            &port.to_string(),
                            &io.to_string()
                        )
                    )
                }
                _ => error,
            }
        })
}

/// SSH attach 실패를 사용자 문구로 돈다. 라이브러리가 채널이 닫힌 것을 원격 포트에 리스너가 없다고
/// 판정했으면 그 안내([`ssh::RemoteListenerAbsent`])를 앞에 둔다.
fn explain_ssh_failure(error: anyhow::Error) -> anyhow::Error {
    match ssh::listener_absent_port(&error) {
        Some(remote_port) => error.context(ssh::RemoteListenerAbsent { remote_port }),
        None => error,
    }
}

/// 터널을 연 뒤 링크 handshake가 실패했을 때 다시 걸지. 재연결이 켜져 있고 라이브러리 분류가 일시
/// 실패(상대 busy·시간 초과·채널 닫힘 등)일 때만이다. 영구 거절(토큰·서명·자기 자신 등)과 링크가
/// 아닌 오류는 그대로 돌려준다. GUI 재연결과 같은 라이브러리 분류([`LinkError::is_retryable`])다.
fn retries_link_failure(reconnect: bool, error: &anyhow::Error) -> bool {
    reconnect && remote_link::link_error(error).is_some_and(LinkError::is_retryable)
}

/// SSH로 원격 Tasty에 첫 채널까지 연다. 판이 맞지 않으면 [`exit_incompatible`]로 끝낸다. 다시 걸어도
/// 같은 실패(포트 발견과 터널의 대상 불일치·자기 자신)와 재연결을 끈 실패는 오류로 돌려준다. 다시 걸
/// 실패는 안내를 쓰고 `None`이며, 기다리는 일은 [`ssh_attach_loop`]가 한다.
fn connect_ssh_or_report(route: &AttachRoute, reconnect: bool) -> Result<Option<AttachPoint>> {
    let error = match ssh::connect_attach(route, &AttemptCancel::new()) {
        Ok(connection) => return Ok(Some(AttachPoint::over_ssh(connection))),
        Err(error) => error,
    };
    if remote_link::is_incompatible(&error) {
        exit_incompatible();
    }
    if !reconnect || remote_link::is_permanent(&error) || remote_link::is_self_attach(&error) {
        return Err(error);
    }
    let key = if error.downcast_ref::<ssh::PortDiscoveryError>().is_some() {
        "cli.attach.port_discovery_failed_retry"
    } else {
        "cli.attach.tunnel_failed_retry"
    };
    crate::out::errln!("{}", tasty_i18n::t_fmt(key, &error.to_string()));
    Ok(None)
}

/// SSH attach의 바깥 루프. `connect`가 터널과 첫 채널을 열고 `attach`가 그 위에서 attach한다.
/// `send`는 루프 전체가 한 번만 쓰며, `attach`가 attached를 받은 뒤 꺼내므로 다시 걸린 회차에는 비어 있다.
/// 백오프는 attach가 성립해 돌아왔을 때만 처음으로 돌리므로, handshake가 거듭 일시 거절되면 대기가 늘어난다.
/// `wait`는 대기 시간만큼 멈춘다(시험은 멈추지 않고 기록한다).
fn ssh_attach_loop<'s, P>(
    reconnect: bool,
    send: Option<&'s str>,
    mut connect: impl FnMut() -> Result<Option<P>>,
    mut attach: impl FnMut(&P, &mut Option<&'s str>) -> Result<AttachExit>,
    mut wait: impl FnMut(Duration),
) -> Result<()> {
    let mut send = send;
    let mut backoff = Backoff::new();
    let mut pause = |backoff: &mut Backoff| {
        wait(backoff.current());
        backoff.advance();
    };
    loop {
        // ① 원격 레코드 발견과 터널, 첫 채널(라이브러리 SSH 전송). 터널은 연결이 쥔다(원격 데몬은 생존).
        let Some(point) = connect()? else {
            pause(&mut backoff);
            continue;
        };

        // ② attach. 끊긴 첫 채널은 라이브러리가 리스너 판정으로 설명한다.
        let attached = match attach(&point, &mut send) {
            Ok(exit) => exit,
            Err(e) if remote_link::is_incompatible(&e) => {
                drop(point);
                exit_incompatible();
            }
            Err(e) if retries_link_failure(reconnect, &e) => {
                crate::out::errln!(
                    "{}",
                    tasty_i18n::t_fmt("cli.attach.tunnel_failed_retry", &e.to_string())
                );
                drop(point);
                pause(&mut backoff);
                continue;
            }
            Err(e) => return Err(explain_ssh_failure(e)),
        };
        backoff.reset();
        use tasty_remote::{
            client_session::SessionState,
            driver::{Command, Driver},
            transport_end::EndReason,
        };
        if matches!(attached, AttachExit::Completed) {
            return Ok(());
        }
        let driver = Driver {
            phase: SessionState::Connected,
            resync_released: false,
            reconnect,
        };
        match driver.ended(EndReason::Lost) {
            Command::Reconnect => {
                crate::out::errln!("{}", tasty_i18n::t("cli.attach.disconnected_reconnect"));
                drop(point); // 터널을 놓고 다시 연다.
                pause(&mut backoff);
                continue;
            }
            _ => return Ok(()),
        }
    }
}

/// SSH attach 경로 설정: ssh 실행 파일, 포트 발견 모드, 검증 환경 여부.
fn attach_route(
    target: SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
) -> Result<AttachRoute> {
    Ok(AttachRoute {
        ssh: ssh::resolve_ssh_path(),
        target,
        remote_tasty: remote_tasty.to_string(),
        mode: PortMode::parse(port_mode)?,
        // 자동 검증 한정 host key accept-new. 변수가 없으면 host key 옵션을 넘기지 않고 사용자 ssh 설정을 따른다.
        verify: crate::ssh::verification_enabled(),
        debug: cfg!(debug_assertions),
        port_file: port_file.map(str::to_string),
    })
}

/// attach 종료 사유. 호출자가 백오프 재연결 여부를 정한다.
pub(crate) enum AttachExit {
    /// 정상 종료(mirror-dump 1회성 완료, raw 의 사용자 detach/EOF, force-detach).
    Completed,
    /// 연결이 예기치 않게 끊김(터널/서버 단절) — 재연결 대상.
    Disconnected,
}

/// 연결 종료 사유. Desynced는 이 모듈에서 재attach하므로 공개 AttachExit에는 포함하지 않는다.
enum SessionEnd {
    Exit(AttachExit),
    /// 서버가 이 연결의 프레임을 버렸다고 알렸고(`StreamControl::Loss`), 옛 연결을 놓았다.
    /// 값은 그 연결에서 통지된 프레임 수의 합.
    Desynced(u64),
}

/// dump의 손실 복구 횟수 상한. 초과하면 수집을 마치고 stderr로 손실을 알린다.
/// raw bridge는 사용자가 종료할 수 있어 이 횟수 제한을 적용하지 않는다.
const DUMP_RESYNC_LIMIT: u32 = 3;

/// dump 수집 창의 남은 시간. 창이 끝났으면 `None`이다. 연결 유지 Ping은 라이브러리 채널이 보낸다.
fn remaining_until(deadline: Instant) -> Option<Duration> {
    Some(deadline.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero())
}

/// 손실 통지를 받겠다고 선언한다. 선언이 없으면 서버는 그 연결의 StreamHub 누적 손실을 종전대로
/// 조용히 버린다(터미널 구독 넘침은 선언과 무관하게 Loss { frames: 1 }를 시도하고 연결을 끝낸다 —
/// tasty_attach_protocol 의 StreamControl::Loss). 보내지 못해도 attach 는 이어간다 — 그 연결은 종전 동작이 될 뿐이다.
fn declare_loss_notify(conn: &mut StreamConnection) {
    let declare = match serde_json::to_vec(&StreamControl::ClientLossNotify {}) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("attach: loss-notify declaration did not serialize: {e}");
            return;
        }
    };
    if let Err(e) = conn.send(StreamTag::Control, &declare) {
        tracing::warn!(
            "attach: loss-notify declaration was not sent; this session will not hear of StreamHub queue gaps: {e}"
        );
    }
}

/// mid-session Control 프레임이 이 client 에게 무슨 뜻인가.
enum ControlSignal {
    ForceDetached,
    Loss(u64),
    Other,
}

fn classify_control(payload: &[u8]) -> ControlSignal {
    use tasty_remote::control::{Event, classify};
    match classify(payload, |_| false) {
        Event::End(_) => ControlSignal::ForceDetached,
        Event::Loss(frames) => ControlSignal::Loss(frames),
        Event::InputProcessed(_) | Event::Consumed | Event::Other => ControlSignal::Other,
    }
}

/// loopback 포트나 SSH 연결에 attach한다. Loss면 다시 연결한다.
/// send는 attached를 받은 연결이 꺼내 쓰므로 원격 명령이 중복 실행되지 않는다. 호출자가 같은 값을
/// 다음 연결에 넘기면 비어 있다.
pub(crate) fn run_attach_on_port(
    point: &AttachPoint,
    surface: u32,
    dump_after: Option<u64>,
    send: &mut Option<&str>,
    raw: bool,
) -> Result<AttachExit> {
    attach_with_raw_output(
        std::io::stdout(),
        raw,
        send,
        |send, resync_allowed, mut out| {
            attach_surface_once(
                point,
                surface,
                dump_after,
                send,
                raw,
                resync_allowed,
                &mut out,
            )
        },
    )
}

/// 재동기화로 이어지는 raw 세션들이 함께 쓰는 정리 경계를 하나 만들어 반복 전체를 감싼다.
/// 경계는 이 함수를 벗어날 때 한 번 정리된다. SSH 재연결은 이 함수를 다시 부르므로 연결
/// 회차마다 끊길 때 한 번 정리하고, 새 첫 화면이 모드를 다시 켠다.
fn attach_with_raw_output(
    out: impl Write,
    raw: bool,
    send: &mut Option<&str>,
    mut once: impl FnMut(&mut Option<&str>, bool, &mut dyn Write) -> Result<SessionEnd>,
) -> Result<AttachExit> {
    let mut out = RawOutput::new(out);
    attach_with_resync(raw, send, |send, resync_allowed| {
        once(send, resync_allowed, &mut out)
    })
}

/// 연결 한 번(`once`)을 손실 통지마다 다시 부른다. send는 attached를 받은 연결이 꺼내 쓴다.
fn attach_with_resync(
    raw: bool,
    send: &mut Option<&str>,
    mut once: impl FnMut(&mut Option<&str>, bool) -> Result<SessionEnd>,
) -> Result<AttachExit> {
    let mut resyncs = 0u32;
    loop {
        let resync_allowed = raw || resyncs < DUMP_RESYNC_LIMIT;
        match once(send, resync_allowed)? {
            SessionEnd::Exit(exit) => return Ok(exit),
            SessionEnd::Desynced(frames) => {
                resyncs += 1;
                crate::out::errln!(
                    "{}",
                    tasty_i18n::t_count("cli.attach.resyncing", frames, &[&frames.to_string()])
                );
            }
        }
    }
}

/// 핸드셰이크 ack 다음의 attach 결과 Control 프레임을 읽는다. `attached`면 그 Control과 함께 입력을
/// 꺼내 이 연결에 넘긴다. 입력은 attach가 성립한 연결의 몫이라, 뒤의 재attach와 재연결에는 비어 있다.
/// 거절(`attach_error`, 문구 키 `rejected_key`. 강제 해제 사유는 강제 끊김 문구)이나 예상 밖 프레임이면
/// 입력을 그대로 두고 오류다.
fn take_on_attached<'s>(
    first: &StreamFrame,
    attached: &str,
    rejected_key: &str,
    send: &mut Option<&'s str>,
) -> Result<(serde_json::Value, Option<&'s str>)> {
    if first.tag != StreamTag::Control {
        bail!(
            "{}",
            tasty_i18n::t_fmt(
                "cli.attach.unexpected_first_frame",
                &format!("{:?}", first.tag)
            )
        );
    }
    let ctrl: serde_json::Value = serde_json::from_slice(&first.payload)?;
    let reason = ctrl.get("reason").and_then(|v| v.as_str());
    match ctrl.get("event").and_then(|v| v.as_str()) {
        Some(event) if event == attached => Ok((ctrl, send.take())),
        // 연결을 준비하는 동안 점유가 강제로 풀렸다. 연결된 뒤의 강제 끊김과 같은 문구로 알린다.
        Some("attach_error") if reason == Some(stream::ATTACH_REJECTED_FORCE_DETACHED) => {
            bail!("{}", tasty_i18n::t("cli.attach.force_detached"));
        }
        Some("attach_error") => {
            bail!(
                "{}",
                tasty_i18n::t_fmt(rejected_key, reason.unwrap_or("unknown"))
            );
        }
        // 옛 서버는 연결을 준비하는 동안의 강제 끊기를 첫 Control `force_detached`로 알린다. 점유한
        // workspace가 사라진 정리는 workspace가 없다는 거절과 같다.
        Some(stream::FORCE_DETACHED_EVENT) => {
            if reason == Some(stream::FORCE_DETACH_WORKSPACE_GONE) {
                bail!("{}", tasty_i18n::t_fmt(rejected_key, "workspace_not_found"));
            }
            bail!("{}", tasty_i18n::t("cli.attach.force_detached"));
        }
        other => bail!(
            "{}",
            tasty_i18n::t_fmt("cli.attach.unexpected_control_event", &format!("{other:?}"))
        ),
    }
}

/// [`run_attach_on_port`] 의 연결 한 번.
fn attach_surface_once(
    point: &AttachPoint,
    surface: u32,
    dump_after: Option<u64>,
    send: &mut Option<&str>,
    raw: bool,
    resync_allowed: bool,
    raw_out: &mut impl Write,
) -> Result<SessionEnd> {
    let (mut conn, client_id) = open_link(point, AttachTarget::Surface(surface))?;

    // 핸드셰이크 ack 다음의 attach 결과 Control 프레임.
    let (ctrl, send) = take_on_attached(&conn.recv()?, "attached", "cli.attach.rejected", send)?;
    let cols = ctrl.get("cols").and_then(|v| v.as_u64()).unwrap_or(80) as usize;
    let rows = ctrl.get("rows").and_then(|v| v.as_u64()).unwrap_or(24) as usize;
    declare_loss_notify(&mut conn);
    crate::out::errln!(
        "{}",
        tasty_i18n::t_args(
            "cli.attach.attached_surface",
            &[
                &surface.to_string(),
                &client_id.to_string(),
                &cols.to_string(),
                &rows.to_string()
            ]
        )
    );

    if raw {
        run_raw_bridge(conn, send, raw_out)
    } else {
        run_mirror_dump(conn, cols, rows, dump_after, send, resync_allowed)
    }
}

/// 원격 레코드를 찾아 SSH 터널로 attach한다. 끊기면 터널과 연결을 다시 만들며
/// --no-reconnect로 재연결을 끌 수 있다. 원격 세션은 서버에 남는다.
#[allow(clippy::too_many_arguments)]
pub fn run_attach_ssh(
    target: SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
    surface: u32,
    dump_after: Option<u64>,
    send: Option<&str>,
    raw: bool,
    reconnect: bool,
) -> Result<()> {
    let route = attach_route(target, remote_tasty, port_mode, port_file)?;
    ssh_attach_loop(
        reconnect,
        send,
        || connect_ssh_or_report(&route, reconnect),
        |point, send| run_attach_on_port(point, surface, dump_after, send, raw),
        tasty_utils::time::sleep,
    )
}

/// workspace attach(로컬/SSH 공용). 핸드셰이크 → `attached_workspace` 디스크립터
/// 파싱 → 터미널마다 mirror 생성 + 비-터미널 placeholder 기록 → demux-dump.
///
/// 손실 통지로 끝난 연결은 [`run_attach_on_port`] 와 같은 규칙으로 다시 붙는다.
pub(crate) fn run_attach_workspace_on_port(
    point: &AttachPoint,
    workspace: u32,
    dump_after: Option<u64>,
    send: &mut Option<&str>,
    send_to: Option<u32>,
) -> Result<AttachExit> {
    let mut resyncs = 0u32;
    loop {
        let resync_allowed = resyncs < DUMP_RESYNC_LIMIT;
        match attach_workspace_once(point, workspace, dump_after, send, send_to, resync_allowed)? {
            SessionEnd::Exit(exit) => return Ok(exit),
            SessionEnd::Desynced(frames) => {
                resyncs += 1;
                crate::out::errln!(
                    "{}",
                    tasty_i18n::t_count("cli.attach.resyncing", frames, &[&frames.to_string()])
                );
            }
        }
    }
}

/// [`run_attach_workspace_on_port`] 의 연결 한 번.
fn attach_workspace_once(
    point: &AttachPoint,
    workspace: u32,
    dump_after: Option<u64>,
    send: &mut Option<&str>,
    send_to: Option<u32>,
    resync_allowed: bool,
) -> Result<SessionEnd> {
    let (mut conn, client_id) = open_link(point, AttachTarget::Workspace(workspace))?;

    let (ctrl, send) = take_on_attached(
        &conn.recv()?,
        "attached_workspace",
        "cli.attach.workspace_rejected",
        send,
    )?;

    // surfaces 디스크립터 → 터미널 mirror + 비-터미널 placeholder. 트리 순서 보존.
    let surfaces = ctrl
        .get("surfaces")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut mirrors: Vec<(u32, Terminal)> = Vec::new();
    let mut placeholders: Vec<(u32, String)> = Vec::new();
    for s in &surfaces {
        let remote_id = s.get("remote_id").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        match s.get("role").and_then(|v| v.as_str()) {
            Some("terminal") => {
                let cols = s.get("cols").and_then(|v| v.as_u64()).unwrap_or(80) as usize;
                let rows = s.get("rows").and_then(|v| v.as_u64()).unwrap_or(24) as usize;
                mirrors.push((remote_id, Terminal::new_detached(cols, rows)));
            }
            _ => {
                let kind = s
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                placeholders.push((remote_id, kind));
            }
        }
    }
    crate::out::errln!(
        "{}",
        tasty_i18n::t_args(
            "cli.attach.attached_workspace",
            &[
                &workspace.to_string(),
                &client_id.to_string(),
                &mirrors.len().to_string(),
                &placeholders.len().to_string()
            ]
        )
    );

    declare_loss_notify(&mut conn);
    run_workspace_mirror_dump(
        conn,
        mirrors,
        placeholders,
        dump_after,
        send,
        send_to,
        resync_allowed,
    )
}

/// workspace 단위 원격 attach. surface attach와 포트 발견·터널·백오프를 공유한다.
#[allow(clippy::too_many_arguments)]
pub fn run_attach_workspace_ssh(
    target: SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
    workspace: u32,
    dump_after: Option<u64>,
    send: Option<&str>,
    send_to: Option<u32>,
    reconnect: bool,
) -> Result<()> {
    let route = attach_route(target, remote_tasty, port_mode, port_file)?;
    ssh_attach_loop(
        reconnect,
        send,
        || connect_ssh_or_report(&route, reconnect),
        |point, send| run_attach_workspace_on_port(point, workspace, dump_after, send, send_to),
        tasty_utils::time::sleep,
    )
}

fn send_detach_notice(writer: &StreamWriter) {
    if let Err(error) = writer.send(StreamTag::Detach, &[]) {
        tracing::debug!(%error, "detach notice could not reach the closing server");
    }
}

fn join_attach_reader(reader: thread::JoinHandle<()>) {
    if reader.join().is_err() {
        tracing::warn!("attach reader thread panicked during cleanup");
    }
}

/// workspace demux-dump: surface-prefixed Data 를 demux 해 각 mirror 에 feed,
/// deadline 후 surface 별 화면을 섹션으로 stdout 출력. 검증 핵심(GUI 없이 N grid 확인).
///
/// 손실 통지를 받으면 `resync_allowed` 일 때 수집을 멈추고 옛 연결을 놓아
/// [`SessionEnd::Desynced`] 를 돌려준다(화면은 찍지 않는다 — 다시 붙어 새로 받는다).
/// 아니면 수집을 이어가고, 끝에 stderr 로 공백이 있다고 알린다.
fn run_workspace_mirror_dump(
    mut conn: StreamConnection,
    mut mirrors: Vec<(u32, Terminal)>,
    placeholders: Vec<(u32, String)>,
    dump_after: Option<u64>,
    send: Option<&str>,
    send_to: Option<u32>,
    resync_allowed: bool,
) -> Result<SessionEnd> {
    let collect_ms = dump_after.unwrap_or(500);

    // 초기 입력 1 회(지정 surface 로 surface-prefixed).
    if let Some(s) = send {
        match send_to {
            Some(sid) => conn.send(
                StreamTag::Data,
                &stream::encode_mux(sid, &decode_escapes(s)),
            )?,
            None => {
                crate::out::errln!("{}", tasty_i18n::t("cli.attach.send_requires_send_to"))
            }
        }
    }

    // 링크 소유권(`_link`)은 이 함수가 끝날 때까지 쥔다. 놓으면 링크가 양방향으로 닫힌다.
    let (mut frames, writer, _link) = conn.into_parts();
    let (tx, rx) = mpsc::channel::<StreamFrame>();
    let reader = thread::spawn(move || {
        while let Ok(frame) = frames.read_frame() {
            let stop = frame.tag == StreamTag::Detach;
            if tx.send(frame).is_err() || stop {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_millis(collect_ms);
    let mut forced = false;
    let mut disconnected = false;
    let mut desynced = false;
    let mut lost = 0u64;
    while let Some(wait) = remaining_until(deadline) {
        match rx.recv_timeout(wait) {
            Ok(frame) => match frame.tag {
                StreamTag::Data => {
                    if let Some((sid, payload)) = stream::decode_mux(&frame.payload)
                        && let Some((_, m)) = mirrors.iter_mut().find(|(id, _)| *id == sid)
                    {
                        m.feed_bytes(payload);
                    }
                }
                StreamTag::Control => match classify_control(&frame.payload) {
                    ControlSignal::ForceDetached => {
                        forced = true;
                        break;
                    }
                    ControlSignal::Loss(frames) => {
                        lost += frames;
                        if resync_allowed {
                            desynced = true;
                            break;
                        }
                    }
                    ControlSignal::Other => {}
                },
                StreamTag::Detach => {
                    forced = true;
                    break;
                }
                // 라이브러리 채널이 Ping을 읽어 버리고 보내기도 한다. 여기에는 오지 않는다.
                StreamTag::Ping => {}
                // CLI mirror-dump 는 terminal grid 재구성만 한다 — mesh 바이트를
                // 디코드/렌더할 GPU 파이프라인이 없으므로 무시(attach mesh mirror
                // 는 GUI client 전용, `docs/dev-guide/attach-behavior.md` "mesh
                // mirror 채널" 절).
                StreamTag::MeshData => {}
            },
            // 수집 창이 끝났다. 루프 머리가 끝낸다.
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                disconnected = true;
                break;
            }
        }
    }

    if desynced {
        return Ok(SessionEnd::Desynced(release_for_resync(
            writer, reader, lost,
        )));
    }

    // 각 surface 화면을 섹션 헤더와 함께 stdout 으로 — 검증 grep 용.
    for (sid, m) in &mirrors {
        outln!("=== surface {sid} ===")?;
        outln!("{}", m.screen_text(true))?;
    }
    for (sid, kind) in &placeholders {
        outln!("=== surface {sid} (placeholder: {kind}) ===")?;
    }

    if !forced && !disconnected {
        send_detach_notice(&writer);
    } else if forced {
        crate::out::errln!("{}", tasty_i18n::t("cli.attach.force_detached"));
    }
    join_attach_reader(reader);
    report_unrecovered_loss(lost);
    Ok(SessionEnd::Exit(if disconnected {
        AttachExit::Disconnected
    } else {
        AttachExit::Completed
    }))
}

/// 수집 시간이 끝나면 화면을 출력하고 Completed를 반환한다.
/// 그 전에 reader가 끊기면 Disconnected로 재연결을 요청한다. Loss는 workspace dump와 동일하게 처리한다.
fn run_mirror_dump(
    mut conn: StreamConnection,
    cols: usize,
    rows: usize,
    dump_after: Option<u64>,
    send: Option<&str>,
    resync_allowed: bool,
) -> Result<SessionEnd> {
    let collect_ms = dump_after.unwrap_or(500);

    // 초기 입력 1 회(비대화형 검증용).
    if let Some(s) = send {
        conn.send(StreamTag::Data, &decode_escapes(s))?;
    }

    // reader thread → channel; 메인은 deadline 까지 수집해 mirror 에 feed.
    // (소켓 read timeout 은 프레임 중간에 잘릴 수 있어 thread+channel 로 분리.)
    // 링크 소유권(`_link`)은 이 함수가 끝날 때까지 쥔다. 놓으면 링크가 양방향으로 닫힌다.
    let (mut frames, writer, _link) = conn.into_parts();
    let (tx, rx) = mpsc::channel::<StreamFrame>();
    let reader = thread::spawn(move || {
        while let Ok(frame) = frames.read_frame() {
            let stop = frame.tag == StreamTag::Detach;
            if tx.send(frame).is_err() || stop {
                break;
            }
        }
    });

    let mut mirror = Terminal::new_detached(cols, rows);
    let deadline = Instant::now() + Duration::from_millis(collect_ms);
    let mut forced = false;
    let mut disconnected = false;
    let mut desynced = false;
    let mut lost = 0u64;
    while let Some(wait) = remaining_until(deadline) {
        match rx.recv_timeout(wait) {
            Ok(frame) => match frame.tag {
                StreamTag::Data => {
                    mirror.feed_bytes(&frame.payload);
                }
                StreamTag::Control => match classify_control(&frame.payload) {
                    ControlSignal::ForceDetached => {
                        forced = true;
                        break;
                    }
                    ControlSignal::Loss(frames) => {
                        lost += frames;
                        if resync_allowed {
                            desynced = true;
                            break;
                        }
                    }
                    ControlSignal::Other => {}
                },
                StreamTag::Detach => {
                    forced = true;
                    break;
                }
                // 라이브러리 채널이 Ping을 읽어 버리고 보내기도 한다. 여기에는 오지 않는다.
                StreamTag::Ping => {}
                // 위와 동일 사유 — CLI dump 는 mesh 를 소비하지 않는다.
                StreamTag::MeshData => {}
            },
            // 수집 창이 끝났다. 루프 머리가 끝낸다.
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // reader 스레드 종료 = 소켓 끊김(터널/서버 단절) → 재연결 대상.
                disconnected = true;
                break;
            }
        }
    }

    if desynced {
        return Ok(SessionEnd::Desynced(release_for_resync(
            writer, reader, lost,
        )));
    }

    // mirror 화면을 stdout 으로 — 검증 핵심(GUI 없이 grid 확인).
    outln!("{}", mirror.screen_text(true))?;

    // 정상 종료 시 detach 통지(force-detach/단절이면 서버가 이미 끊음).
    if !forced && !disconnected {
        send_detach_notice(&writer);
    } else if forced {
        crate::out::errln!("{}", tasty_i18n::t("cli.attach.force_detached"));
    }
    join_attach_reader(reader);
    report_unrecovered_loss(lost);
    Ok(SessionEnd::Exit(if disconnected {
        AttachExit::Disconnected
    } else {
        AttachExit::Completed
    }))
}

/// 손실로 끝내는 dump 의 옛 연결을 놓는다 — `Detach` 를 보내고 서버가 소켓을 닫을
/// 때까지(reader 스레드가 EOF 로 끝날 때까지) 기다린다. 서버는 점유 해제를 inbound 에
/// 넣은 **뒤에** 소켓을 닫으므로, 이 함수가 돌아온 뒤 여는 새 연결의 attach 요청은 그
/// 해제 뒤에 처리된다 — 점유가 옛 연결에 남아 재attach 가 거절되는 경합이 없다.
fn release_for_resync(writer: StreamWriter, reader: thread::JoinHandle<()>, lost: u64) -> u64 {
    if let Err(e) = writer.send(StreamTag::Detach, &[]) {
        // 이미 끊기는 중이면 서버가 곧 소켓을 닫는다 — 기다림은 그대로 유효하다.
        tracing::warn!("attach: detach before re-attach was not written: {e}");
    }
    if reader.join().is_err() {
        tracing::warn!(
            "attach: reader thread panicked while waiting for the old connection to close"
        );
    }
    lost
}

/// 재attach 한도를 다 쓰고도 손실이 남았으면 stderr 로 알린다 — 위에 찍힌 화면에 공백이
/// 있을 수 있다. stdout 은 건드리지 않는다(검증 스크립트가 그 형식을 grep 한다).
fn report_unrecovered_loss(lost: u64) {
    if lost > 0 {
        crate::out::errln!(
            "{}",
            tasty_i18n::t_count("cli.attach.desync_unrecovered", lost, &[&lost.to_string()])
        );
    }
}

/// stdin과 서버 reader가 보내는 이벤트. 메인 루프는 이 채널에서 기다려 서버 단절도 처리한다.
enum RawEvent {
    Stdin(Vec<u8>),
    StdinEof,
    Server(StreamFrame),
    /// server reader 의 `conn.recv()` 가 `Err` — 조용한 끊김(재연결 대상).
    ServerRecvErr,
}

/// stdin→서버, 서버→stdout을 연결한다. Ctrl+\(0x1c)로 detach한다.
/// 서버 reader와 공용 stdin 리더의 이벤트를 채널에서 받아 단절 사유를 반환한다.
/// 세션마다 stdin sender만 교체하며, 전환 중 입력은 유실될 수 있다.
fn run_raw_bridge(
    conn: StreamConnection,
    send: Option<&str>,
    out: &mut impl Write,
) -> Result<SessionEnd> {
    // 입력·Detach 송신용 writer. 여러 스레드가 나눠 써도 프레임이 섞이지 않는다. 조용한 동안의 Ping은
    // 라이브러리 채널이 보낸다.
    let writer = conn.writer();
    if let Some(s) = send {
        writer.send(StreamTag::Data, &decode_escapes(s))?;
    }

    let (tx, rx) = mpsc::channel::<RawEvent>();

    // stdin 라우팅: 프로세스 전역 리더 스레드(있으면 재사용, 없으면 최초 1 회
    // 스폰)의 슬롯에 이 세션의 sender 를 설치한다. 새 스레드는 스폰하지 않는다.
    let (slot, eof_latch) = stdin_router();
    install_sender(slot, eof_latch, tx.clone());

    // server reader thread: 서버 출력 → 채널. 링크도 이 스레드가 쥔다. `conn.recv()` 가 `Err` 면 명시적으로
    // `ServerRecvErr` 를 보낸다(채널 drop 감지에 기대지 않음 — tx clone 이 stdin
    // 라우팅 슬롯에도 남아있어 drop 만으로는 신호가 안 된다).
    {
        let mut conn = conn;
        let tx = tx.clone();
        thread::spawn(move || {
            loop {
                match conn.recv() {
                    Ok(frame) => {
                        let is_detach = frame.tag == StreamTag::Detach;
                        if tx.send(RawEvent::Server(frame)).is_err() || is_detach {
                            break;
                        }
                    }
                    Err(_) => {
                        #[expect(
                            clippy::let_underscore_must_use,
                            reason = "The receiving session or event loop may have already ended."
                        )]
                        // 채널 receiver 가 이미 drop 된 정상 종료 케이스(메인 루프가
                        // stdin EOF/detach 등 다른 사유로 먼저 return) — 송신 실패 무시.
                        let _ = tx.send(RawEvent::ServerRecvErr);
                        break;
                    }
                }
            }
        });
    }
    drop(tx); // 남은 건 stdin 슬롯과 server 스레드가 쥔 clone 뿐 — 원본은 더 필요 없음.

    // main: 채널 이벤트를 기다린다(더 이상 stdin syscall 에 직접 블록하지 않음).
    // 실제 출력은 `Stdout` 이고 쓸 때마다 잠근다 — 이전 코드가 프레임마다 `lock()` 하던 것과 같다.
    // `StdoutLock` 을 넘기면 루프가 도는 내내 잠금을 붙들어 다른 스레드가 막힌다.
    raw_bridge_main_loop(rx, writer, out)
}

/// raw attach 가 끝날 때 호출 터미널에 쓰는 바이트. 첫 화면이 원본의 현재 펜과 입력 모드를 싣고
/// PTY 출력도 그것을 남겨서, 그대로 두면 사용자 셸이 그 속성과 마우스 보고를 이어받는다.
/// SGR 을 초기화하고 마우스 추적(1000/1002/1003)·SGR 마우스(1006)·포커스 보고(1004)·
/// bracketed paste(2004)·애플리케이션 커서 키(1)를 끄고 커서를 표시한다. 대체 화면은 호출
/// 터미널이 지금 그 화면인지 알 수 없어 건드리지 않는다.
const RAW_END_RESET: &[u8] =
    b"\x1b[0m\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[?2004l\x1b[?1l\x1b[?25h";

/// 재동기화로 이어지는 raw 세션들이 호출 터미널에 쓰는 출력이자 정리 경계. 한 번이라도 쓰기를
/// 시도했으면 경계를 벗어날 때(반환, 패닉 unwind) [`RAW_END_RESET`] 을 한 번 쓴다. 재동기화
/// 사이에는 쓰지 않는다(새 첫 화면이 곧 이어진다). SSH 재연결마다 경계가 새로 생기므로 끊길
/// 때 한 번 쓰고, 새 첫 화면이 모드를 다시 켠다. 신호·abort·강제 종료에는 돌지 않는다.
struct RawOutput<W: Write> {
    out: W,
    dirty: bool,
}

impl<W: Write> RawOutput<W> {
    fn new(out: W) -> Self {
        Self { out, dirty: false }
    }
}

impl<W: Write> Write for RawOutput<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.dirty = true;
        self.out.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

impl<W: Write> Drop for RawOutput<W> {
    fn drop(&mut self) {
        if !self.dirty {
            return;
        }
        if let Err(error) = self
            .out
            .write_all(RAW_END_RESET)
            .and_then(|()| self.out.flush())
            && error.kind() != std::io::ErrorKind::BrokenPipe
        {
            tracing::warn!(%error, "terminal modes could not be reset after the raw attach ended");
        }
    }
}

/// 실제 stdin·소켓을 읽는 스레드와 분리한 이벤트 처리. 시험은 RawEvent를 직접 보낸다.
fn raw_bridge_main_loop(
    rx: mpsc::Receiver<RawEvent>,
    writer: StreamWriter,
    out: &mut impl Write,
) -> Result<SessionEnd> {
    use AttachExit::{Completed, Disconnected};
    let done = |exit| Ok(SessionEnd::Exit(exit));
    loop {
        match rx.recv() {
            Ok(RawEvent::Stdin(data)) => {
                if let Some(pos) = data.iter().position(|&b| b == 0x1c) {
                    // Ctrl+\ 이전 바이트만 보내고 detach.
                    if pos > 0
                        && let Err(error) = writer.send(StreamTag::Data, &data[..pos])
                    {
                        tracing::warn!(%error, "input could not be flushed before detach");
                    }
                    send_detach_notice(&writer);
                    return done(Completed);
                }
                if writer.send(StreamTag::Data, &data).is_err() {
                    return done(Completed);
                }
            }
            Ok(RawEvent::StdinEof) => return done(Completed),
            Ok(RawEvent::Server(frame)) => match frame.tag {
                StreamTag::Data => {
                    if let Err(error) = out.write_all(&frame.payload).and_then(|()| out.flush()) {
                        if error.kind() == std::io::ErrorKind::BrokenPipe {
                            return done(Completed);
                        }
                        return Err(error.into());
                    }
                }
                StreamTag::Detach => return done(Completed),
                StreamTag::Control => match classify_control(&frame.payload) {
                    ControlSignal::ForceDetached => {
                        crate::out::errln!("\r\n{}", tasty_i18n::t("cli.attach.force_detached"));
                        return done(Completed);
                    }
                    // 화면이 이어지지 않는다 — 옛 연결을 놓고 다시 붙는다. 새 snapshot 이
                    // 화면을 처음부터 다시 그린다(docs/dev-guide/attach-behavior.md#밀어내기-실패와-누적-손실).
                    ControlSignal::Loss(frames) => {
                        return Ok(release_raw_for_resync(&rx, &writer, frames));
                    }
                    ControlSignal::Other => {}
                },
                // 라이브러리 채널이 Ping을 읽어 버린다. 여기에는 오지 않는다.
                StreamTag::Ping => {}
                // raw 브리지는 순수 PTY passthrough — mesh 는 소비 대상이 아니다.
                StreamTag::MeshData => {}
            },
            Ok(RawEvent::ServerRecvErr) => return done(Disconnected),
            // 두 송신 스레드가 모두 죽어야만 발생 — 사실상 도달 불가(stdin 스레드는
            // 항상 종료 전 StdinEof 를 보내고, 있는대로 서버 스레드도 ServerRecvErr
            // 를 보낸다).
            Err(_) => return done(Completed),
        }
    }
}

/// Detach를 보내고 서버의 Detach 또는 EOF를 기다린다. 일반 입력은 이 동안 버린다.
/// 링크 읽기 제한(DEFAULT_LINK_READ_TIMEOUT)이 지나면 다시 attach하므로 서버의 점유 해제와 경합할 수 있다.
/// stdin EOF와 Ctrl+\는 버리지 않고 세션을 끝낸다. 삼키면 다음 세션이 종료 신호를 받지 못한다.
fn release_raw_for_resync(
    rx: &mpsc::Receiver<RawEvent>,
    writer: &StreamWriter,
    frames: u64,
) -> SessionEnd {
    if let Err(e) = writer.send(StreamTag::Detach, &[]) {
        tracing::warn!("attach: detach before re-attach was not written: {e}");
    }
    let deadline = Instant::now() + DEFAULT_LINK_READ_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(RawEvent::ServerRecvErr) => break,
            Ok(RawEvent::Server(f)) if f.tag == StreamTag::Detach => break,
            Ok(RawEvent::StdinEof) => return SessionEnd::Exit(AttachExit::Completed),
            Ok(RawEvent::Stdin(data)) if data.contains(&0x1c) => {
                return SessionEnd::Exit(AttachExit::Completed);
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    "attach: the old connection did not close before the link read timeout; re-attaching anyway"
                );
                break;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    SessionEnd::Desynced(frames)
}

/// 입력 문자열의 escape 를 raw 바이트로 디코딩: `\r \n \t \0 \\ \xNN`.
/// (요청-응답 경로의 `unescape` 와 달리 `\xNN` 제어바이트를 지원 — raw 입력 주입용.)
fn decode_escapes(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'0' => {
                    out.push(0);
                    i += 2;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                }
                b'x' if i + 3 < bytes.len() => {
                    let hi = (bytes[i + 2] as char).to_digit(16);
                    let lo = (bytes[i + 3] as char).to_digit(16);
                    if let (Some(h), Some(l)) = (hi, lo) {
                        out.push((h * 16 + l) as u8);
                        i += 4;
                    } else {
                        out.push(b'\\');
                        i += 1;
                    }
                }
                _ => {
                    out.push(b'\\');
                    i += 1;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::decode_escapes;

    /// SSH attach 루프가 링크 handshake 실패를 다시 걸지: 일시 거절(busy)은 재연결이 켜져 있을 때만
    /// 다시 걸고, 영구 거절(틀린 토큰)과 링크가 아닌 오류는 재연결이 켜져 있어도 끝낸다.
    #[test]
    fn only_a_passing_link_refusal_is_tried_again() {
        use super::retries_link_failure;
        use tasty_ipc::remote_link::{HandshakeError, LinkError, RejectReason};
        let refused = |reason| {
            anyhow::Error::new(LinkError::from(HandshakeError::Rejected {
                reason,
                error: String::new(),
                ext: None,
            }))
        };
        assert!(retries_link_failure(true, &refused(RejectReason::Busy)));
        assert!(!retries_link_failure(false, &refused(RejectReason::Busy)));
        assert!(!retries_link_failure(
            true,
            &refused(RejectReason::TokenInvalid)
        ));
        assert!(!retries_link_failure(
            true,
            &anyhow::anyhow!("not a link failure")
        ));
    }

    /// 연결을 준비하는 동안 점유가 강제로 풀린 거절은 연결된 뒤의 강제 해제와 같은 문구로 알린다. 옛
    /// 서버가 첫 Control로 보내는 `force_detached`도 같다. 입력은 남는다. surface·workspace 공통이다.
    #[test]
    fn a_force_detach_before_attaching_says_the_server_force_detached() {
        use super::take_on_attached;
        use tasty_ipc::stream::{StreamFrame, StreamTag};
        let control = |json: serde_json::Value| {
            StreamFrame::new(StreamTag::Control, serde_json::to_vec(&json).unwrap())
        };
        let expected = tasty_i18n::t("cli.attach.force_detached").to_string();
        for (attached, rejected) in [
            ("attached", "cli.attach.rejected"),
            ("attached_workspace", "cli.attach.workspace_rejected"),
        ] {
            for first in [
                serde_json::json!({"event": "attach_error", "reason": "force_detached", "holder": null}),
                serde_json::json!({"event": "force_detached", "reason": "force_detach"}),
            ] {
                let mut send = Some("echo once\\r");
                let error =
                    take_on_attached(&control(first.clone()), attached, rejected, &mut send)
                        .expect_err("not attached");
                assert_eq!(error.to_string(), expected, "{attached}: {first}");
                assert_eq!(send, Some("echo once\\r"), "{attached}: the input stays");
            }
        }
    }

    /// attach 결과 Control: 거절이면 입력을 남겨 다음 연결이 보내고, attached를 받은 연결만 입력을
    /// 꺼내므로 그 뒤의 연결(Loss 재attach, SSH 재연결)은 빈 입력을 받는다. surface·workspace 공통이다.
    #[test]
    fn only_the_attached_connection_takes_the_input() {
        use super::take_on_attached;
        use tasty_ipc::stream::{StreamFrame, StreamTag};
        let control = |json: serde_json::Value| {
            StreamFrame::new(StreamTag::Control, serde_json::to_vec(&json).unwrap())
        };
        for (attached, rejected) in [
            ("attached", "cli.attach.rejected"),
            ("attached_workspace", "cli.attach.workspace_rejected"),
        ] {
            let mut send = Some("echo once\\r");
            let refused =
                control(serde_json::json!({"event": "attach_error", "reason": "already_attached"}));
            assert!(take_on_attached(&refused, attached, rejected, &mut send).is_err());
            assert_eq!(
                send,
                Some("echo once\\r"),
                "{attached}: a refusal keeps the input"
            );
            let data = StreamFrame::new(StreamTag::Data, Vec::new());
            assert!(take_on_attached(&data, attached, rejected, &mut send).is_err());
            assert_eq!(
                send,
                Some("echo once\\r"),
                "{attached}: a stray frame keeps the input"
            );

            let ok = control(serde_json::json!({"event": attached, "cols": 80, "rows": 24}));
            let (ctrl, first) =
                take_on_attached(&ok, attached, rejected, &mut send).expect("attached");
            assert_eq!(ctrl["cols"], 80);
            assert_eq!(
                first,
                Some("echo once\\r"),
                "{attached}: the attached connection sends"
            );
            assert_eq!(send, None, "{attached}: the slot is empty after the attach");
            let (_, again) =
                take_on_attached(&ok, attached, rejected, &mut send).expect("attached");
            assert_eq!(
                again, None,
                "{attached}: a later connection does not send again"
            );
        }
    }

    /// SSH 바깥 루프: 첫 연결이 입력을 보낸 뒤 재동기화 handshake가 busy로 거절돼 다시 걸려도 입력은
    /// 다시 보내지 않고, busy가 거듭되는 동안 대기는 500ms에서 두 배로 늘며, attach가 성립하면 처음으로 돌아간다.
    #[test]
    fn a_retried_ssh_attach_sends_once_and_backs_off_until_attached() {
        use super::{AttachExit, ssh_attach_loop};
        use std::time::Duration;
        use tasty_ipc::remote_link::{HandshakeError, LinkError, RejectReason};
        let busy = || {
            anyhow::Error::new(LinkError::from(HandshakeError::Rejected {
                reason: RejectReason::Busy,
                error: String::new(),
                ext: None,
            }))
        };
        let mut sent: Vec<Option<String>> = Vec::new();
        let mut waits: Vec<Duration> = Vec::new();
        let mut round = 0u32;
        ssh_attach_loop(
            true,
            Some("echo once\\r"),
            || Ok(Some(())),
            |_point, send| {
                round += 1;
                match round {
                    // attached를 받아 입력을 보낸 연결이 Loss로 끝나고 재attach가 busy다.
                    1 => {
                        sent.push(send.take().map(str::to_string));
                        Err(busy())
                    }
                    2 | 3 => Err(busy()),
                    4 => {
                        sent.push(send.take().map(str::to_string));
                        Ok(AttachExit::Disconnected)
                    }
                    _ => {
                        sent.push(send.take().map(str::to_string));
                        Ok(AttachExit::Completed)
                    }
                }
            },
            |d| waits.push(d),
        )
        .expect("the loop ends when the attach completes");
        assert_eq!(sent, vec![Some("echo once\\r".to_string()), None, None]);
        let ms = |n| Duration::from_millis(n);
        assert_eq!(waits, vec![ms(500), ms(1000), ms(2000), ms(500)]);
    }

    #[test]
    fn decode_basic_escapes() {
        assert_eq!(decode_escapes("echo hi\\r"), b"echo hi\r".to_vec());
        assert_eq!(decode_escapes("a\\tb\\n"), b"a\tb\n".to_vec());
    }

    #[test]
    fn decode_hex_control_bytes() {
        // \x1b = ESC, \x1c = Ctrl+\
        assert_eq!(decode_escapes("\\x1b[A"), vec![0x1b, b'[', b'A']);
        assert_eq!(decode_escapes("x\\x1cy"), vec![b'x', 0x1c, b'y']);
    }

    #[test]
    fn decode_passthrough_unknown() {
        assert_eq!(decode_escapes("a\\qb"), b"a\\qb".to_vec());
        assert_eq!(decode_escapes("plain"), b"plain".to_vec());
    }
}

/// 실제 stdin·소켓 없이 RawEvent로 종료 및 재연결 판단을 검사한다.
#[cfg(test)]
// 이유: 테스트는 let _ = 사유 주석 정책의 대상이 아니며 제품 lint는 유지한다.
#[allow(clippy::let_underscore_must_use)]
mod raw_bridge_tests {
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::Duration;

    use tasty_ipc::client::{StreamConnection, StreamWriter};
    use tasty_ipc::remote_link::{ChannelConfig, HeartbeatPolicy, RawChannel};
    use tasty_ipc::stream::{StreamFrame, StreamTag};

    use super::{
        AttachExit, RawEvent, RawOutput, SessionEnd, StdinEofLatch, StdinSlot,
        attach_with_raw_output, install_sender, raw_bridge_main_loop, route_stdin_chunk,
        route_stdin_eof,
    };

    /// handshake 없이 소켓을 프레임 채널로 감싼다. Ping이 시험 중에 끼어들지 않게 주기를 길게 둔다.
    /// 연결(읽기 반쪽)은 상대가 닫을 때까지 스레드가 쥔다.
    fn framed_writer(client: TcpStream) -> StreamWriter {
        let long = Duration::from_secs(600);
        let config = ChannelConfig {
            read_timeout: long,
            write_timeout: long,
            heartbeat: HeartbeatPolicy::WhenIdle,
            heartbeat_interval: long,
            drain_cap: Duration::from_secs(2),
        };
        let mut conn =
            StreamConnection::from_framed(RawChannel::from_tcp(client).expect("channel"), &config)
                .expect("framed");
        let writer = conn.writer();
        thread::spawn(move || while conn.recv().is_ok() {});
        writer
    }

    /// 쓰기 대상이 필요할 뿐 내용은 검사하지 않으므로, loopback 소켓 한쪽을 열어 반대쪽에서 계속
    /// 읽어 버림으로써 send-buffer 가 차 write 가 막히는 일이 없게 한다.
    fn dummy_writer() -> StreamWriter {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let client = TcpStream::connect(addr).expect("connect");
        let (mut server_side, _) = listener.accept().expect("accept");
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = server_side.read(&mut buf) {
                if n == 0 {
                    break;
                }
            }
        });
        framed_writer(client)
    }

    struct FailedOutput {
        kind: std::io::ErrorKind,
        fail_flush: bool,
    }

    impl std::io::Write for FailedOutput {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.fail_flush {
                Ok(bytes.len())
            } else {
                Err(std::io::Error::from(self.kind))
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::from(self.kind))
        }
    }

    /// What the boundary writes when the raw attach ends: SGR reset, the input modes off, the cursor shown.
    const END_RESET: &[u8] = b"\x1b[0m\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1004l\x1b[?2004l\x1b[?1l\x1b[?25h";

    fn loss_frame() -> RawEvent {
        let loss =
            serde_json::to_vec(&tasty_ipc::stream::StreamControl::Loss { frames: 1 }).unwrap();
        RawEvent::Server(StreamFrame::new(StreamTag::Control, loss))
    }

    /// Whichever way the session ends, the outer terminal keeps neither the mirrored pen nor
    /// its input modes, and the reset follows the last output once.
    #[test]
    fn ending_a_session_resets_sgr_and_input_modes_after_the_last_output() {
        let ends: [&[fn() -> RawEvent]; 7] = [
            &[|| RawEvent::Stdin(vec![0x1c])],
            &[|| RawEvent::StdinEof],
            &[|| RawEvent::Server(StreamFrame::new(StreamTag::Detach, Vec::new()))],
            &[|| {
                RawEvent::Server(StreamFrame::new(
                    StreamTag::Control,
                    br#"{"event":"force_detached"}"#.to_vec(),
                ))
            }],
            &[|| RawEvent::ServerRecvErr],
            &[loss_frame, || RawEvent::StdinEof],
            &[loss_frame, || RawEvent::Stdin(vec![0x1c])],
        ];
        for end in ends {
            let (tx, rx) = mpsc::channel();
            tx.send(RawEvent::Server(StreamFrame::new(
                StreamTag::Data,
                b"\x1b[41;4mX".to_vec(),
            )))
            .unwrap();
            for event in end {
                tx.send(event()).unwrap();
            }
            let mut kept = Vec::new();
            {
                let mut out = RawOutput::new(&mut kept);
                let result = raw_bridge_main_loop(rx, dummy_writer(), &mut out).unwrap();
                assert!(matches!(result, SessionEnd::Exit(_)));
            }
            assert_eq!(kept, [b"\x1b[41;4mX".as_slice(), END_RESET].concat());
        }
    }

    /// A resync redraws through the next snapshot, so the session writes nothing of its own.
    #[test]
    fn a_resync_leaves_the_output_alone() {
        let (tx, rx) = mpsc::channel();
        tx.send(RawEvent::Server(StreamFrame::new(
            StreamTag::Data,
            b"X".to_vec(),
        )))
        .unwrap();
        tx.send(loss_frame()).unwrap();
        tx.send(RawEvent::ServerRecvErr).unwrap();
        let mut kept = Vec::new();
        let mut out = RawOutput::new(&mut kept);
        let result = raw_bridge_main_loop(rx, dummy_writer(), &mut out).unwrap();
        assert!(matches!(result, SessionEnd::Desynced(1)));
        assert_eq!(*out.out, b"X");
    }

    /// Records what reaches it and fails the first write or the first flush.
    struct Recorder {
        fail_write: bool,
        fail_flush: bool,
        kept: Vec<u8>,
        flushes: usize,
    }

    impl std::io::Write for Recorder {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if std::mem::take(&mut self.fail_write) {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            self.kept.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.flushes += 1;
            if std::mem::take(&mut self.fail_flush) {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            Ok(())
        }
    }

    /// An output error ends the session with that error, and the reset is still written and flushed.
    #[test]
    fn an_output_error_is_returned_and_the_reset_is_still_written() {
        for (fail_write, fail_flush, kept, flushes) in [
            (true, false, END_RESET.to_vec(), 1),
            (false, true, [b"X".as_slice(), END_RESET].concat(), 2),
        ] {
            let (tx, rx) = mpsc::channel();
            tx.send(RawEvent::Server(StreamFrame::new(
                StreamTag::Data,
                b"X".to_vec(),
            )))
            .unwrap();
            let mut recorder = Recorder {
                fail_write,
                fail_flush,
                kept: Vec::new(),
                flushes: 0,
            };
            {
                let mut out = RawOutput::new(&mut recorder);
                let error = raw_bridge_main_loop(rx, dummy_writer(), &mut out)
                    .err()
                    .expect("the output error is returned");
                assert_eq!(
                    error.downcast_ref::<std::io::Error>().unwrap().kind(),
                    std::io::ErrorKind::PermissionDenied
                );
            }
            assert_eq!(recorder.kept, kept);
            assert_eq!(recorder.flushes, flushes);
        }
    }

    /// The reset is written once when the attach finally ends, after any number of resyncs,
    /// and never when nothing reached the terminal. It goes through the boundary that
    /// run_attach_on_port uses, so a boundary made per connection would be caught.
    #[test]
    fn the_reset_is_written_once_when_the_attach_ends() {
        enum Step {
            Session(Result<SessionEnd, ()>),
            ConnectFails,
        }
        let cases: [(bool, Vec<Step>, bool, usize); 5] = [
            // Two losses, then the user detaches.
            (
                true,
                vec![
                    Step::Session(Ok(SessionEnd::Desynced(1))),
                    Step::Session(Ok(SessionEnd::Desynced(2))),
                    Step::Session(Ok(SessionEnd::Exit(AttachExit::Completed))),
                ],
                true,
                1,
            ),
            // Loss, then the re-attach cannot connect.
            (
                true,
                vec![
                    Step::Session(Ok(SessionEnd::Desynced(1))),
                    Step::ConnectFails,
                ],
                false,
                1,
            ),
            // Loss, re-attach, then an output error.
            (
                true,
                vec![
                    Step::Session(Ok(SessionEnd::Desynced(1))),
                    Step::Session(Err(())),
                ],
                false,
                1,
            ),
            // The first connection fails.
            (true, vec![Step::ConnectFails], false, 0),
            // A dump never writes through the raw output.
            (false, vec![Step::ConnectFails], false, 0),
        ];
        for (raw, steps, ok, resets) in cases {
            let mut kept = Vec::new();
            let mut steps = steps.into_iter();
            let result = attach_with_raw_output(&mut kept, raw, &mut None, |_, _, out| match steps
                .next()
                .unwrap()
            {
                Step::ConnectFails => Err(anyhow::anyhow!("connect failed")),
                Step::Session(end) => {
                    out.write_all(b"snapshot").unwrap();
                    end.map_err(|()| anyhow::anyhow!("output error"))
                }
            });
            assert_eq!(result.is_ok(), ok, "raw={raw}");
            assert!(steps.next().is_none());
            let count = kept
                .windows(END_RESET.len())
                .filter(|w| *w == END_RESET)
                .count();
            assert_eq!(count, resets, "raw={raw}");
            if resets > 0 {
                assert!(kept.ends_with(END_RESET));
            }
        }
    }

    #[test]
    fn a_closed_stdout_at_the_end_of_a_session_is_not_an_error() {
        let (tx, rx) = mpsc::channel();
        tx.send(RawEvent::Server(StreamFrame::new(
            StreamTag::Data,
            b"X".to_vec(),
        )))
        .unwrap();
        tx.send(RawEvent::StdinEof).unwrap();
        let mut out = RawOutput::new(FailedOutput {
            kind: std::io::ErrorKind::BrokenPipe,
            fail_flush: false,
        });
        let result = raw_bridge_main_loop(rx, dummy_writer(), &mut out).unwrap();
        assert!(matches!(result, SessionEnd::Exit(AttachExit::Completed)));
        // Dropping `out` tries the reset on the closed stdout without panicking.
    }

    #[test]
    fn closed_stdout_finishes_attach_but_other_output_errors_are_returned() {
        for fail_flush in [false, true] {
            for kind in [
                std::io::ErrorKind::BrokenPipe,
                std::io::ErrorKind::PermissionDenied,
            ] {
                let (tx, rx) = mpsc::channel();
                tx.send(RawEvent::Server(StreamFrame::new(
                    StreamTag::Data,
                    b"hello".to_vec(),
                )))
                .unwrap();
                drop(tx);
                let result = raw_bridge_main_loop(
                    rx,
                    dummy_writer(),
                    &mut FailedOutput { kind, fail_flush },
                );
                if kind == std::io::ErrorKind::BrokenPipe {
                    assert!(matches!(
                        result.unwrap(),
                        SessionEnd::Exit(AttachExit::Completed)
                    ));
                } else {
                    assert_eq!(
                        result
                            .err()
                            .expect("non-BrokenPipe errors must be returned")
                            .downcast_ref::<std::io::Error>()
                            .unwrap()
                            .kind(),
                        kind
                    );
                }
            }
        }
    }

    #[test]
    fn server_recv_err_reports_disconnected() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        tx.send(RawEvent::ServerRecvErr).unwrap();
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Disconnected)));
    }

    #[test]
    fn server_detach_frame_reports_completed() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        tx.send(RawEvent::Server(StreamFrame::new(
            StreamTag::Detach,
            vec![],
        )))
        .unwrap();
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Completed)));
    }

    /// (docs/dev-guide/attach-behavior.md#밀어내기-실패와-누적-손실) 손실 통지를 받은 raw 브리지는 옛 연결에 `Detach` 를 쓰고, 서버가
    /// 소켓을 닫았다는 신호를 기다린 뒤 재attach 를 요청한다. 그 사이의 stdin 은 원격에
    /// 안 간다.
    #[test]
    fn a_loss_notice_detaches_the_old_connection_and_asks_for_a_reattach() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let client = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let (mut server_side, _) = listener.accept().expect("accept");
        let writer = framed_writer(client);

        let (tx, rx) = mpsc::channel::<RawEvent>();
        let loss = serde_json::to_vec(&tasty_ipc::stream::StreamControl::Loss { frames: 4 })
            .expect("serialize");
        tx.send(RawEvent::Server(StreamFrame::new(StreamTag::Control, loss)))
            .unwrap();
        tx.send(RawEvent::Stdin(b"typed while switching".to_vec()))
            .unwrap();
        tx.send(RawEvent::ServerRecvErr).unwrap();
        drop(tx);

        let end = raw_bridge_main_loop(rx, writer.clone(), &mut Vec::<u8>::new()).unwrap();
        assert!(
            matches!(end, SessionEnd::Desynced(4)),
            "재attach 를 요청해야 한다"
        );

        writer.shutdown_write().expect("half close");
        let first = tasty_ipc::stream::read_frame(&mut server_side).expect("a frame");
        assert_eq!(
            first.tag,
            StreamTag::Detach,
            "옛 연결에 Detach 가 먼저 가야 한다"
        );
        assert!(
            tasty_ipc::stream::read_frame(&mut server_side).is_err(),
            "전환 중 stdin 이 옛 연결로 새어 나갔다"
        );
    }

    /// 재attach 창(옛 연결을 놓고 소켓이 닫히길 기다리는 사이)에 stdin 이 닫히면 세션을
    /// 끝낸다. 그 창에서는 슬롯이 아직 이 세션의 sender 를 들고 있어 EOF 전달이 성공하고
    /// latch 가 안 서므로, 여기서 삼키면 다음 세션은 EOF 를 영영 못 받는다.
    #[test]
    fn a_stdin_eof_during_the_resync_window_ends_the_session() {
        let slot: StdinSlot = Arc::new(Mutex::new(None));
        let latch: StdinEofLatch = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<RawEvent>();
        install_sender(&slot, &latch, tx.clone());

        let loss = serde_json::to_vec(&tasty_ipc::stream::StreamControl::Loss { frames: 2 })
            .expect("serialize");
        tx.send(RawEvent::Server(StreamFrame::new(StreamTag::Control, loss)))
            .unwrap();
        route_stdin_eof(&slot, &latch);
        assert!(
            !latch.load(Ordering::Acquire),
            "전제: 창 안의 EOF 는 옛 sender 로 전달돼 latch 에 안 남는다"
        );
        tx.send(RawEvent::ServerRecvErr).unwrap();
        drop(tx);

        let end = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(
            matches!(end, SessionEnd::Exit(AttachExit::Completed)),
            "창 안의 stdin EOF 가 재attach 로 바뀌었다"
        );
    }

    /// 재attach 창에서 누른 detach 키(`Ctrl+\`)도 재attach 가 아니라 종료다.
    #[test]
    fn a_detach_key_during_the_resync_window_ends_the_session() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        let loss = serde_json::to_vec(&tasty_ipc::stream::StreamControl::Loss { frames: 2 })
            .expect("serialize");
        tx.send(RawEvent::Server(StreamFrame::new(StreamTag::Control, loss)))
            .unwrap();
        tx.send(RawEvent::Stdin(b"ab\x1c".to_vec())).unwrap();
        tx.send(RawEvent::ServerRecvErr).unwrap();
        drop(tx);

        let end = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(
            matches!(end, SessionEnd::Exit(AttachExit::Completed)),
            "창 안의 detach 키가 재attach 로 바뀌었다"
        );
    }

    /// 손실 통지와 강제 detach 와 나머지가 서로 섞이지 않는다.
    #[test]
    fn control_frames_are_told_apart() {
        let loss = serde_json::to_vec(&tasty_ipc::stream::StreamControl::Loss { frames: 9 })
            .expect("serialize");
        assert!(matches!(
            super::classify_control(&loss),
            super::ControlSignal::Loss(9)
        ));
        assert!(matches!(
            super::classify_control(br#"{"event":"force_detached"}"#),
            super::ControlSignal::ForceDetached
        ));
        assert!(matches!(
            super::classify_control(br#"{"event":"resize","surface_id":1,"cols":2,"rows":3}"#),
            super::ControlSignal::Other
        ));
        // 값에 같은 문자열이 든 정상 Control은 강제 끊기가 아니다.
        assert!(matches!(
            super::classify_control(
                br#"{"event":"list_dir_result","entries":[{"name":"force_detached.txt"}]}"#
            ),
            super::ControlSignal::Other
        ));
    }

    #[test]
    fn server_force_detached_control_reports_completed() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        let payload = br#"{"event":"force_detached"}"#.to_vec();
        tx.send(RawEvent::Server(StreamFrame::new(
            StreamTag::Control,
            payload,
        )))
        .unwrap();
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Completed)));
    }

    #[test]
    fn stdin_eof_reports_completed() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        tx.send(RawEvent::StdinEof).unwrap();
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Completed)));
    }

    #[test]
    fn stdin_detach_key_reports_completed() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        tx.send(RawEvent::Stdin(vec![b'a', 0x1c, b'b'])).unwrap(); // Ctrl+\ 포함
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Completed)));
    }

    /// 서버 프레임(Data)이 먼저 여러 번 오고, 그 다음 단절되는 순서도 정상 처리되는지
    /// — 재연결 전까지 정상 출력이 이어지다 끊김만 감지하는 실사용 패턴.
    #[test]
    fn data_frames_then_server_recv_err_reports_disconnected() {
        let (tx, rx) = mpsc::channel::<RawEvent>();
        tx.send(RawEvent::Server(StreamFrame::new(
            StreamTag::Data,
            b"hello".to_vec(),
        )))
        .unwrap();
        tx.send(RawEvent::Server(StreamFrame::new(StreamTag::Ping, vec![])))
            .unwrap();
        tx.send(RawEvent::ServerRecvErr).unwrap();
        drop(tx);

        let exit = raw_bridge_main_loop(rx, dummy_writer(), &mut Vec::<u8>::new()).unwrap();
        assert!(matches!(exit, SessionEnd::Exit(AttachExit::Disconnected)));
    }

    // --- 단일 영속 stdin 리더의 슬롯 라우팅 회귀 테스트 ---
    // 실제 stdin 을 못 쓰므로 `route_stdin_chunk`/`route_stdin_eof`/`install_sender`
    // 를 직접 호출해 슬롯 교체·ABA 경쟁·EOF latch 를 검증한다.

    /// 슬롯이 비어있는 동안 들어온 입력은 조용히 버려지고, 이후 sender 설치 후
    /// 들어온 입력은 정상 전달된다 — 세션 전환 사이의 유실 창이 "그 청크만 버림"
    /// 으로 국한되고 리더 자체는 계속 살아있음을 보여준다.
    #[test]
    fn route_stdin_chunk_drops_while_slot_empty_then_delivers_after_install() {
        let slot: StdinSlot = Arc::new(Mutex::new(None));

        route_stdin_chunk(&slot, b"lost during gap"); // slot 이 None — 조용히 버려짐.

        let (tx, rx) = mpsc::channel::<RawEvent>();
        *slot.lock().unwrap() = Some(tx);
        route_stdin_chunk(&slot, b"delivered after reconnect");

        match rx.recv().unwrap() {
            RawEvent::Stdin(data) => assert_eq!(data, b"delivered after reconnect"),
            _ => panic!("expected Stdin event"),
        }
    }

    /// ABA 회귀: 죽은(rx 가 이미 drop 된) sender 로의 송신 실패를 처리하는 동안
    /// `route_stdin_chunk` 가 `slot` 을 절대 쓰지 않으므로, 그 사이 이미 설치된
    /// 새 sender 가 지워지지 않는다.
    #[test]
    fn stale_send_failure_does_not_clobber_freshly_installed_sender() {
        let slot: StdinSlot = Arc::new(Mutex::new(None));
        let (stale_tx, stale_rx) = mpsc::channel::<RawEvent>();
        *slot.lock().unwrap() = Some(stale_tx);
        drop(stale_rx); // 이전 세션 종료 — 이 sender 로의 send 는 이제 Err.

        // 죽은 sender 로의 송신 실패 — slot 을 건드리지 않아야 한다(위 불변식).
        route_stdin_chunk(&slot, b"lost - no live receiver");

        let (fresh_tx, fresh_rx) = mpsc::channel::<RawEvent>();
        *slot.lock().unwrap() = Some(fresh_tx); // 새 세션이 install_sender 로 교체했다고 가정.

        route_stdin_chunk(&slot, b"should reach fresh session");
        match fresh_rx.recv().unwrap() {
            RawEvent::Stdin(data) => assert_eq!(data, b"should reach fresh session"),
            _ => panic!("expected Stdin event"),
        }
    }

    /// stdin EOF 가 슬롯이 `None` 인 동안(세션 전환 사이) 발생해도 latch 에
    /// 기억해뒀다가, 이후 `install_sender` 로 새 sender 가 설치되는 시점에 즉시
    /// `StdinEof` 로 전달된다.
    #[test]
    fn stdin_eof_during_gap_is_latched_and_delivered_on_next_install() {
        let slot: StdinSlot = Arc::new(Mutex::new(None));
        let eof_latch: StdinEofLatch = Arc::new(AtomicBool::new(false));

        route_stdin_eof(&slot, &eof_latch); // slot 이 None 인 동안 EOF 발생.
        assert!(eof_latch.load(Ordering::Acquire));

        let (tx, rx) = mpsc::channel::<RawEvent>();
        install_sender(&slot, &eof_latch, tx); // 새 세션 설치 — latch 된 EOF 를 즉시 전달해야 함.

        assert!(matches!(rx.recv().unwrap(), RawEvent::StdinEof));
        assert!(!eof_latch.load(Ordering::Acquire)); // 전달 후 latch 는 내려간다.
    }

    /// 회귀 방지: `StdinSlot` 이 poison 된 뒤에도 `route_stdin_chunk` 가 패닉하지
    /// 않고 계속 진행해야 한다 — poison 되면 이 함수가 도는 상시 리더 스레드가
    /// 영구 사망해 이후 모든 재연결 세션이 stdin 을 못 받게 되기 때문.
    #[test]
    fn route_stdin_chunk_survives_poisoned_slot() {
        let slot: StdinSlot = Arc::new(Mutex::new(None));
        let poisoned = slot.clone();
        let _ = std::thread::spawn(move || {
            let _g = poisoned.lock().unwrap();
            panic!("simulate poison");
        })
        .join(); // Err 무시 — poison 을 의도적으로 남긴다.

        // 패닉하지 않고 정상 진행되면 통과.
        route_stdin_chunk(&slot, b"after poison");
    }
}
