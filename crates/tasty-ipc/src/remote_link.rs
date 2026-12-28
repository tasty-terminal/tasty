//! handshake v2(`tasty-net-transport`) 위의 원격 attach 링크.
//!
//! 거는 쪽과 받는 쪽이 같이 쓰는 것을 모은다: 기기 키, 링크 시간 제한, attach 대상 `ext`,
//! 터널 로컬 포트(또는 직접 포트)에 거는 끝점, 거절 분류. 받는 쪽 도메인 검사(점유·StreamHub
//! 등록)는 호스트 본체가 [`DomainPolicy`]로 구현한다.
//!
//! 토큰은 끝점과 handshake 메시지에만 실린다. 이 모듈의 오류·로그에는 싣지 않는다. 라이브러리
//! 오류도 상대 글에서 토큰을 가린다.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tasty_utils::local_path::LocalPathExt as _;

pub use tasty_net_frame::ReadFailure;
pub use tasty_net_identity::{DeviceKey, IdentityError};
pub use tasty_net_transport::{
    AcceptConfig, Accepted, AttachRequest, AttemptCancel, BulkChannel, BulkRequest, ChannelReader,
    ChannelWriter, ConnectError, Connection, DialAuth, DialConfig, DomainAccept, DomainPolicy,
    DomainReject, EndReason, Endpoint, EndpointHandle, Finish, HandshakeError, Holder, Link,
    LinkCloser, LinkTimeouts, PROTO, PeerInfo, RawChannel, ReadError, RejectReason, RequestClient,
    RequestError, RequestHandler, RequestServer, RoleProposal, STREAM_OPEN_METHOD, ServeError,
    TooOldEvidence, accept_handshake, dial_handshake, dial_request, domain_code,
};
pub use tasty_net_transport::{
    ChannelConfig, HeartbeatPolicy, LEGACY_PROTOCOL_ERROR, MAX_HANDSHAKE_LINE, read_first_line,
};

use crate::connection_record::ConnectionToken;

/// 받는 쪽 도메인 거절 코드: attach 대상이 둘 이상이다.
pub const CONFLICTING_TARGETS: &str = "conflicting_targets";
/// 받는 쪽 도메인 거절 코드: attach 대상이 없거나 읽히지 않는다.
pub const NO_TARGET: &str = "no_target";
/// 받는 쪽 도메인 거절 코드: bulk의 workspace가 부모 attach의 workspace가 아니다.
pub const BULK_OUTSIDE_PARENT: &str = "bulk_outside_parent";
/// 받는 쪽 도메인 거절 코드: 요청 채널을 받지 않는다. 값은 다른 client가 의존하는 계약이라
/// `tasty-attach-protocol`이 정한다.
pub use tasty_attach_protocol::REQUEST_UNSUPPORTED;
pub use tasty_attach_protocol::{AttachOptions, ResumeClaim, parse_instance_id};

/// 요청 채널을 받는다는 handshake capability 이름(`tasty-network/docs/design/handshake.md` "capability").
/// 받는 쪽이 challenge에 싣는다. 거는 쪽은 상대의 caps에서 이 이름을 보고 요청 채널을 연다.
pub const NET_REQUEST_CAPABILITY: &str = "net.request";

/// 터널 로컬 포트·직접 포트에 TCP로 붙는 제한. 라이브러리 SSH transport의 기본값과 같다.
pub const LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// 이 기기의 키. 데이터 루트(`tasty_home()`)의 `device_key`를 읽거나 처음이면 만든다. 한 프로세스
/// 안에서는 처음 결과를 그대로 쓴다. 읽지 못하면 원격 attach를 걸지도 받지도 않는다.
pub fn device_key() -> Result<DeviceKey, DeviceKeyError> {
    static KEY: OnceLock<Result<DeviceKey, DeviceKeyError>> = OnceLock::new();
    KEY.get_or_init(|| {
        // 시험 빌드는 어느 스레드가 먼저 불러도 실제 데이터 루트에 키를 만들지 않는다.
        #[cfg(any(test, feature = "test-support"))]
        return device_key_in(&test_key_dir(std::env::var_os("TASTY_HOME")));
        #[cfg(not(any(test, feature = "test-support")))]
        {
            let home = tasty_utils::path::tasty_home().ok_or(DeviceKeyError::NoHome)?;
            device_key_in(&home)
        }
    })
    .clone()
}

/// 시험 빌드가 기기 키를 두는 폴더. `TASTY_HOME`을 따로 받은 인스턴스는 그 폴더의 키를 써서,
/// 인스턴스마다 기기 ID가 다르고 한 인스턴스의 거는 쪽 ID와 받는 쪽 ID가 같다. `TASTY_HOME`이
/// 없으면 임시 폴더의 키 하나를 쓴다. 그 키는 실행마다 같아도 되고, 동시에 처음 만들 때는
/// 라이브러리가 먼저 게시한 키를 함께 읽는다(load_or_create).
#[cfg(any(test, feature = "test-support"))]
fn test_key_dir(home: Option<std::ffi::OsString>) -> std::path::PathBuf {
    // 데이터 루트(`tasty_home()`)가 환경변수를 읽는 규칙과 같다: 앞뒤 공백을 떼고 실행 폴더 기준으로 푼다.
    home.as_deref()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::trim)
        .filter(|home| !home.is_empty())
        .and_then(|home| tasty_utils::path_resolve::resolve_os_path(home).ok())
        .unwrap_or_else(|| std::env::temp_dir().join_local("tasty-test-device-key"))
}

/// `dir`의 기기 키. [`device_key`]가 데이터 루트로 부르고, 시험은 임시 폴더로 부른다.
pub fn device_key_in(dir: &Path) -> Result<DeviceKey, DeviceKeyError> {
    DeviceKey::load_or_create(dir).map_err(|error| DeviceKeyError::Identity(error.to_string()))
}

/// 기기 키를 쓸 수 없는 이유. 문구에는 경로와 원인 종류만 있다(키 내용은 없다).
#[derive(Clone, Debug, thiserror::Error)]
pub enum DeviceKeyError {
    #[error("the data root is unknown")]
    NoHome,
    #[error("the device key could not be used: {0}")]
    Identity(String),
}

/// 읽기·쓰기 제한이 `timeout`인 링크 시간 제한. 설정 `heartbeat_timeout_secs`를 양 끝에 같이 쓴다.
/// Ping 간격과 handshake 제한은 라이브러리 기본값이다.
pub fn link_timeouts(timeout: Duration) -> LinkTimeouts {
    LinkTimeouts::new()
        .with_read_timeout(timeout)
        .with_write_timeout(timeout)
}

/// 이 프로세스가 거는 쪽일 때의 설정. 인스턴스 ID는 `system.info`와 같은 값이다.
pub fn dial_config(key: DeviceKey, timeout: Duration) -> DialConfig {
    DialConfig::new(key, crate::instance::instance_id())
        .unwrap_or_else(|_| unreachable!("the instance ID is 32 hex digits"))
        .with_timeouts(link_timeouts(timeout))
}

/// 이 프로세스가 받는 쪽일 때의 설정. `token`은 게시한 연결 레코드의 토큰이다. 요청 채널을 받으므로
/// [`NET_REQUEST_CAPABILITY`]를 광고한다.
pub fn accept_config(
    key: DeviceKey,
    token: ConnectionToken,
    domain: Arc<dyn DomainPolicy>,
) -> AcceptConfig {
    AcceptConfig::new(key, crate::instance::instance_id(), Some(token), domain)
        .unwrap_or_else(|_| unreachable!("the instance ID is 32 hex digits"))
        .with_caps(vec![NET_REQUEST_CAPABILITY.to_string()])
        .unwrap_or_else(|_| unreachable!("the capability name follows the name rule"))
}

/// attach 링크가 붙을 대상. handshake 메시지 1의 `ext` JSON으로 간다. 셋 중 하나만 싣는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachTarget {
    /// surface 하나(`target`).
    Surface(u32),
    /// workspace 전체(`target_workspace`).
    Workspace(u32),
    /// 대상 없이 여는 연결(진단용 echo).
    None,
}

impl AttachTarget {
    /// `ext` JSON. 대상이 없으면 `ext`를 싣지 않는다.
    pub fn ext(self) -> Option<String> {
        match self {
            Self::Surface(id) => Some(serde_json::json!({ "target": id }).to_string()),
            Self::Workspace(id) => Some(serde_json::json!({ "target_workspace": id }).to_string()),
            Self::None => None,
        }
    }

    /// 대상과 선택 항목을 함께 실은 `ext` JSON. 선택 항목은 workspace attach에만 싣는다.
    pub fn ext_with(self, options: &AttachOptions) -> Option<String> {
        let Self::Workspace(id) = self else {
            return self.ext();
        };
        let mut ext = serde_json::Map::new();
        ext.insert("target_workspace".into(), id.into());
        options.write_into(&mut ext);
        Some(serde_json::Value::Object(ext).to_string())
    }

    /// 받은 `ext`를 읽는다. 대상 키가 둘 이상이면 값과 상관없이 [`CONFLICTING_TARGETS`]로, 읽히지 않는
    /// JSON이나 u32가 아닌 대상 값이면 [`NO_TARGET`]으로 거절한다. 대상은 키가 있는지로 센다. 값이 틀린
    /// 키를 없는 것으로 치면 다른 쪽 대상의 attach를 받게 되기 때문이다. `bulk_workspace`는 attach에서
    /// 받지 않는다(bulk는 부모 링크로 연다).
    pub fn parse(ext: Option<&str>) -> Result<Self, DomainReject> {
        let Some(ext) = ext else {
            return Ok(Self::None);
        };
        let value: serde_json::Value =
            serde_json::from_str(ext).map_err(|_| DomainReject::new(NO_TARGET))?;
        let surface = value.get("target");
        let workspace = value.get("target_workspace");
        let bulk = value.get("bulk_workspace").is_some();
        let id = |value: &serde_json::Value| {
            value
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
                .ok_or_else(|| DomainReject::new(NO_TARGET))
        };
        match (surface, workspace, bulk) {
            (_, _, true) | (Some(_), Some(_), _) => Err(DomainReject::new(CONFLICTING_TARGETS)),
            (Some(value), None, false) => id(value).map(Self::Surface),
            (None, Some(value), false) => id(value).map(Self::Workspace),
            (None, None, false) => Ok(Self::None),
        }
    }
}

/// bulk 채널이 가는 곳: workspace와 부모 attach 링크의 연결 번호(부모 ACK의 `client_id`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BulkTarget {
    pub workspace: u32,
    pub parent: u32,
}

/// bulk 채널의 `ext`(`{"bulk_workspace": id, "parent_client": id}`). 받는 쪽은 부모 번호를 부모의
/// grant와 대조한 뒤 업로드 권한의 근거(그 workspace의 holder인지)로 쓴다.
pub fn bulk_ext(target: BulkTarget) -> String {
    serde_json::json!({ "bulk_workspace": target.workspace, "parent_client": target.parent })
        .to_string()
}

/// 받은 bulk `ext`의 workspace와 부모 연결 번호. 둘 중 하나라도 없으면 None이다.
pub fn parse_bulk_ext(ext: Option<&str>) -> Option<BulkTarget> {
    let value: serde_json::Value = serde_json::from_str(ext?).ok()?;
    let id = |key: &str| u32::try_from(value.get(key)?.as_u64()?).ok();
    Some(BulkTarget {
        workspace: id("bulk_workspace")?,
        parent: id("parent_client")?,
    })
}

/// attach 링크의 grant: workspace attach면 그 workspace ID와 이 링크의 연결 번호(각 LE 4바이트),
/// 아니면 비어 있다. bulk 수락이 [`parse_attach_grant`]로 되읽는다.
pub fn attach_grant(target: AttachTarget, client: u32) -> Vec<u8> {
    match target {
        AttachTarget::Workspace(id) => [id.to_le_bytes(), client.to_le_bytes()].concat(),
        AttachTarget::Surface(_) | AttachTarget::None => Vec::new(),
    }
}

/// [`attach_grant`]가 만든 grant의 workspace와 부모 연결 번호. 다른 형태면 None이다.
pub fn parse_attach_grant(grant: &[u8]) -> Option<BulkTarget> {
    let (workspace, parent) = grant.split_first_chunk::<4>()?;
    Some(BulkTarget {
        workspace: u32::from_le_bytes(*workspace),
        parent: u32::from_le_bytes(parent.try_into().ok()?),
    })
}

/// 127.0.0.1의 한 포트(SSH 터널 로컬 포트 또는 이미 포워딩한 포트)에 거는 끝점. 그 포트 뒤
/// 인스턴스의 연결 레코드 토큰으로 증명한다. bulk 채널도 같은 포트로 연다.
struct LoopbackEndpoint {
    addr: SocketAddr,
    token: ConnectionToken,
    connect_timeout: Duration,
}

impl EndpointHandle for LoopbackEndpoint {
    fn connect_more(&self, cancel: &AttemptCancel) -> Result<RawChannel, ConnectError> {
        if cancel.is_cancelled() {
            return Err(ConnectError::Cancelled);
        }
        let stream = TcpStream::connect_timeout(&self.addr, self.connect_timeout)
            .map_err(ConnectError::Io)?;
        #[cfg(all(test, windows))]
        inherit_probe::before(&stream);
        // 이 뒤에 뜨는 자식 프로세스(ssh·플러그인)가 채널 소켓을 물려받지 않게 한다(Windows).
        // RawChannel은 이 핸들 하나를 공유하므로 복제가 따로 없다.
        tasty_utils::socket_inherit::disable_inherit(&stream).map_err(ConnectError::Io)?;
        #[cfg(all(test, windows))]
        inherit_probe::after(&stream);
        RawChannel::from_tcp(stream).map_err(ConnectError::Io)
    }

    fn auth(&self) -> Option<DialAuth> {
        Some(DialAuth::Token(self.token.clone()))
    }
}

/// 시험 전용(Windows): 연결 직후 상속을 일부러 켜고, 끄는 호출 앞뒤의 상속 여부를 기록한다. 끄는
/// 호출이 빠지면 std가 돌려준 기본값과 상관없이 실패한다. 이 스레드에서 무장한 동안만 움직인다.
#[cfg(all(test, windows))]
pub(crate) mod inherit_probe {
    use std::cell::RefCell;
    use std::net::TcpStream;

    thread_local! {
        static SEEN: RefCell<Option<Vec<bool>>> = const { RefCell::new(None) };
    }

    pub(crate) fn arm() {
        SEEN.with(|seen| *seen.borrow_mut() = Some(Vec::new()));
    }

    pub(crate) fn take() -> Vec<bool> {
        SEEN.with(|seen| seen.borrow_mut().take().unwrap_or_default())
    }

    fn record(stream: &TcpStream) {
        let inheritable = tasty_utils::socket_inherit::is_inheritable(stream).expect("handle info");
        SEEN.with(|seen| {
            if let Some(seen) = seen.borrow_mut().as_mut() {
                seen.push(inheritable);
            }
        });
    }

    pub(super) fn before(stream: &TcpStream) {
        if SEEN.with(|seen| seen.borrow().is_some()) {
            tasty_utils::socket_inherit::make_inheritable(stream).expect("make inheritable");
            record(stream);
        }
    }

    pub(super) fn after(stream: &TcpStream) {
        record(stream);
    }
}

/// 127.0.0.1:`port`의 끝점.
pub fn loopback_endpoint(port: u16, token: ConnectionToken, connect_timeout: Duration) -> Endpoint {
    Endpoint::new(Arc::new(LoopbackEndpoint {
        addr: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        token,
        connect_timeout,
    }))
}

/// `path`의 레코드가 `port`의 것인지 본다. 다르면 포트와 레코드가 다른 인스턴스를 가리키므로 거절한다.
/// 직접 포트 attach와 debug 직접 연결이 같은 오류를 낸다.
pub fn ensure_record_port(path: &Path, record_port: u16, port: u16) -> anyhow::Result<()> {
    if record_port != port {
        anyhow::bail!(
            "the connection record at {} is for port {record_port}, not {port}",
            path.display()
        );
    }
    Ok(())
}

/// 직접 포트(이미 포워딩한 포트·loopback 프로필) attach의 토큰. `record_path`가 있으면 그 레코드
/// 파일을, 없으면 같은 사용자의 알려진 데이터 루트들의 레코드를 권한 계약대로 읽어 포트가 `port`인
/// 것을 쓴다. 맞는 레코드가 없으면 오류다(토큰 없이 걸지 않는다).
pub fn direct_port_token(port: u16, record_path: Option<&Path>) -> anyhow::Result<ConnectionToken> {
    use crate::connection_record::{read_record, record_path_for};
    if let Some(path) = record_path {
        let record = read_record(path)?;
        ensure_record_port(path, record.port, port)?;
        return Ok(record.token);
    }
    tasty_utils::path::known_homes()
        .into_iter()
        .filter_map(|home| read_record(&record_path_for(&home.join_local("tasty.port"))).ok())
        .find(|record| record.port == port)
        .map(|record| record.token)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no connection record of this user is for port {port}; give the record path of the Tasty behind it"
            )
        })
}

/// 거절과 실패를 다시 걸지에 따라 나눈 것. GUI와 CLI가 같은 분류를 쓴다. 문구로 바꾸기 전에 나눈다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureClass {
    /// 상대가 이 판과 호환되지 않는다(handshake v1·숫자 포트만 게시). 다시 걸지 않는다.
    Incompatible,
    /// 같은 설정으로 다시 걸어도 결과가 같다(토큰·자기 자신·서명·역할·도메인 거절).
    Permanent,
    /// 다시 걸면 달라질 수 있다(시간 초과·끊김·바쁨·I/O).
    Retryable,
}

/// handshake 오류의 분류.
pub fn classify(error: &HandshakeError) -> FailureClass {
    match error {
        HandshakeError::PeerTooOld { .. }
        | HandshakeError::Connect(ConnectError::PeerTooOld { .. }) => FailureClass::Incompatible,
        HandshakeError::Rejected {
            reason: RejectReason::LegacyProtocol | RejectReason::UnsupportedProtocol,
            ..
        } => FailureClass::Incompatible,
        error if error.is_retryable() => FailureClass::Retryable,
        _ => FailureClass::Permanent,
    }
}

/// attach 링크를 열지 못한 이유. 분류와 라이브러리 오류를 같이 든다. 문구는 라이브러리 영어
/// 문구이며 토큰은 가려져 있다. anyhow 오류로 감싼 뒤에도 `downcast_ref`로 분류를 꺼낸다.
#[derive(Debug)]
pub struct LinkError {
    class: FailureClass,
    error: HandshakeError,
}

impl LinkError {
    /// 원격이 숫자 포트만 게시했다(레코드 없음).
    pub fn port_only() -> Self {
        Self::from(HandshakeError::PeerTooOld {
            evidence: TooOldEvidence::PortOnlyDiscovery,
        })
    }

    pub fn class(&self) -> FailureClass {
        self.class
    }

    pub fn is_incompatible(&self) -> bool {
        self.class == FailureClass::Incompatible
    }

    pub fn is_retryable(&self) -> bool {
        self.class == FailureClass::Retryable
    }

    pub fn handshake_error(&self) -> &HandshakeError {
        &self.error
    }

    /// 받는 쪽 도메인 거절 코드(있으면).
    pub fn domain_code(&self) -> Option<String> {
        match &self.error {
            HandshakeError::Rejected {
                reason: RejectReason::Domain,
                ext: Some(ext),
                ..
            } => domain_code(ext),
            _ => None,
        }
    }
}

impl From<HandshakeError> for LinkError {
    fn from(error: HandshakeError) -> Self {
        Self {
            class: classify(&error),
            error,
        }
    }
}

impl From<ConnectError> for LinkError {
    fn from(error: ConnectError) -> Self {
        Self::from(HandshakeError::Connect(error))
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.error {
            // 상대가 준 영어 문구까지 보여 준다(토큰은 라이브러리가 가렸다).
            HandshakeError::Rejected { reason, error, .. } => {
                write!(f, "the remote Tasty refused the link ({reason}): {error}")
            }
            error => fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for LinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// anyhow 오류 사슬에서 [`LinkError`]를 찾는다.
pub fn link_error(error: &anyhow::Error) -> Option<&LinkError> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<LinkError>())
}

/// anyhow 오류가 비호환 거절인지. tasty-remote::ssh는 숫자 포트만 찾은 발견을
/// `ConnectError::PeerTooOld`로 돌려준다.
pub fn is_incompatible(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(link) = cause.downcast_ref::<LinkError>() {
            link.is_incompatible()
        } else if let Some(handshake) = cause.downcast_ref::<HandshakeError>() {
            classify(handshake) == FailureClass::Incompatible
        } else {
            matches!(
                cause.downcast_ref::<ConnectError>(),
                Some(ConnectError::PeerTooOld { .. })
            )
        }
    })
}

/// anyhow 오류가 다시 걸어도 같은 결과인 거절(비호환 포함)인지. 연결 단계 오류(`ConnectError`)는
/// 라이브러리가 다시 걸 수 없다고 한 것(대상 불일치·자기 자신 등)이 그렇다. 취소는 거절이 아니다.
pub fn is_permanent(error: &anyhow::Error) -> bool {
    is_incompatible(error)
        || link_error(error).is_some_and(|link| link.class() == FailureClass::Permanent)
        || error.chain().any(|cause| {
            cause.downcast_ref::<ConnectError>().is_some_and(|connect| {
                !connect.is_retryable() && !matches!(connect, ConnectError::Cancelled)
            })
        })
}

/// anyhow 오류 사슬에 든 handshake 오류들. [`LinkError`]에 든 것과 맨 것을 함께 본다.
fn handshake_errors(error: &anyhow::Error) -> impl Iterator<Item = &HandshakeError> {
    error.chain().filter_map(|cause| {
        cause
            .downcast_ref::<LinkError>()
            .map(LinkError::handshake_error)
            .or_else(|| cause.downcast_ref::<HandshakeError>())
    })
}

/// anyhow 오류가 상대가 이 인스턴스 자신이라서 끝난 것인지. 거는 쪽이 challenge 뒤 스스로 멈춘 것과
/// 받는 쪽의 `self_attach` 거절을 모두 본다.
pub fn is_self_attach(error: &anyhow::Error) -> bool {
    handshake_errors(error).any(|handshake| {
        matches!(
            handshake,
            HandshakeError::SelfAttach
                | HandshakeError::Connect(ConnectError::SelfAttach)
                | HandshakeError::Rejected {
                    reason: RejectReason::SelfAttach,
                    ..
                }
        )
    }) || error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<ConnectError>(),
            Some(ConnectError::SelfAttach)
        )
    })
}

/// 끝점에 attach 링크를 연다. 성공하면 순서 채널은 아직 링크 안에 있다(`take_ordered`).
pub fn dial_link(
    endpoint: &Endpoint,
    config: &DialConfig,
    target: AttachTarget,
    cancel: &AttemptCancel,
) -> Result<Link, LinkError> {
    let channel = endpoint.connect_more(cancel)?;
    dial_link_on(
        Connection {
            channel,
            endpoint: endpoint.clone(),
        },
        config,
        target,
        &AttachOptions::default(),
        cancel,
    )
}

/// 이미 연 첫 채널(`SshTransport::connect_with`의 결과 등)로 attach 링크를 연다. `options`는 workspace
/// attach의 양보 의사와 직전 연결이다.
pub fn dial_link_on(
    connection: Connection,
    config: &DialConfig,
    target: AttachTarget,
    options: &AttachOptions,
    cancel: &AttemptCancel,
) -> Result<Link, LinkError> {
    let ext = target.ext_with(options);
    Ok(dial_handshake(
        connection,
        config,
        Holder::Dialer,
        ext.as_deref(),
        cancel,
    )?)
}

/// A provider always uses a locally assigned client number. The peer's ACK
/// cannot select a local workspace or overwrite a registered client.
pub struct ProviderLink {
    link: Link,
    target: AttachTarget,
    client: u32,
    options: AttachOptions,
}

impl ProviderLink {
    pub fn peer_device_id(&self) -> String {
        self.link.peer().device_id().to_string()
    }
    pub fn peer_instance_id(&self) -> &str {
        self.link.peer().instance_id()
    }
    pub fn accepted(link: Link) -> Option<Self> {
        if link.peer().local_holds() || link.peer().holder() != Some(Holder::Dialer) {
            return None;
        }
        Some(Self {
            target: AttachTarget::parse(link.ext()).ok()?,
            client: link.client_id()?,
            options: AttachOptions::read(link.ext()),
            link,
        })
    }

    /// Propose a local target. The remote peer must approve before allocation.
    pub fn offer(
        connection: Connection,
        config: &DialConfig,
        target: AttachTarget,
        cancel: &AttemptCancel,
        hub: &crate::stream_hub::StreamHub,
    ) -> Result<Self, HandshakeError> {
        let link = dial_handshake(
            connection,
            config,
            Holder::Acceptor,
            target.ext().as_deref(),
            cancel,
        )?;
        Ok(Self {
            link,
            target,
            client: hub.alloc_id(),
            options: AttachOptions::default(),
        })
    }

    /// 거는 쪽이 밝힌 선택 항목. 이쪽이 제안한 링크는 기본값이다.
    pub fn options(&self) -> &AttachOptions {
        &self.options
    }

    pub fn into_parts(self) -> (Link, AttachTarget, u32) {
        (self.link, self.target, self.client)
    }
}

#[cfg(test)]
#[path = "remote_link/tests.rs"]
mod tests;
