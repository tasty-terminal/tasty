#![forbid(unsafe_code)]

//! 원격 attach의 ssh 위임. 터널·포트 발견·취소·재시도 간격·리스너 판정은 tasty-net-ssh가 하고,
//! 이 크레이트는 tasty 쪽 몫만 남긴다: 프로필에서 연결 대상을 만드는 함수, 발견 설정의 tasty 관례
//! (원격 `tasty port`, `.tasty`/`.tasty-debug`, `tasty.port`), 실패 문구 번역, spawn 훅 주입,
//! 대화형 `tasty tool ssh`.
//!
//! # 공개 계약
//!
//! `#[doc(hidden)]` 항목은 CLI 커맨드 구현 전용이다. 새 소비자를 추가하려면
//! 먼저 해당 API의 계약을 문서화한다.
//!
//! | 항목 | 소비자 |
//! |------|--------|
//! | [`SshTarget`] · [`PortMode`] · [`Backoff`] (tasty-net-ssh 다시 내보냄) | 본체 · CLI |
//! | [`SshTunnel`] · [`SshCancel`] ([`SshCancelScope`] 는 그 반환형) | 본체 · CLI |
//! | [`resolve_ssh_path`] · [`resolve_attach_target`] · [`discover_remote_record`] · [`launcher`] | 본체 · CLI |
//! | [`target_from_remote_profile`] · [`target_from_attach_inline`] | 본체 · CLI |
//! | [`detect_and_persist`] · [`tunnel_drop_totals`] | 본체 |
//! | [`SSH_CONNECT_TIMEOUT`] · [`PORT_DISCOVERY_STEP_TIMEOUT`] · [`PORT_DISCOVERY_TOTAL_TIMEOUT`] | 소비자가 진행 표시·문구를 같은 값에 맞추도록 노출(`docs/dev-guide/attach-behavior.md#ssh-터널-원격-client-공통`) |
//! | [`PortDiscoveryError`] · [`PortDiscoveryFailureKind`] | 실패 원인으로 분기하려는 소비자. `Display`는 번역 문구다 |
//! | [`PORT_COMMAND_EXITED_INSTANCE_CODE`] | `tasty port`(CLI)와 원격 포트 발견이 공유하는 종료 코드 |
//! | [`RemoteListenerAbsent`] · [`connection_closed_error`] · [`is_dropped_connection`] | 터널 너머 IPC 실패를 분류하는 본체 · CLI · tasty-remote |
//! | [`ListenerVerdict`] | 채널을 열기 직전에 [`SshTunnel::listener_verdict`]로 받아 그 채널의 실패를 분류하는 본체 · CLI · tasty-remote |

/// 검증 장비에서만 새 호스트 키를 허용하는 opt-in 설정.
pub fn verification_enabled() -> bool {
    std::env::var("TASTY_SSH_VERIFY").is_ok()
}

mod listener;
mod tunnel;
pub use listener::{
    ListenerVerdict, RemoteListenerAbsent, connection_closed_error, is_dropped_connection,
};
/// 라이브러리 handshake가 리스너 없음으로 판정한 근거(번역 안 된 영어 문구). 사용자 문구는
/// [`RemoteListenerAbsent`]로 바꿔 쓴다([`listener_absent_port`]).
pub use tasty_net_ssh::RemoteListenerAbsent as LibraryListenerAbsent;
pub use tasty_net_ssh::{
    Backoff, PORT_COMMAND_EXITED_INSTANCE_CODE, PORT_DISCOVERY_STEP_TIMEOUT,
    PORT_DISCOVERY_TOTAL_TIMEOUT, PortDiscoveryFailureKind, PortMode, SSH_CONNECT_TIMEOUT,
    SshCancel, SshCancelScope, SshTarget, resolve_ssh_path, tunnel_drop_totals,
};
pub use tunnel::SshTunnel;

use std::path::Path;
use std::process::Command;

use anyhow::{Result, bail};
use tasty_net_ssh::{PortDiscoveryConfig, SpawnHook, SshLauncher};
use tasty_remote_profiles::{Passkeys, RemoteProfile, RemoteProfiles, shell_to_port_mode};

/// `ssh`를 띄우는 설정. 터널과 포트 발견의 자식은 모두 호스트 수명에 묶는다
/// (호스트가 SIGTERM 등으로 끝나도 고아로 남지 않는다). `verify`면 `StrictHostKeyChecking=accept-new`.
pub fn launcher(ssh: &Path, verify: bool) -> SshLauncher {
    SshLauncher::new(ssh)
        .with_verify(verify)
        .with_spawn_hook(SpawnHook::new(tasty_reaper::spawn_bound_to_host))
}

/// 프로필 passkey 참조를 identity 파일 경로로 푼다.
fn passkey_identity(p: &RemoteProfile, passkeys: &Passkeys) -> Result<Option<String>> {
    match &p.passkey_ref {
        Some(name) => Ok(Some(
            passkeys
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("passkey '{name}' 을 찾을 수 없습니다"))?
                .path
                .clone(),
        )),
        None => Ok(None),
    }
}

/// ssh 프로필의 접속 정보와 passkey 파일 경로로 연결 대상을 만든다.
/// 다른 kind나 존재하지 않는 passkey 참조는 거절한다.
pub fn target_from_remote_profile(p: &RemoteProfile, passkeys: &Passkeys) -> Result<SshTarget> {
    let v = p.as_ssh().ok_or_else(|| {
        anyhow::anyhow!("attach 는 ssh kind 프로필만 지원합니다 (kind='{}')", p.kind)
    })?;
    Ok(SshTarget {
        destination: v.ssh_destination(),
        ssh_port: v.port(),
        identity_file: passkey_identity(p, passkeys)?,
        extra_options: v.extra_options(),
        memory_keys: Vec::new(),
    })
}

/// ssh_ref가 없는 tasty-attach 프로필 자체의 접속 정보와 passkey 경로를 사용한다.
pub fn target_from_attach_inline(p: &RemoteProfile, passkeys: &Passkeys) -> Result<SshTarget> {
    let v = p.as_attach().ok_or_else(|| {
        anyhow::anyhow!(
            "인라인 attach 대상이 tasty-attach kind 가 아닙니다 (kind='{}')",
            p.kind
        )
    })?;
    Ok(SshTarget {
        destination: v.ssh_destination(),
        ssh_port: v.port(),
        identity_file: passkey_identity(p, passkeys)?,
        extra_options: v.extra_options(),
        memory_keys: Vec::new(),
    })
}

/// tasty-attach 프로필에서 `(SshTarget, remote_tasty, port_mode, port_file)`을 구한다.
/// ssh_ref가 있으면 전달받은 profiles에서 참조를 찾고, 없으면 인라인 필드를 쓴다.
/// 참조 누락과 유효 SSH 소스의 detect_failed는 오류다. 이 함수가 파일을 다시 읽지는 않는다.
/// attach 전용 remote_tasty/port_mode/port_file은 tasty-attach 프로필에서 가져온다.
pub fn resolve_attach_target(
    p: &RemoteProfile,
    profiles: &RemoteProfiles,
    passkeys: &Passkeys,
) -> Result<(SshTarget, String, String, Option<String>)> {
    let v = p.as_attach().ok_or_else(|| {
        anyhow::anyhow!(
            "attach 는 tasty-attach kind 프로필만 지원합니다 (kind='{}'). tasty tool remote-profile add-attach --name <name> --ssh-ref {}",
            p.kind, p.name
        )
    })?;

    // 유효 ssh 소스에서 (SshTarget, 비활성, 셸) 을 얻는다. 셸은 port_mode 도출용
    // (detect-split: 셸 감지는 ssh 레이어, port_mode 도출은 attach 레이어 —
    // `docs/features/remote-profiles/index.md#데이터-모델`).
    let (target, disabled, shell) = match v.ssh_ref() {
        Some(ref_name) => {
            let ssh_profile = profiles.get(ref_name).ok_or_else(|| {
                anyhow::anyhow!(
                    "attach 프로필 '{}' 이 참조하는 ssh 프로필 '{ref_name}' 을 찾을 수 없습니다",
                    p.name
                )
            })?;
            let sv = ssh_profile.as_ssh().ok_or_else(|| {
                anyhow::anyhow!(
                    "attach 프로필 '{}' 의 ssh_ref '{ref_name}' 은 ssh kind 가 아닙니다 (kind='{}')",
                    p.name,
                    ssh_profile.kind
                )
            })?;
            let disabled = sv.is_disabled();
            let shell = sv.shell().to_string();
            (
                target_from_remote_profile(ssh_profile, passkeys)?,
                disabled,
                shell,
            )
        }
        None => (
            target_from_attach_inline(p, passkeys)?,
            v.detect_failed(),
            v.shell().to_string(),
        ),
    };
    if disabled {
        bail!(
            "attach 프로필 '{}' 의 ssh 소스가 비활성(셸 감지 실패) — 재감지가 필요합니다",
            p.name
        );
    }
    let remote_tasty = v.remote_tasty().to_string();
    // port_mode 결정: attach 가 명시(auto 이외)했으면 그 값, "auto" 면 ssh 소스의 셸에서
    // 도출(bash→subcommand 등), 셸도 auto/미상이면 "auto"(fallback 체인).
    let explicit = v.port_mode();
    let port_mode = if explicit == "auto" {
        shell_to_port_mode(&shell).unwrap_or("auto").to_string()
    } else {
        explicit.to_string()
    };
    let port_file = v.port_file().map(|s| s.to_string());
    Ok((target, remote_tasty, port_mode, port_file))
}

/// `tasty tool ssh <profile>` — 저장된 ssh 프로필로 대화형 ssh 접속을 띄운다.
///
/// 프로필의 identity/port/user/extra_options 를 조립해 시스템 ssh 를 그대로 spawn 한다
/// (stdio 상속 = 대화형). `command` 가 비어있지 않으면 원격에서 그 명령을 1회 실행한다
/// (`tasty tool ssh host --command hostname`). ssh 종료코드를 그대로 전파한다.
/// **공개 계약 아님** — `tasty-cli` 의 커맨드 구현만 쓴다. 크레이트 밖 소비자가
/// 하나뿐이라 `pub(crate)` 로 못 내릴 뿐이며, 새 소비자가 이걸 쓰기 시작하면
/// 그건 계약 확장이므로 `#[doc(hidden)]` 을 떼고 문서화하는 결정을 먼저 한다.
#[doc(hidden)]
pub fn run_ssh_connect(target: &SshTarget, command: &[String]) -> Result<()> {
    let ssh = resolve_ssh_path();
    let verify = std::env::var("TASTY_SSH_VERIFY").is_ok();
    let mut args: Vec<String> = Vec::new();
    push_common_opts(&mut args, target, verify);
    args.push(target.destination.clone());
    for c in command {
        args.push(c.clone());
    }
    // stdio 는 기본 상속(대화형 셸). 종료코드를 그대로 프로세스 exit 로 전파한다.
    // 이 함수는 항상 콘솔을 가진 CLI 프로세스(`tasty tool ssh`)에서만 호출되므로
    // hide_console 을 걸지 않는다 — 걸면 상속받아야 할 대화형 stdio 콘솔이 사라진다.
    let status = Command::new(&ssh)
        .args(&args)
        .status()
        .map_err(|e| anyhow::anyhow!("ssh spawn 실패({}): {e}", ssh.display()))?;
    if !status.success() {
        if let Some(code) = status.code() {
            std::process::exit(code);
        }
        bail!("ssh 가 시그널로 종료되었습니다");
    }
    Ok(())
}

/// 경로 앞의 `~` / `~/` 를 홈 디렉토리로 확장한다. ssh 를 셸 없이 spawn 하면 셸의
/// 틸드 확장이 일어나지 않으므로 `-i ~/.ssh/id_ed25519` 가 그대로 깨진다.
fn expand_tilde(path: &str) -> String {
    if path == "~" || path.starts_with("~/") || path.starts_with("~\\") {
        let home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .ok();
        if let Some(home) = home {
            let rest = &path[1..]; // 선행 '~' 제거 → "/.ssh/..." or ""
            return format!("{home}{rest}");
        }
    }
    path.to_string()
}

/// 대화형 `tasty tool ssh`의 ssh `-o` 옵션을 인자 벡터에 추가한다. 터널·포트 발견의 옵션은
/// tasty-net-ssh가 만들고, 그 생성 함수는 공개되지 않아 이 한 호출만 tasty가 만든다.
///
/// - `BatchMode=no`: 첫 연결의 host key/passphrase 프롬프트 허용(무암호면 무영향).
/// - `ServerAliveInterval`/`CountMax`: 네트워크 단절 감지(~45s 내 ssh 자가 종료).
/// - `verify` 시 `StrictHostKeyChecking=accept-new`: 자동 검증 한정. `verify`가 거짓이면 host key
///   옵션을 넘기지 않아 사용자 ssh 설정(설정이 없으면 ssh 기본값 `ask`)을 따른다. 참이면 이 값이
///   뒤의 `extra_options`와 `~/.ssh/config`보다 먼저 와서 이긴다.
/// - `ConnectTimeout`: 연결 수립 상한([`SSH_CONNECT_TIMEOUT`]).
///
/// **`ConnectTimeout` 은 사용자 `extra_options` 보다 뒤에 push 한다** — ssh(1) 은 같은 키가
/// 여러 번 오면 **먼저 나온 값**을 쓰므로, 프로필에 `ConnectTimeout=...` 을 직접 넣은
/// 사용자의 값이 이긴다(기본값은 미지정 시에만 적용되는 fallback).
fn push_common_opts(args: &mut Vec<String>, target: &SshTarget, verify: bool) {
    args.push("-o".into());
    args.push("BatchMode=no".into());
    args.push("-o".into());
    args.push("ServerAliveInterval=15".into());
    args.push("-o".into());
    args.push("ServerAliveCountMax=3".into());
    if verify {
        args.push("-o".into());
        args.push("StrictHostKeyChecking=accept-new".into());
    }
    if let Some(p) = target.ssh_port {
        args.push("-p".into());
        args.push(p.to_string());
    }
    // 단계 7 — 프로필 identity_file / extra_options 결선(1회성 경로는 비어 무영향).
    if let Some(identity) = &target.identity_file {
        args.push("-i".into());
        args.push(expand_tilde(identity));
    }
    for opt in &target.extra_options {
        args.push("-o".into());
        args.push(opt.clone());
    }
    // 사용자 지정이 이기도록 마지막에 — 위 doc 주석 참고.
    args.push("-o".into());
    args.push(format!("ConnectTimeout={}", SSH_CONNECT_TIMEOUT.as_secs()));
}

/// 사용자 노출용 문구 키(`lang/{en,ko,ja,zh-Hans}.toml` `[ssh.port_discovery]`). CLI 전용이 아니라
/// GUI(remote_attach 팝업)도 공유하므로 `cli.` prefix 를 쓰지 않는다(`docs/dev-guide/i18n.md` 일반 네이밍 규칙).
fn i18n_key(kind: PortDiscoveryFailureKind) -> &'static str {
    match kind {
        PortDiscoveryFailureKind::SshConnectionFailed => "ssh.port_discovery.connection_failed",
        PortDiscoveryFailureKind::RemoteInstanceNotRunning => {
            "ssh.port_discovery.instance_not_running"
        }
        PortDiscoveryFailureKind::RemoteInstanceExited => "ssh.port_discovery.instance_exited",
        PortDiscoveryFailureKind::PortParseFailed => "ssh.port_discovery.parse_failed",
        PortDiscoveryFailureKind::TimedOut => "ssh.port_discovery.timed_out",
        PortDiscoveryFailureKind::Cancelled => "ssh.port_discovery.cancelled",
    }
}

/// 포트 발견 실패. kind는 사용자 안내와 분기에 쓰고 detail은 tasty-net-ssh가 만든 진단 원문이다
/// (stdout은 싣지 않고 원격 stderr는 토큰 모양을 가리고 자른다). Display는 번역한 kind만 출력한다.
#[derive(Debug)]
pub struct PortDiscoveryError {
    pub kind: PortDiscoveryFailureKind,
    detail: String,
}

impl PortDiscoveryError {
    /// 진단용 원문(로그 전용) — `Display` 에는 포함하지 않는다.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl From<tasty_net_ssh::PortDiscoveryError> for PortDiscoveryError {
    fn from(e: tasty_net_ssh::PortDiscoveryError) -> Self {
        Self {
            kind: e.kind(),
            detail: e.detail().to_string(),
        }
    }
}

impl std::fmt::Display for PortDiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", tasty_i18n::t(i18n_key(self.kind)))
    }
}

impl std::error::Error for PortDiscoveryError {}

/// 원격 숫자 포트 파일 이름. 게시하는 쪽은 `tasty_ipc::port_file::port_file_path`다.
const PORT_FILE_NAME: &str = "tasty.port";

/// 원격 연결 레코드 파일 이름(포트 파일 이름 + `.record-v2`). 게시하는 쪽은
/// `tasty_ipc::connection_record::record_path_for`이고 tasty-cli 시험이 두 값을 맞춘다.
pub const RECORD_FILE_NAME: &str = "tasty.port.record-v2";

/// 레코드를 출력하는 원격 인자(`tasty port --record`). tasty-cli 시험이 선언과 맞춘다.
pub const RECORD_FLAG: &str = "--record";

/// debug/release 빌드에 맞는 원격 데이터 폴더 이름. 포트 파일 이름은 양쪽 모두 `tasty.port`다.
fn remote_tasty_dir(debug: bool) -> &'static str {
    if debug { ".tasty-debug" } else { ".tasty" }
}

/// 숫자 포트 발견의 tasty 관례: subcommand는 `<remote_tasty> port`, 관례 파일은
/// `~/<.tasty|.tasty-debug>/tasty.port`, 명시 경로가 있으면 그 경로만 읽는다.
fn discovery_config(
    remote_tasty: &str,
    debug: bool,
    port_file: Option<&str>,
) -> PortDiscoveryConfig {
    PortDiscoveryConfig {
        remote_program: remote_tasty.to_string(),
        remote_args: vec!["port".to_string()],
        data_dir: remote_tasty_dir(debug).to_string(),
        port_file: PORT_FILE_NAME.to_string(),
        explicit_port_file: port_file.map(str::to_string),
    }
}

/// 연결 레코드 발견의 tasty 관례: subcommand는 `<remote_tasty> port --record`, 관례 파일은
/// `~/<.tasty|.tasty-debug>/tasty.port.record-v2`. 프로필의 명시 `port_file`은 레코드 경로로 본다.
fn record_discovery_config(
    remote_tasty: &str,
    debug: bool,
    port_file: Option<&str>,
) -> PortDiscoveryConfig {
    PortDiscoveryConfig {
        remote_args: vec!["port".to_string(), RECORD_FLAG.to_string()],
        port_file: RECORD_FILE_NAME.to_string(),
        ..discovery_config(remote_tasty, debug, port_file)
    }
}

/// 원격 발견이 찾은 대상. `Record`는 연결 레코드(포트·토큰·인스턴스 ID)를 낸 판, `PortOnly`는
/// 숫자 포트만 낸 판(레코드를 게시하지 않는 옛 판, 또는 명시 경로가 숫자 파일)이다. 토큰은
/// `Debug`에서 가려진다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteEndpoint {
    Record(tasty_net_identity::ConnectionRecord),
    PortOnly(u16),
}

impl RemoteEndpoint {
    pub fn port(&self) -> u16 {
        match self {
            Self::Record(record) => record.port,
            Self::PortOnly(port) => *port,
        }
    }
}

impl From<tasty_net_identity::ParsedRecord> for RemoteEndpoint {
    fn from(parsed: tasty_net_identity::ParsedRecord) -> Self {
        match parsed {
            tasty_net_identity::ParsedRecord::Record(record) => Self::Record(record),
            tasty_net_identity::ParsedRecord::LegacyPort(port) => Self::PortOnly(port),
        }
    }
}

/// 레코드 발견이 실패했을 때 숫자 발견을 한 번 더 할지. 원격 명령이 돌았지만 레코드가 없거나
/// 읽히지 않은 경우만이다(레코드를 게시하지 않는 판). 연결 실패·시간 초과는 같은 대상의 두 번째
/// 시도도 같게 끝나므로 기다림만 늘고, 취소와 끝난 인스턴스는 원격이 이미 답한 결과다.
fn falls_back_to_port(kind: PortDiscoveryFailureKind) -> bool {
    matches!(
        kind,
        PortDiscoveryFailureKind::RemoteInstanceNotRunning
            | PortDiscoveryFailureKind::PortParseFailed
    )
}

/// 원격 Tasty의 연결 레코드를 발견한다. 발견 순서·시간 예산·취소·실패 분류는 tasty-net-ssh가 정한다
/// (Auto는 subcommand → Unix 파일 → Windows 파일, 명시 `port_file`이 있으면 그 경로만). 숫자 포트만
/// 게시하는 판(handshake v1)은 `ConnectError::PeerTooOld{PortOnlyDiscovery}`로 끝난다(다시 걸지 않는다).
/// 블로킹한다.
pub fn discover_remote_record(
    ssh: &Path,
    target: &SshTarget,
    remote_tasty: &str,
    mode: PortMode,
    verify: bool,
    debug: bool,
    port_file: Option<&str>,
) -> Result<tasty_net_identity::ConnectionRecord> {
    match discover_remote_endpoint(ssh, target, remote_tasty, mode, verify, debug, port_file)? {
        RemoteEndpoint::Record(record) => Ok(record),
        RemoteEndpoint::PortOnly(_) => Err(anyhow::Error::new(
            tasty_net_transport::ConnectError::PeerTooOld {
                evidence: tasty_net_transport::TooOldEvidence::PortOnlyDiscovery,
            },
        )),
    }
}

/// attach의 SSH 경로 설정. 프로필에서 푼 연결 대상과 원격 발견의 tasty 관례다.
#[derive(Clone, Debug)]
pub struct AttachRoute {
    pub ssh: std::path::PathBuf,
    pub target: SshTarget,
    pub remote_tasty: String,
    pub mode: PortMode,
    /// `TASTY_SSH_VERIFY` 검증 환경이면 `StrictHostKeyChecking=accept-new`.
    pub verify: bool,
    /// 원격 데이터 폴더를 `.tasty-debug`로 본다.
    pub debug: bool,
    /// 프로필의 명시 레코드 경로. 있으면 그 경로만 읽는다.
    pub port_file: Option<String>,
}

/// attach handshake 중에 SSH 채널이 닫혀 라이브러리가 원격 포트에 리스너가 없다고 판정했으면 그
/// 원격 포트. 오류 사슬의 [`tasty_net_transport::HandshakeError`]를 본다.
pub fn listener_absent_port(error: &anyhow::Error) -> Option<u16> {
    error.chain().find_map(|cause| {
        match cause.downcast_ref::<tasty_net_transport::HandshakeError>() {
            Some(tasty_net_transport::HandshakeError::RemoteListenerAbsent(absent)) => {
                Some(absent.remote_port)
            }
            _ => None,
        }
    })
}

mod offer_key;
pub use offer_key::OfferKey;
pub(crate) fn connect_with_identity(
    route: &AttachRoute,
    cancel: &tasty_net_transport::AttemptCancel,
) -> Result<(tasty_net_transport::Connection, Option<OfferKey>)> {
    let Some((fixed, identity, _snapshot)) = offer_key::pinned_identity(route) else {
        return Ok((connect_attach(route, cancel)?, None));
    };
    Ok((connect_attach(&fixed, cancel)?, Some(identity)))
}

/// SSH로 원격 Tasty의 연결 레코드를 찾고, 포트 발견과 터널의 대상이 같은지 본 뒤 터널을 띄우고 첫
/// 채널을 연다(라이브러리 `SshTransport::connect_with`). 터널은 돌려준 연결의 끝점과 그 위 채널들이
/// 쥐며, 마지막 것이 놓이면 라이브러리가 회수한다. 블로킹한다.
///
/// 실패는 그대로 라이브러리 `ConnectError`다. 다만 포트 발견 실패는 번역 문구의 [`PortDiscoveryError`]로
/// 바꾸고, 원격 명령이 돌았는데 레코드가 없으면(명시 경로가 없을 때만) 숫자 포트를 한 번 더 찾아 있으면
/// `ConnectError::PeerTooOld{PortOnlyDiscovery}`로 끝낸다(레코드를 게시하지 않는 옛 판, 다시 걸지 않는다).
pub fn connect_attach(
    route: &AttachRoute,
    cancel: &tasty_net_transport::AttemptCancel,
) -> Result<tasty_net_transport::Connection> {
    use tasty_net_transport::{ConnectError, ConnectOptions, SshTransport, Transport};
    let transport = SshTransport::new(
        launcher(&route.ssh, route.verify),
        record_discovery_config(&route.remote_tasty, route.debug, route.port_file.as_deref()),
        route.mode,
    );
    let error = match transport.connect_with(&route.target, cancel, &ConnectOptions::new()) {
        Ok(connection) => return Ok(connection),
        Err(error) => error,
    };
    let ConnectError::Discovery(discovery) = error else {
        return Err(error.into());
    };
    if route.port_file.is_some() || !falls_back_to_port(discovery.kind()) {
        return Err(PortDiscoveryError::from(discovery).into());
    }
    tracing::debug!(kind = ?discovery.kind(), "no connection record; looking up the bare port");
    let _scope = cancel.ssh_cancel().scope();
    match tasty_net_ssh::discover_remote_port(
        &launcher(&route.ssh, route.verify),
        &route.target,
        route.mode,
        &discovery_config(&route.remote_tasty, route.debug, None),
        tasty_net_ssh::decode_port,
    ) {
        Ok(_) => Err(ConnectError::PeerTooOld {
            evidence: tasty_net_transport::TooOldEvidence::PortOnlyDiscovery,
        }
        .into()),
        // browse(`discover_remote_endpoint`)와 같이 마지막 조회의 실패를 돌려준다. 숫자 조회가 인스턴스
        // 종료를 확정했으면 첫 레코드 조회의 미실행·파싱 실패보다 구체적이다.
        Err(port) => Err(PortDiscoveryError::from(port).into()),
    }
}

/// 원격 Tasty의 연결 레코드를 먼저 찾고, 레코드를 게시하지 않는 판이면 숫자 포트를 찾는다.
///
/// 명시 `port_file`이 있으면 그 경로 하나를 레코드 경로로 읽고, 숫자만 있으면 `PortOnly`다(다른
/// 경로로 넘어가지 않는다). 없으면 `tasty port --record`·관례 레코드 파일로 찾고, 원격 명령이 돌았는데
/// 레코드가 없으면 같은 모드로 `tasty port`·`tasty.port`를 한 번 더 본다. 블로킹한다.
pub fn discover_remote_endpoint(
    ssh: &Path,
    target: &SshTarget,
    remote_tasty: &str,
    mode: PortMode,
    verify: bool,
    debug: bool,
    port_file: Option<&str>,
) -> Result<RemoteEndpoint> {
    let launcher = launcher(ssh, verify);
    let record = tasty_net_ssh::discover_remote_port(
        &launcher,
        target,
        mode,
        &record_discovery_config(remote_tasty, debug, port_file),
        tasty_net_identity::ConnectionRecord::parse,
    );
    let error = match record {
        Ok(parsed) => return Ok(parsed.into()),
        Err(error) if port_file.is_some() || !falls_back_to_port(error.kind()) => {
            return Err(PortDiscoveryError::from(error).into());
        }
        Err(error) => error,
    };
    tracing::debug!(kind = ?error.kind(), "no connection record; looking up the bare port");
    tasty_net_ssh::discover_remote_port(
        &launcher,
        target,
        mode,
        &discovery_config(remote_tasty, debug, None),
        tasty_net_ssh::decode_port,
    )
    .map(RemoteEndpoint::PortOnly)
    .map_err(|e| PortDiscoveryError::from(e).into())
}

/// 실제 SSH 프로브의 첫 성공 방식을 반환한다. 블로킹하므로 워커에서 호출한다.
fn detect_port_mode(
    ssh: &Path,
    target: &SshTarget,
    remote_tasty: &str,
    verify: bool,
    debug: bool,
) -> Result<PortMode> {
    tasty_net_ssh::detect_port_mode(
        &launcher(ssh, verify),
        target,
        &discovery_config(remote_tasty, debug, None),
        tasty_net_ssh::decode_port,
    )
    .map_err(|e| PortDiscoveryError::from(e).into())
}

/// CLI에서 ssh 프로필의 detect_failed를 갱신한다.
/// 알려진 명시 셸은 프로브 없이 실패 표시를 지우고 None을 반환한다.
/// auto와 알 수 없는 값은 실제 프로브를 실행해 성공 여부와 결과 모드를 반환한다.
/// 결과 모드는 저장하지 않는다. 블로킹하므로 GUI에서 호출할 때는 워커를 사용한다.
/// 새 소비자를 추가하려면 숨겨진 API를 공개하기 전에 계약을 문서화한다.
#[doc(hidden)]
pub fn apply_shell_to_profile(
    profile: &mut RemoteProfile,
    passkeys: &Passkeys,
) -> Option<Result<PortMode>> {
    let shell = profile
        .as_ssh()
        .map(|v| v.shell().to_string())
        .unwrap_or_else(|| "auto".into());
    if shell_to_port_mode(&shell).is_some() {
        // 명시 셸 = 도달 가능으로 간주(프로브 생략). port_mode 는 attach 레이어가 도출.
        profile.remove_field("detect_failed");
        return None;
    }
    // shell == auto (또는 알 수 없는 값) → 프로브로 도달성 검증.
    let outcome = detect_for_profile(profile, passkeys);
    match &outcome {
        Ok(_) => {
            profile.remove_field("detect_failed");
        }
        Err(_) => profile.set_field("detect_failed", "true"),
    }
    Some(outcome)
}

/// 프로필 접속 정보로 자동감지를 1회 실행한다(셸 무관 — 항상 프로브 체인).
pub fn detect_for_profile(profile: &RemoteProfile, passkeys: &Passkeys) -> Result<PortMode> {
    let ssh = resolve_ssh_path();
    let target = target_from_remote_profile(profile, passkeys)?;
    // 이 ssh 프로필의 remote_tasty가 있으면 사용하고 없으면 tasty를 실행한다.
    let remote_tasty = profile
        .fields
        .get("remote_tasty")
        .and_then(|f| f.as_str())
        .unwrap_or("tasty")
        .to_string();
    let verify = std::env::var("TASTY_SSH_VERIFY").is_ok();
    let debug = cfg!(debug_assertions);
    detect_port_mode(&ssh, &target, &remote_tasty, verify, debug)
}

/// 이름으로 ssh 프로필을 로드→재감지→저장한다(GUI 새로고침/IPC detect 워커 진입점).
///
/// 셸 무관하게 프로브 체인을 돌려 셸 **도달성**을 확인하고, 성공 시 `detect_failed` 해제,
/// 실패 시 `detect_failed=true`(비활성)로 toml 을 갱신한다(detect-split: port_mode 는
/// 저장하지 않는다 — attach 레이어가 도출). 반환 모드는 리포트용. 네트워크 I/O 블록.
pub fn detect_and_persist(name: &str) -> Result<PortMode> {
    let mut profiles = RemoteProfiles::load();
    let passkeys = Passkeys::load();
    let Some(mut p) = profiles.get(name).cloned() else {
        bail!(
            "{}",
            tasty_i18n::t_fmt("cli.remote_profile.not_found", name)
        );
    };
    let result = detect_for_profile(&p, &passkeys);
    match &result {
        Ok(_) => {
            p.remove_field("detect_failed");
        }
        Err(_) => p.set_field("detect_failed", "true"),
    }
    profiles.upsert(p);
    profiles.save()?;
    result
}

#[cfg(all(test, unix))]
pub(crate) fn write_test_script(path: &Path, script: &str) {
    let status = Command::new("sh")
        .args([
            "-c",
            "printf '%s' \"$1\" > \"$2\" && chmod 700 \"$2\"",
            "sh",
        ])
        .arg(script)
        .arg(path)
        .status()
        .expect("sh");
    assert!(
        status.success(),
        "writing {} failed: {status}",
        path.display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_target_parse_keeps_destination() {
        assert_eq!(SshTarget::parse("user@host").destination, "user@host");
        assert_eq!(SshTarget::parse("host").destination, "host");
        assert_eq!(SshTarget::parse("devbox").destination, "devbox");
        assert!(SshTarget::parse("user@host").ssh_port.is_none());
        // 1회성 경로는 identity/extra 가 비어 동작 불변.
        assert!(SshTarget::parse("host").identity_file.is_none());
        assert!(SshTarget::parse("host").extra_options.is_empty());
    }

    #[test]
    fn from_remote_profile_threads_user_port_identity_options() {
        // identity_file 은 이제 passkey_ref → Passkey.path 로 resolve.
        let mut pk = Passkeys::default();
        pk.upsert_path("devbox-key", "~/.ssh/id_ed25519").unwrap();
        let mut p = RemoteProfile::new("devbox", "ssh")
            .with_field("host", "devbox")
            .with_field("user", "maya")
            .with_field("port", "2222")
            .with_field("extra_options", vec!["ServerAliveInterval=30".to_string()]);
        p.passkey_ref = Some("devbox-key".into());
        let t = target_from_remote_profile(&p, &pk).unwrap();
        assert_eq!(t.destination, "maya@devbox");
        assert_eq!(t.ssh_port, Some(2222));
        assert_eq!(t.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(t.extra_options, vec!["ServerAliveInterval=30".to_string()]);
    }

    #[test]
    fn from_remote_profile_dangling_passkey_errors() {
        let pk = Passkeys::default();
        let mut p = RemoteProfile::new("x", "ssh").with_field("host", "h");
        p.passkey_ref = Some("missing".into());
        assert!(target_from_remote_profile(&p, &pk).is_err());
    }

    #[test]
    fn resolve_attach_rejects_ssh_kind_profile() {
        let pk = Passkeys::default();
        let profiles = RemoteProfiles::default();
        // ssh kind 를 attach 대상으로 주면 거부(tasty-attach 만 지원).
        let ssh = RemoteProfile::new("devbox", "ssh").with_field("host", "h");
        assert!(resolve_attach_target(&ssh, &profiles, &pk).is_err());
    }

    #[test]
    fn resolve_attach_inline_uses_own_fields() {
        let pk = Passkeys::default();
        let profiles = RemoteProfiles::default();
        let a = RemoteProfile::new("box-a", "tasty-attach")
            .with_field("host", "h")
            .with_field("port", "2222")
            .with_field("remote_tasty", "/usr/bin/tasty")
            .with_field("port_mode", "file-unix");
        let (t, rt, pm, pf) = resolve_attach_target(&a, &profiles, &pk).unwrap();
        assert_eq!(t.destination, "h");
        assert_eq!(t.ssh_port, Some(2222));
        assert_eq!(rt, "/usr/bin/tasty");
        assert_eq!(pm, "file-unix");
        assert_eq!(pf, None);
    }

    #[test]
    fn resolve_attach_inline_disabled_is_rejected() {
        let pk = Passkeys::default();
        let profiles = RemoteProfiles::default();
        let a = RemoteProfile::new("box-a", "tasty-attach")
            .with_field("host", "h")
            .with_field("detect_failed", "true");
        assert!(resolve_attach_target(&a, &profiles, &pk).is_err());
    }

    #[test]
    fn resolve_attach_ref_follows_referenced_ssh() {
        let pk = Passkeys::default();
        let mut profiles = RemoteProfiles::default();
        profiles.upsert(
            RemoteProfile::new("devbox", "ssh")
                .with_field("host", "gbhost")
                .with_field("port", "10209"),
        );
        let attach = RemoteProfile::new("devbox-a", "tasty-attach")
            .with_field("ssh_ref", "devbox")
            .with_field("port_file", "/data/tasty.port");
        profiles.upsert(attach.clone());

        let (t, _rt, _pm, pf) = resolve_attach_target(&attach, &profiles, &pk).unwrap();
        assert_eq!(t.destination, "gbhost");
        assert_eq!(t.ssh_port, Some(10209));
        assert_eq!(pf.as_deref(), Some("/data/tasty.port"));

        // 라이브 팔로우: 참조 ssh 프로필 port 를 바꾸면 resolve 도 따라간다.
        profiles.upsert(
            RemoteProfile::new("devbox", "ssh")
                .with_field("host", "gbhost")
                .with_field("port", "10210"),
        );
        let (t2, _, _, _) = resolve_attach_target(&attach, &profiles, &pk).unwrap();
        assert_eq!(t2.ssh_port, Some(10210));
    }

    #[test]
    fn resolve_attach_ref_dangling_errors() {
        let pk = Passkeys::default();
        let profiles = RemoteProfiles::default(); // 참조 대상 없음
        let attach =
            RemoteProfile::new("devbox-a", "tasty-attach").with_field("ssh_ref", "missing");
        assert!(resolve_attach_target(&attach, &profiles, &pk).is_err());
    }

    #[test]
    fn resolve_attach_ref_disabled_ssh_is_rejected() {
        let pk = Passkeys::default();
        let mut profiles = RemoteProfiles::default();
        profiles.upsert(
            RemoteProfile::new("devbox", "ssh")
                .with_field("host", "h")
                .with_field("detect_failed", "true"),
        );
        let attach = RemoteProfile::new("devbox-a", "tasty-attach").with_field("ssh_ref", "devbox");
        assert!(resolve_attach_target(&attach, &profiles, &pk).is_err());
    }

    #[test]
    fn push_common_opts_emits_identity_and_extra_options() {
        let mut t = SshTarget::parse("host");
        t.ssh_port = Some(2200);
        t.identity_file = Some("/home/me/.ssh/key".into());
        t.extra_options = vec!["ProxyJump=bastion".into()];
        let mut args: Vec<String> = Vec::new();
        push_common_opts(&mut args, &t, false);
        // -p <port>
        let p = args.iter().position(|a| a == "-p").expect("-p present");
        assert_eq!(args[p + 1], "2200");
        // -i <identity> (절대 경로는 tilde 확장 무영향)
        let i = args.iter().position(|a| a == "-i").expect("-i present");
        assert_eq!(args[i + 1], "/home/me/.ssh/key");
        // -o ProxyJump=bastion
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-o" && w[1] == "ProxyJump=bastion")
        );
    }

    #[test]
    fn push_common_opts_appends_default_connect_timeout() {
        // 연결 수립 상한이 없으면 OS SYN 재시도(리눅스 ~127초)에 맡겨진다 — 기본값 회귀 고정.
        let mut args: Vec<String> = Vec::new();
        push_common_opts(&mut args, &SshTarget::parse("host"), false);
        let expected = format!("ConnectTimeout={}", SSH_CONNECT_TIMEOUT.as_secs());
        assert!(args.windows(2).any(|w| w[0] == "-o" && w[1] == expected));
    }

    #[test]
    fn user_connect_timeout_wins_over_default() {
        // ssh(1) 은 같은 키의 **먼저 나온 값**을 쓴다 — 사용자 extra_options 가 기본값보다
        // 앞에 와야 프로필 지정이 유효하다(느린 회선/다단 ProxyJump 대응).
        let mut t = SshTarget::parse("host");
        t.extra_options = vec!["ConnectTimeout=60".into()];
        let mut args: Vec<String> = Vec::new();
        push_common_opts(&mut args, &t, false);
        let user = args
            .iter()
            .position(|a| a == "ConnectTimeout=60")
            .expect("user ConnectTimeout present");
        let default = args
            .iter()
            .position(|a| a == &format!("ConnectTimeout={}", SSH_CONNECT_TIMEOUT.as_secs()))
            .expect("default ConnectTimeout present");
        assert!(
            user < default,
            "사용자 지정이 기본값보다 앞에 와야 이긴다: {args:?}"
        );
    }

    #[test]
    fn expand_tilde_only_touches_leading_tilde() {
        // 절대 경로는 불변.
        assert_eq!(expand_tilde("/etc/x"), "/etc/x");
        // 중간 ~ 는 불변.
        assert_eq!(expand_tilde("/a/~/b"), "/a/~/b");
    }

    /// 원격 명령별 응답을 정한 가짜 ssh. 받은 명령 줄은 `log`에 한 줄씩 남는다.
    #[cfg(unix)]
    struct FakeRemote {
        ssh: std::path::PathBuf,
        log: std::path::PathBuf,
        /// 스크립트와 로그를 담는 폴더. 스크립트를 쓰기 전에 소유해 쓰기가 실패해도 지운다.
        _dir: OwnedDir,
    }

    /// Drop에서 폴더를 지운다(panic 되감기 포함).
    #[cfg(unix)]
    struct OwnedDir(std::path::PathBuf);

    #[cfg(unix)]
    impl Drop for OwnedDir {
        fn drop(&mut self) {
            if let Err(e) = std::fs::remove_dir_all(&self.0)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("fake remote cleanup failed: {e}");
            }
        }
    }

    /// 원격 명령 하나의 응답: 종료 코드와 stdout.
    #[cfg(unix)]
    #[derive(Clone, Copy)]
    struct Reply(i32, &'static str);

    #[cfg(unix)]
    impl FakeRemote {
        /// 순서: 레코드 subcommand, 숫자 subcommand, 레코드 파일, 숫자 파일, 명시 경로 `/x/explicit`.
        fn new(name: &str, replies: [Reply; 5]) -> Self {
            use std::sync::atomic::AtomicUsize;
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "tasty-ssh-remote-{}-{seq}-{name}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).expect("fake remote folder");
            let dir = OwnedDir(root);
            let base = dir.0.join("ssh");
            let log = base.with_extension("log");
            let arm = |pattern: &str, Reply(rc, out): Reply| {
                format!("  {pattern}) printf '%s' '{out}'; exit {rc};;\n")
            };
            let [record_cmd, port_cmd, record_file, port_file, explicit] = replies;
            let script = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\ncase \"$*\" in\n{}{}{}{}{}  *) echo 45123;;\nesac\n",
                arm("*/x/explicit*", explicit),
                arm("*record-v2*", record_file),
                arm(
                    "*'port --record'|*\"port --record\"|*' port --record'",
                    record_cmd
                ),
                arm("*tasty.port*", port_file),
                arm("*' port'", port_cmd),
                log = log.display(),
            );
            crate::ssh::write_test_script(&base, &script);
            Self {
                ssh: base,
                log,
                _dir: dir,
            }
        }

        fn discover(&self, mode: PortMode, port_file: Option<&str>) -> Result<RemoteEndpoint> {
            discover_remote_endpoint(
                &self.ssh,
                &SshTarget::parse("fake-host"),
                "tasty",
                mode,
                false,
                false,
                port_file,
            )
        }

        fn commands(&self) -> Vec<String> {
            std::fs::read_to_string(&self.log)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    #[cfg(unix)]
    const RECORD_LINE: &str = r#"{"port":45200,"token":"5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e","instance_id":"fake"}"#;

    #[cfg(unix)]
    const NONE: Reply = Reply(1, "");

    /// 레코드를 내는 판은 레코드로 찾고 숫자 발견을 하지 않는다.
    #[cfg(unix)]
    #[test]
    fn a_remote_with_a_record_is_found_by_its_record() {
        let remote = FakeRemote::new(
            "new",
            [Reply(0, RECORD_LINE), Reply(0, "45123"), NONE, NONE, NONE],
        );
        let RemoteEndpoint::Record(record) =
            remote.discover(PortMode::Subcommand, None).expect("record")
        else {
            panic!("expected a record");
        };
        assert_eq!(record.port, 45200);
        assert_eq!(record.instance_id, "fake");
        assert!(
            !format!("{record:?}").contains("5e5e5e5e"),
            "token in the record Debug"
        );
        let commands = remote.commands();
        assert!(commands.iter().any(|c| c.ends_with("port --record")));
        assert!(
            !commands.iter().any(|c| c.ends_with(" port")),
            "{commands:?}"
        );
    }

    /// 레코드를 게시하지 않는 옛 판: subcommand는 모르는 인자로 실패하고 레코드 파일도 없어 숫자
    /// 발견으로 넘어간다. 양성 대조로 숫자 파일만 있는 auto도 같은 포트를 찾는다.
    #[cfg(unix)]
    #[test]
    fn an_old_remote_without_a_record_is_found_by_its_port_only() {
        let remote = FakeRemote::new("old", [Reply(2, ""), Reply(0, "45124"), NONE, NONE, NONE]);
        assert_eq!(
            remote.discover(PortMode::Subcommand, None).expect("port"),
            RemoteEndpoint::PortOnly(45124)
        );
        let files = FakeRemote::new(
            "old-files",
            [Reply(2, ""), Reply(1, ""), NONE, Reply(0, "45125"), NONE],
        );
        assert_eq!(
            files.discover(PortMode::Auto, None).expect("port"),
            RemoteEndpoint::PortOnly(45125)
        );
    }

    /// 숫자 포트만 내는 판은 레코드 발견에서 비호환(`PeerTooOld`)으로 끝난다. 레코드를 내는 판은
    /// 같은 함수로 레코드를 받는다(양성 대조).
    #[cfg(unix)]
    #[test]
    fn a_record_lookup_refuses_a_remote_that_publishes_only_a_port() {
        let old = FakeRemote::new(
            "old-record",
            [Reply(2, ""), Reply(0, "45124"), NONE, NONE, NONE],
        );
        let error = discover_remote_record(
            &old.ssh,
            &SshTarget::parse("fake-host"),
            "tasty",
            PortMode::Subcommand,
            false,
            false,
            None,
        )
        .expect_err("a port-only remote");
        assert!(
            matches!(
                error.downcast_ref::<tasty_net_transport::ConnectError>(),
                Some(tasty_net_transport::ConnectError::PeerTooOld {
                    evidence: tasty_net_transport::TooOldEvidence::PortOnlyDiscovery
                })
            ),
            "{error:#}"
        );
        let new = FakeRemote::new(
            "new-record",
            [Reply(0, RECORD_LINE), NONE, NONE, NONE, NONE],
        );
        let record = discover_remote_record(
            &new.ssh,
            &SshTarget::parse("fake-host"),
            "tasty",
            PortMode::Subcommand,
            false,
            false,
            None,
        )
        .expect("record");
        assert_eq!(record.port, 45200);
    }

    /// 원격이 끝난 인스턴스라고 답하면 레코드 단계에서 끝나고 숫자 발견으로 넘어가지 않는다.
    #[cfg(unix)]
    #[test]
    fn an_exited_remote_instance_stops_before_the_port_lookup() {
        let remote = FakeRemote::new(
            "exited",
            [
                Reply(PORT_COMMAND_EXITED_INSTANCE_CODE, ""),
                Reply(0, "45123"),
                Reply(0, RECORD_LINE),
                Reply(0, "45123"),
                NONE,
            ],
        );
        let err = remote.discover(PortMode::Auto, None).expect_err("exited");
        assert_eq!(
            err.downcast_ref::<PortDiscoveryError>().map(|e| e.kind),
            Some(PortDiscoveryFailureKind::RemoteInstanceExited)
        );
        assert!(!remote.commands().iter().any(|c| c.ends_with(" port")));
    }

    /// Given 레코드가 없어 숫자 포트를 다시 찾는 attach, When 숫자 조회가 인스턴스 종료를 확정하면,
    /// Then attach 도 browse 처럼 그 마지막 실패(인스턴스 종료)를 돌려준다.
    #[cfg(unix)]
    #[test]
    fn an_attach_keeps_the_exit_the_port_lookup_confirmed() {
        let remote = FakeRemote::new(
            "attach-exited",
            [
                Reply(2, ""),
                Reply(PORT_COMMAND_EXITED_INSTANCE_CODE, ""),
                NONE,
                NONE,
                NONE,
            ],
        );
        let route = AttachRoute {
            ssh: remote.ssh.clone(),
            target: SshTarget::parse("fake-host"),
            remote_tasty: "tasty".to_string(),
            mode: PortMode::Subcommand,
            verify: false,
            debug: false,
            port_file: None,
        };
        let Err(err) = connect_attach(&route, &tasty_net_transport::AttemptCancel::new()) else {
            panic!("an exited remote instance connected");
        };
        assert_eq!(
            err.downcast_ref::<PortDiscoveryError>().map(|e| e.kind),
            Some(PortDiscoveryFailureKind::RemoteInstanceExited),
            "{err:#}"
        );
        assert!(
            remote.commands().iter().any(|c| c.ends_with(" port")),
            "the port lookup ran"
        );
    }

    /// SSH 연결 실패는 같은 대상의 숫자 발견으로 다시 시도하지 않는다.
    #[cfg(unix)]
    #[test]
    fn a_connection_failure_is_not_retried_as_a_port_lookup() {
        let remote = FakeRemote::new(
            "down",
            [Reply(255, ""), Reply(0, "45123"), NONE, NONE, NONE],
        );
        let err = remote
            .discover(PortMode::Subcommand, None)
            .expect_err("connection failure");
        assert_eq!(
            err.downcast_ref::<PortDiscoveryError>().map(|e| e.kind),
            Some(PortDiscoveryFailureKind::SshConnectionFailed)
        );
        assert!(!remote.commands().iter().any(|c| c.ends_with(" port")));
    }

    /// 명시 경로는 레코드 경로로 읽는다. 숫자면 `PortOnly`, 없으면 다른 경로로 넘어가지 않는다.
    #[cfg(unix)]
    #[test]
    fn an_explicit_path_is_read_as_the_record_and_alone() {
        let record = FakeRemote::new(
            "explicit-record",
            [NONE, NONE, NONE, NONE, Reply(0, RECORD_LINE)],
        );
        assert!(matches!(
            record.discover(PortMode::Auto, Some("/x/explicit")),
            Ok(RemoteEndpoint::Record(r)) if r.port == 45200
        ));
        let numeric = FakeRemote::new("explicit-port", [NONE, NONE, NONE, NONE, Reply(0, "45126")]);
        assert_eq!(
            numeric
                .discover(PortMode::Auto, Some("/x/explicit"))
                .expect("port"),
            RemoteEndpoint::PortOnly(45126)
        );
        let missing = FakeRemote::new(
            "explicit-missing",
            [
                Reply(0, RECORD_LINE),
                Reply(0, "45123"),
                NONE,
                Reply(0, "45123"),
                NONE,
            ],
        );
        assert!(
            missing
                .discover(PortMode::Auto, Some("/x/explicit"))
                .is_err()
        );
        assert!(
            missing
                .commands()
                .iter()
                .filter(|c| c.contains("fake-host"))
                .all(|c| c.contains("/x/explicit")),
            "{:?}",
            missing.commands()
        );
    }

    #[test]
    fn the_record_config_carries_the_record_names() {
        let config = record_discovery_config("tasty", true, None);
        assert_eq!(config.remote_args, vec!["port", "--record"]);
        assert_eq!(config.port_file, "tasty.port.record-v2");
        assert_eq!(config.data_dir, ".tasty-debug");
        assert_eq!(
            record_discovery_config("tasty", false, Some("/p")).explicit_port_file,
            Some("/p".to_string())
        );
    }

    #[test]
    fn apply_shell_explicit_clears_detect_failed_without_io_or_port_mode() {
        // detect-split: 명시 셸 → 도달 가능으로 간주(감지 미실행, None 반환), detect_failed
        // 해제. port_mode 는 ssh 프로필에 저장하지 않는다(attach 레이어가 도출).
        let pk = Passkeys::default();
        let mut p = RemoteProfile::new("x", "ssh")
            .with_field("host", "h")
            .with_field("shell", "cmd")
            .with_field("detect_failed", "true");
        let ran = apply_shell_to_profile(&mut p, &pk);
        assert!(ran.is_none()); // 감지 미실행.
        assert!(!p.fields.contains_key("port_mode")); // ssh 는 port_mode 를 갖지 않는다.
        assert!(!p.as_ssh().unwrap().is_disabled()); // detect_failed 해제됨.
    }

    #[test]
    fn resolve_attach_port_mode_derived_from_ref_shell() {
        // attach port_mode=auto(기본) + 참조 ssh 셸=cmd → file-windows 로 도출.
        let pk = Passkeys::default();
        let mut profiles = RemoteProfiles::default();
        profiles.upsert(
            RemoteProfile::new("box", "ssh")
                .with_field("host", "h")
                .with_field("shell", "cmd"),
        );
        let attach = RemoteProfile::new("box-a", "tasty-attach").with_field("ssh_ref", "box");
        let (_t, _rt, pm, _pf) = resolve_attach_target(&attach, &profiles, &pk).unwrap();
        assert_eq!(pm, "file-windows");
    }

    #[test]
    fn resolve_attach_explicit_port_mode_wins_over_shell() {
        // attach 가 port_mode 를 명시하면 셸 도출을 무시하고 그 값을 쓴다.
        let pk = Passkeys::default();
        let mut profiles = RemoteProfiles::default();
        profiles.upsert(
            RemoteProfile::new("box", "ssh")
                .with_field("host", "h")
                .with_field("shell", "cmd"),
        );
        let attach = RemoteProfile::new("box-a", "tasty-attach")
            .with_field("ssh_ref", "box")
            .with_field("port_mode", "subcommand");
        let (_t, _rt, pm, _pf) = resolve_attach_target(&attach, &profiles, &pk).unwrap();
        assert_eq!(pm, "subcommand");
    }

    #[test]
    fn resolve_attach_inline_auto_shell_stays_auto() {
        // 인라인 + 셸 미지정(auto) + port_mode auto → auto(fallback 체인) 유지.
        let pk = Passkeys::default();
        let profiles = RemoteProfiles::default();
        let attach = RemoteProfile::new("box-a", "tasty-attach").with_field("host", "h");
        let (_t, _rt, pm, _pf) = resolve_attach_target(&attach, &profiles, &pk).unwrap();
        assert_eq!(pm, "auto");
    }

    #[test]
    fn the_launcher_binds_children_to_the_host() {
        let launcher = launcher(Path::new("ssh"), true);
        assert!(!launcher.spawn_hook().is_default());
        assert!(launcher.verifies_host_keys());
        assert!(!super::launcher(Path::new("ssh"), false).verifies_host_keys());
    }

    #[test]
    fn the_discovery_config_carries_the_tasty_conventions() {
        let release = discovery_config("/opt/tasty", false, None);
        assert_eq!(release.remote_program, "/opt/tasty");
        assert_eq!(release.remote_args, ["port"]);
        assert_eq!(release.data_dir, ".tasty");
        assert_eq!(release.port_file, "tasty.port");
        assert_eq!(release.explicit_port_file, None);
        let debug = discovery_config("tasty", true, Some("/srv/tasty.port"));
        assert_eq!(debug.data_dir, ".tasty-debug");
        assert_eq!(debug.explicit_port_file.as_deref(), Some("/srv/tasty.port"));
    }

    #[test]
    fn the_failure_display_is_translated_and_hides_the_detail() {
        let err = PortDiscoveryError {
            kind: PortDiscoveryFailureKind::TimedOut,
            detail: "ssh(/usr/bin/ssh): killed after 20 s".into(),
        };
        assert_eq!(
            err.to_string(),
            tasty_i18n::t("ssh.port_discovery.timed_out")
        );
        assert!(!err.to_string().contains("/usr/bin/ssh"));
        assert!(err.detail().contains("/usr/bin/ssh"));
    }
}
