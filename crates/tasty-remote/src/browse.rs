//! 원격 workspace 목록과 attach 점유 정보를 조회해 합친다. 로컬 포커스·선택 상태는 바꾸지 않는다.
//! CLI와 호스트 워커가 공유하며 SSH 연결·소켓 I/O가 블로킹하므로 이벤트 루프에서 직접 호출하지 않는다.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tasty_ipc::protocol::{JsonRpcRequest, JsonRpcResponse};
use tasty_remote_profiles::{Passkeys, RemoteProfiles};

pub use crate::ssh::SshTarget;
use crate::ssh::{self as ssh, PortMode, SshTunnel};

/// 개별 소켓 읽기·쓰기 timeout. 연결 수립과 부분 입력을 합친 전체 호출 시간의 상한은 아니다.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// 멱등 키가 있는 요청의 답을 받은 쪽이 기다리는 시간. 그 만료의 답이 [`PROBE_TIMEOUT`] 전에 닿게 더 짧다.
const KEYED_ANSWER_MS: u64 = 4_000;

/// 인증된 workspace.overview에서 받은 원격 워크스페이스.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RemoteWorkspace {
    pub id: u32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub pane_count: u32,
    pub busy_count: u32,
    /// workspace.overview에서 workspace 점유가 관측됐는지. 단일 surface 점유는 포함하지 않는다.
    pub attached: bool,
    /// 점유자가 다른 클라이언트의 연결에 자리를 내준다고 밝혔는지. 이전 서버면 거짓이다.
    pub yields: bool,
    /// 점유중이면 lock holder(원격의 `AttachClientId` = u32; 없으면 None).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<u32>,
    /// 원격 쪽에서도 다른 기계의 mirror인 workspace. mirror를 다시 mirror할 수 없어 attach 대상이 아니다.
    pub mirror: bool,
}

impl RemoteWorkspace {
    /// 목록에서 골라 붙을 수 있는지. 점유된 workspace는 점유자가 양보할 때만, 원격에서도 mirror인 것은
    /// 언제나 고를 수 없다.
    pub fn is_selectable(&self) -> bool {
        !self.mirror && (!self.attached || self.yields)
    }
}

/// Resolve a saved attach profile for CLI and GUI requests.
pub fn resolve_connection_spec(name: &str) -> Result<(SshTarget, String, String, Option<String>)> {
    let profiles = RemoteProfiles::load();
    let p = profiles
        .get(name)
        .with_context(|| tasty_i18n::t_fmt("cli.remote_profile.not_found_list_hint", name))?;
    ssh::resolve_attach_target(p, &profiles, &Passkeys::load())
}

/// `127.0.0.1:PORT` / `localhost:PORT` / `[::1]:PORT` 면 PORT 를 돌려준다(loopback 직결).
/// 그 외(원격 호스트/alias)는 None → SSH 터널 경로.
pub fn parse_loopback_port(dest: &str) -> Option<u16> {
    let (host, port_str) = if let Some(rest) = dest.strip_prefix("[::1]:") {
        ("::1", rest)
    } else {
        let (h, p) = dest.rsplit_once(':')?;
        (h, p)
    };
    if !matches!(host, "127.0.0.1" | "localhost" | "::1") {
        return None;
    }
    port_str.parse::<u16>().ok()
}

/// loopback은 직접 연결할 포트, 원격은 포트 발견 후 SSH 터널을 반환한다.
/// 블로킹하므로 호스트는 워커에서 호출한다. 반환한 SshTunnel을 버리면 SSH 자식도 종료한다.
/// attach를 이어갈 호출자는 세션 수명 동안 터널을 보유해야 한다.
pub fn resolve_endpoint(
    target: &SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
) -> Result<(Option<Forwarding>, u16)> {
    if let Some(port) = parse_loopback_port(&target.destination) {
        return Ok((None, port));
    }

    let ssh = ssh::resolve_ssh_path();
    let mode = PortMode::parse(port_mode)?;
    // 검증용 TASTY_SSH_VERIFY가 있으면 accept-new, 없으면 기본 host-key 정책을 사용한다.
    let verify = std::env::var("TASTY_SSH_VERIFY").is_ok();
    let debug = cfg!(debug_assertions);
    let record =
        ssh::discover_remote_record(&ssh, target, remote_tasty, mode, verify, debug, port_file)?;
    let tunnel = SshTunnel::establish(&ssh, target, &record, verify)?;
    let local_port = tunnel.local_port;
    Ok((Some(Forwarding { _tunnel: tunnel }), local_port))
}

/// 조회와 생성에 사용하는 RPC 대상. 터널의 로컬 포트로 로컬 레코드를 찾지 않는다.
#[derive(Clone, Copy)]
pub struct RpcTarget<'a> {
    port: u16,
    token: Option<&'a tasty_ipc::connection_record::ConnectionToken>,
}

impl<'a> RpcTarget<'a> {
    pub fn forwarded(port: u16, tunnel: Option<&'a Forwarding>) -> Self {
        Self::new(port, tunnel.map(|route| route._tunnel.token()))
    }

    pub fn new(
        port: u16,
        token: Option<&'a tasty_ipc::connection_record::ConnectionToken>,
    ) -> Self {
        Self { port, token }
    }
}

impl From<u16> for RpcTarget<'_> {
    fn from(port: u16) -> Self {
        Self::new(port, None)
    }
}

/// 포트에 JSON-RPC 요청 한 번을 보내고 응답 한 줄을 읽는다. EOF·빈 응답은 오류다.
/// 읽기·쓰기 timeout을 설정하지만 연결과 여러 부분 읽기를 합친 절대 기한은 없다.
/// 호스트도 이 함수의 원래 응답을 읽어 상황별 사용자 안내를 만든다.
pub fn probe_method<'a>(
    port: impl Into<RpcTarget<'a>>,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    probe_method_bound(port, method, params, None)
}

pub(crate) fn probe_method_bound<'a>(
    port: impl Into<RpcTarget<'a>>,
    method: &str,
    params: serde_json::Value,
    attempt: Option<&crate::outbound::AttemptToken>,
) -> Result<serde_json::Value> {
    let response = exchange(port, method, params, attempt, None)?;
    if let Some(err) = response.error {
        bail!("IPC 에러 응답 (code={}): {}", err.code, err.message);
    }
    Ok(response.result.unwrap_or(serde_json::Value::Null))
}

/// [`request`] 의 실패.
#[derive(Debug)]
pub enum RequestError {
    /// 상대 Tasty 가 JSON-RPC 오류로 답했다.
    Refused {
        code: i64,
        message: String,
        /// 오류의 구조화된 추가 정보. 요청이 실행됐는지 모른다는 표시(`outcome`)도 여기 온다.
        data: Option<serde_json::Value>,
    },
    /// 답을 받지 못했다(연결 실패, 시간 초과, 읽을 수 없는 응답). 요청이 실행됐는지는 알 수 없다.
    Unanswered(anyhow::Error),
}

/// 포트에 JSON-RPC 요청 한 번을 보낸다. [`probe_method`] 와 같은 교환이고, 오류 응답과 응답 없음을
/// 구분해 돌려준다. `key` 는 같은 요청을 다시 보낼 때 상대가 한 번만 실행하게 하는 멱등 키다.
pub fn request<'a>(
    port: impl Into<RpcTarget<'a>>,
    method: &str,
    params: serde_json::Value,
    key: Option<&str>,
) -> std::result::Result<serde_json::Value, RequestError> {
    let response = exchange(port, method, params, None, key).map_err(RequestError::Unanswered)?;
    match response.error {
        Some(err) => Err(RequestError::Refused {
            code: i64::from(err.code),
            message: err.message,
            data: err.data,
        }),
        None => Ok(response.result.unwrap_or(serde_json::Value::Null)),
    }
}

/// 요청 한 줄을 쓰고 응답 한 줄을 읽는다.
fn exchange<'a>(
    port: impl Into<RpcTarget<'a>>,
    method: &str,
    params: serde_json::Value,
    attempt: Option<&crate::outbound::AttemptToken>,
    key: Option<&str>,
) -> Result<JsonRpcResponse> {
    let target = port.into();
    let port = target.port;
    let stream = TcpStream::connect(("127.0.0.1", port))
        .with_context(|| format!("터널 localport 127.0.0.1:{port} 연결 실패"))?;
    #[cfg(test)]
    crate::attempt_seam::at(crate::attempt_seam::Stage::AfterConnect, &stream);
    // 이 연결과 writer 복제는 이 뒤에 뜨는 자식 프로세스가 물려받지 않게 한다(Windows).
    tasty_utils::socket_inherit::disable_inherit(&stream)?;
    if let Some(attempt) = attempt {
        attempt.register_socket(&stream)?;
        #[cfg(test)]
        crate::attempt_seam::at(crate::attempt_seam::Stage::AfterRegister, &stream);
    }
    // 취소가 등록 소켓을 닫은 뒤의 설정 실패는 취소로 보고한다.
    let retired_or = |error| crate::outbound::retired_or(attempt, error);
    stream
        .set_read_timeout(Some(PROBE_TIMEOUT))
        .map_err(retired_or)?;
    stream
        .set_write_timeout(Some(PROBE_TIMEOUT))
        .map_err(retired_or)?;

    let request = JsonRpcRequest {
        caller_agent_id: None,
        // 키가 있는 요청은 기다리기를 그만두는 때를 함께 알린다. 답하기 전에 연결만 닫으면 받은 쪽은 요청한 쪽이
        // 떠난 것으로 본다.
        response_timeout_ms: key.map(|_| KEYED_ANSWER_MS),
        idempotency_key: key.map(str::to_string),
        jsonrpc: "2.0".to_string(),
        method: method.to_string(),
        params,
        id: Some(serde_json::json!(1)),
        // 세션 토큰은 이 프로세스를 띄운 로컬 Tasty가 발급한 것이라 원격 Tasty는 모른다.
        // 원격 요청에 실으면 `session_token unknown`으로 거절되므로 싣지 않는다.
        session_token: None,
    };

    let mut writer = tasty_utils::socket_inherit::try_clone_uninherited(&stream)?;
    #[cfg(test)]
    crate::attempt_seam::at(crate::attempt_seam::Stage::BeforeRequest, &writer);
    let direct;
    let token = if let Some(token) = target.token {
        token
    } else {
        direct = tasty_ipc::remote_link::direct_port_token(port, None)?;
        &direct
    };
    let mut line = tasty_ipc::local_auth::encode_first(&request, token)?;
    line.push(10);
    writer.write_all(&line).context("IPC 요청 전송 실패")?;
    writer.flush().context("IPC 요청 flush 실패")?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .context("IPC 응답 read 실패 (타임아웃/연결 종료)")?;
    if n == 0 || line.trim().is_empty() {
        return Err(ssh::connection_closed_error(
            "IPC 응답 없음 (EOF) — 원격 서버가 응답하지 않습니다",
        ));
    }

    serde_json::from_str(line.trim()).context("IPC 응답 JSON 파싱 실패")
}

/// 전체 browse: 접속 스펙 resolve → 엔드포인트(터널/loopback) → 목록 조회. **블로킹**
/// (SSH) — 워커 스레드/CLI 프로세스에서 호출한다. 터널은 이 함수 반환 시 Drop(단발).
pub fn browse(
    target: &SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
) -> Result<Vec<RemoteWorkspace>> {
    let mut endpoint = crate::transport::AttachWay::resolve(
        target.clone(),
        remote_tasty,
        port_mode,
        port_file.map(str::to_owned),
    )?
    .deferred();
    list_on(&endpoint.request_client(PROBE_TIMEOUT)?)
}

/// 한 번의 인증된 조회로 목록과 점유 상태를 같은 시점에서 얻는다.
pub fn list_on(client: &tasty_ipc::remote_link::RequestClient) -> Result<Vec<RemoteWorkspace>> {
    let overview = overview_on(client)?;
    Ok(overview
        .workspaces
        .into_iter()
        .map(|ws| RemoteWorkspace {
            id: ws.id,
            name: ws.name,
            subtitle: (!ws.subtitle.is_empty()).then_some(ws.subtitle),
            description: ws.description.filter(|text| !text.is_empty()),
            pane_count: ws.pane_count.unwrap_or_default(),
            busy_count: ws.busy_count as u32,
            attached: ws.ws_holder.is_some(),
            yields: ws.ws_yields,
            holder: ws.ws_holder,
            mirror: ws.mirror,
        })
        .collect())
}

fn overview_on(
    client: &tasty_ipc::remote_link::RequestClient,
) -> Result<tasty_ipc::workspace_overview::WorkspaceOverview> {
    let response = client.call("workspace.overview", serde_json::json!({}), PROBE_TIMEOUT)?;
    Ok(serde_json::from_value(response)?)
}

/// 원격이 게시한 포트와 같은 연결의 인증된 응답을 돌려준다.
pub fn check(
    target: SshTarget,
    remote_tasty: &str,
    port_mode: &str,
    port_file: Option<&str>,
) -> Result<(u16, tasty_ipc::workspace_overview::WorkspaceOverview)> {
    use tasty_i18n::t_args;
    let ssh = ssh::resolve_ssh_path();
    let dest = target.destination.clone();
    let mode = PortMode::parse(port_mode)?;
    // 검증 환경에서만 accept-new를 사용한다. 일반 실행의 SSH 호스트 키 정책은 유지한다.
    let verify = ssh::verification_enabled();
    let debug = cfg!(debug_assertions);

    let record =
        ssh::discover_remote_record(&ssh, &target, remote_tasty, mode, verify, debug, port_file)
            .with_context(|| t_args("cli.remote_check.not_found", &[dest.as_str(), port_mode]))?;
    let remote_port = record.port;

    let tunnel = SshTunnel::establish(&ssh, &target, &record, verify).with_context(|| {
        t_args(
            "cli.remote_check.tunnel_failed",
            &[&remote_port.to_string(), dest.as_str()],
        )
    })?;

    // 리스너 판정은 채널을 열기 직전에 받는다. 터널 준비 확인의 거절은 섞이지 않는다.
    let verdict = tunnel.listener_verdict();
    let info =
        crate::transport::AttachEndpoint::with_token(tunnel.local_port, tunnel.token().clone())
            .request_client(PROBE_TIMEOUT)
            .and_then(|client| overview_on(&client))
            .map_err(|e| {
                // 리스너가 없으면 터널이 연결된 것처럼 읽히는 문장을 쓰지 않는다.
                let key = if verdict.remote_listener_absent(&e) {
                    "cli.remote_check.listener_absent"
                } else {
                    "cli.remote_check.no_ipc_response"
                };
                e.context(t_args(key, &[&remote_port.to_string(), dest.as_str()]))
            })?;

    Ok((remote_port, info))
}

/// 일반 머신 RPC의 포워딩 수명을 갖는다.
pub struct Forwarding {
    _tunnel: SshTunnel,
}

impl Forwarding {
    /// 다음 요청의 리스너 없음 판정. 그 요청을 보내기 직전에 받는다.
    pub(crate) fn listener_verdict(&self) -> ssh::ListenerVerdict {
        self._tunnel.listener_verdict()
    }

    pub(crate) fn remote_port(&self) -> u16 {
        self._tunnel.remote_port
    }
}

#[cfg(test)]
pub(crate) fn probe_home(port: u16) -> tasty_test_support::IsolatedHome {
    use tasty_ipc::connection_record::{InstanceIdentity, PublishedRecord, record_path_for};
    let home = tasty_test_support::IsolatedHome::new();
    let file = tasty_ipc::port_file::port_file_path().unwrap();
    let _record = PublishedRecord::publish(
        InstanceIdentity::issue().unwrap(),
        port,
        &record_path_for(&file),
    )
    .unwrap();
    home
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn loopback_ports_parsed() {
        assert_eq!(parse_loopback_port("127.0.0.1:45123"), Some(45123));
        assert_eq!(parse_loopback_port("localhost:8080"), Some(8080));
        assert_eq!(parse_loopback_port("[::1]:9000"), Some(9000));
    }

    #[test]
    fn non_loopback_is_none() {
        assert_eq!(parse_loopback_port("host"), None);
        assert_eq!(parse_loopback_port("user@host"), None);
        assert_eq!(parse_loopback_port("10.0.0.10:45123"), None);
        assert_eq!(parse_loopback_port("example.com:22"), None);
    }

    #[test]
    fn probe_stale_port_eof_is_error_not_hang() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            drop(sock);
        });
        let _home = probe_home(port);
        let r = probe_method(port, "workspace.list", serde_json::json!({}));
        assert!(r.is_err(), "EOF 는 에러여야 한다: {r:?}");
        h.join().unwrap();
    }

    /// 닫힌 포트는 반납 뒤 다른 프로세스가 가져갈 수 있어 최대 세 포트를 시도한다.
    /// 이 시험은 모든 순간의 포트 부재를 보장하지는 않는다.
    #[test]
    fn probe_connection_refused_is_error() {
        let mut answered = Vec::new();
        for _ in 0..3 {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            match probe_method(port, "workspace.list", serde_json::json!({})) {
                Err(_) => return,
                Ok(v) => answered.push((port, v)),
            }
        }
        panic!("연결 거부는 에러여야 한다 — 세 포트가 전부 응답했다: {answered:?}");
    }

    /// 부모 Tasty의 토큰을 상속한 프로세스에서도 원격 요청에 `session_token`을 싣지 않는다.
    /// 환경변수를 바꾸는 대신 이 시험만 `TASTY_SESSION_TOKEN`을 둔 자식 프로세스로 다시 실행한다.
    #[test]
    fn a_remote_request_does_not_carry_the_inherited_session_token() {
        const CHILD: &str = "TASTY_TEST_INHERITED_TOKEN_CHILD";
        if std::env::var_os(CHILD).is_none() {
            // 자식의 결과 줄이 부모 시험의 출력에 섞이지 않게 캡처하고, 실패할 때만 보여 준다.
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "browse::tests::a_remote_request_does_not_carry_the_inherited_session_token",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .env("TASTY_SESSION_TOKEN", "ab".repeat(32))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "child run failed: {}\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        assert_eq!(
            std::env::var("TASTY_SESSION_TOKEN").unwrap(),
            "ab".repeat(32)
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let h = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(sock.try_clone().unwrap())
                .read_line(&mut request)
                .unwrap();
            sock.write_all(br#"{"jsonrpc":"2.0","result":{},"id":1}"#)
                .unwrap();
            sock.write_all(b"\n").unwrap();
            request
        });
        let _home = probe_home(port);
        probe_method(port, "system.info", serde_json::json!({})).expect("probe");
        let request: serde_json::Value = serde_json::from_str(h.join().unwrap().trim()).unwrap();
        assert!(
            request.get("session_token").is_none(),
            "remote request carried a session token: {request}"
        );
    }
}

#[cfg(all(test, windows))]
#[path = "tests/browse_inherit_tests.rs"]
mod inherit_tests;
