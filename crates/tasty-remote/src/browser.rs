//! Popup browse/create execution. UI owns only a request ID and copied progress values.
use crate::{
    browse::RemoteWorkspace,
    outbound::{AttemptToken, Remote},
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
mod check;
pub use check::CheckedPeer;

/// Browse timeout shared with the host's progress display.
pub const BROWSE_DEADLINE: Duration = Duration::from_secs(20);
/// 만들기 하나를 기다리는 상한. 연결에 쓸 5초와, 늦은 답을 다시 물어 기다리는 시간이다.
const CREATE_DEADLINE: Duration =
    Duration::from_secs(5).saturating_add(crate::create::CREATE_LINK_TIMEOUT);

pub type BrowserId = u64;
pub enum BrowserUpdate {
    Listed(Vec<RemoteWorkspace>),
    Created(u32),
    /// 네트워크 상태를 물은 답. 이 뒤의 생성과 연결은 답한 인스턴스에만 간다.
    Checked(CheckedPeer),
    Failed {
        creating: bool,
        cause: FailureCause,
        message: String,
    },
}
/// 부르는 쪽이 글이 아니라 종류로 가려야 하는 실패.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureCause {
    /// 제한 시간 안에 답이 오지 않았다.
    TimedOut,
    /// 프로필이 조회한 것과 다른 Tasty를 가리킨다.
    TargetChanged,
    Other,
}

impl FailureCause {
    fn of(error: &anyhow::Error) -> Self {
        use crate::ssh::{PortDiscoveryError, PortDiscoveryFailureKind};
        use std::io::ErrorKind;
        use tasty_ipc::remote_link::RequestError;
        for cause in error.chain() {
            if cause.is::<crate::transport::TargetChanged>() {
                return Self::TargetChanged;
            }
            let timed_out = if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                // 읽기 기한이 지난 소켓은 OS에 따라 둘 중 하나로 답한다.
                matches!(io.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
            } else if let Some(request) = cause.downcast_ref::<RequestError>() {
                matches!(request, RequestError::TimedOut)
            } else {
                cause
                    .downcast_ref::<PortDiscoveryError>()
                    .is_some_and(|error| error.kind == PortDiscoveryFailureKind::TimedOut)
            };
            if timed_out {
                return Self::TimedOut;
            }
        }
        Self::Other
    }
}
struct Session {
    attempt: Option<AttemptToken>,
    profile: String,
    instance: Option<String>,
    started: Instant,
    creating: bool,
    /// 마지막 만들기 요청을 보냈는지.
    sending: Arc<SendGate>,
}
/// 만들기 요청을 보내는 worker와 그만두는 쪽 가운데 하나만 통과시킨다.
#[derive(Default)]
struct SendGate(AtomicU8);
impl SendGate {
    const SENT: u8 = 1;
    const WITHDRAWN: u8 = 2;

    fn pass(&self, as_state: u8) -> bool {
        self.0
            .compare_exchange(0, as_state, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}
enum ResultValue {
    Listed {
        instance: String,
        rows: Vec<RemoteWorkspace>,
    },
    Created(u32),
    Checked {
        instance: Option<String>,
        peer: CheckedPeer,
    },
}
struct Failure {
    cause: FailureCause,
    message: String,
}
impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            cause: FailureCause::Other,
            message,
        }
    }
}
struct Outcome {
    id: BrowserId,
    attempt: AttemptToken,
    result: Result<ResultValue, Failure>,
}
pub(crate) struct Browsers {
    sessions: HashMap<BrowserId, Session>,
    tx: mpsc::SyncSender<Outcome>,
    rx: mpsc::Receiver<Outcome>,
}
impl Default for Browsers {
    fn default() -> Self {
        let (tx, rx) = mpsc::sync_channel(64);
        Self {
            sessions: HashMap::new(),
            tx,
            rx,
        }
    }
}
/// 요청 채널을 열고 이전에 조회한 인스턴스인지 확인한 뒤에만 요청한다. `timeout`은 채널의 읽기·쓰기 제한이다.
fn open(
    profile: String,
    instance: Option<String>,
    token: &AttemptToken,
    timeout: Duration,
) -> anyhow::Result<tasty_ipc::remote_link::RequestClient> {
    if !token.is_active() {
        anyhow::bail!("remote browser cancelled");
    }
    crate::transport::AttachEndpoint::profile(profile)
        .expecting_instance(instance)
        .request_with_cancel(timeout, token.link_cancel())
}

fn browser_error_text(error: anyhow::Error, profile: &str) -> String {
    if tasty_ipc::remote_link::is_incompatible(&error) {
        tracing::warn!("remote browser peer runs an incompatible version: {error:#}");
        tasty_i18n::t_fmt("remote.row.reason.incompatible", profile)
    } else if error
        .downcast_ref::<crate::ssh::RemoteListenerAbsent>()
        .is_some()
    {
        format!("{error:#}")
    } else {
        error.to_string()
    }
}

/// 이 앱의 상태 때문에 조회나 생성을 시작하지 못했다. 이유는 로그에 남기고 사용자에게는 표시 언어의 안내를 준다.
fn unavailable(reason: impl std::fmt::Display) -> String {
    tracing::warn!("remote browser operation not started: {reason}");
    tasty_i18n::t("remote_attach.unavailable").to_owned()
}

impl Remote {
    pub fn begin_browser(
        &mut self,
        id: BrowserId,
        profile: String,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        self.open_session(id, profile, wake, |profile, token| {
            open(
                profile.to_owned(),
                None,
                token,
                crate::browse::PROBE_TIMEOUT,
            )
            .and_then(|client| {
                Ok(ResultValue::Listed {
                    instance: client.peer().instance_id().to_owned(),
                    rows: crate::browse::list_on(&client)?,
                })
            })
            .map_err(|error| browser_error_text(error, profile).into())
        })
    }
    /// 프로필의 상대에게 네트워크 역할과 그래프를 묻는다. 결과는 [`BrowserUpdate::Checked`]로 온다.
    pub fn begin_check(
        &mut self,
        id: BrowserId,
        profile: String,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        self.open_session(id, profile, wake, check::ask)
    }
    /// 세션을 새로 만들고 `work`를 worker에서 돌린다. 같은 `id`의 앞 세션은 취소한다.
    fn open_session(
        &mut self,
        id: BrowserId,
        profile: String,
        wake: Arc<dyn Fn() + Send + Sync>,
        work: impl FnOnce(&str, &AttemptToken) -> Result<ResultValue, Failure> + Send + 'static,
    ) -> Result<(), String> {
        self.cancel_browser(id);
        if self.browsers.sessions.len() >= 64 {
            return Err(unavailable("remote browser capacity exhausted"));
        }
        let attempt = self.begin_attempt(None, None).map_err(unavailable)?;
        let cancel = crate::ssh::SshCancel::new();
        attempt.register_ssh(cancel.clone()).map_err(unavailable)?;
        let token = attempt.clone();
        let tx = self.browsers.tx.clone();
        self.browsers.sessions.insert(
            id,
            Session {
                attempt: Some(attempt.clone()),
                profile: profile.clone(),
                started: Instant::now(),
                creating: false,
                instance: None,
                sending: Arc::default(),
            },
        );
        let result = self.spawn_attempt(attempt, move || {
            let _scope = cancel.scope();
            let result = work(&profile, &token);
            crate::outbound::send_attempt_result(
                &tx,
                &token,
                Outcome {
                    id,
                    attempt: token.clone(),
                    result,
                },
            );
            wake();
        });
        if result.is_err() {
            self.cancel_browser(id);
        }
        result.map_err(unavailable)
    }
    /// 원격 workspace 를 만든다. `inherit_cwd` 는 client 가 정한 첫 터미널의 cwd 상속 원본이다.
    /// None 이면 싣지 않고 원격이 자기 포커스와 자기 설정으로 정한다.
    pub fn create_in_browser(
        &mut self,
        id: BrowserId,
        wake: Arc<dyn Fn() + Send + Sync>,
        inherit_cwd: Option<tasty_ipc::stream::InheritCwd>,
    ) -> Result<(), String> {
        let session = self
            .browsers
            .sessions
            .get(&id)
            .ok_or_else(|| unavailable("remote browser not found"))?;
        if session.attempt.is_some() {
            return Err(unavailable("remote browser operation in progress"));
        }
        let instance = session
            .instance
            .clone()
            .ok_or_else(|| unavailable("remote browser has no endpoint"))?;
        let profile = session.profile.clone();
        let attempt = self.begin_attempt(None, None).map_err(unavailable)?;
        let token = attempt.clone();
        let tx = self.browsers.tx.clone();
        let sending = Arc::new(SendGate::default());
        if let Some(session) = self.browsers.sessions.get_mut(&id) {
            session.attempt = Some(attempt.clone());
            session.started = Instant::now();
            session.creating = true;
            session.sending = sending.clone();
        }
        let mut params = serde_json::json!({});
        if let Some(inherit_cwd) = &inherit_cwd {
            params["inherit_cwd"] = serde_json::json!(inherit_cwd);
        }
        let result = self.spawn_attempt(attempt, move || {
            let timeout = crate::create::CREATE_LINK_TIMEOUT;
            let result = open(profile.clone(), Some(instance), &token, timeout)
                .and_then(|client| {
                    // 라이브러리는 handshake가 끝나면 취소 등록을 푼다. 답을 기다리는 동안에도 취소가 채널을 닫게 한다.
                    token.register_closer(client.closer())?;
                    if !token.is_active() || !sending.pass(SendGate::SENT) {
                        anyhow::bail!("remote browser cancelled");
                    }
                    Ok(crate::create::send_create(&client, params)?)
                })
                .map_err(|error| Failure {
                    cause: FailureCause::of(&error),
                    message: browser_error_text(error, &profile),
                })
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(|id| id.as_u64())
                        .and_then(|id| u32::try_from(id).ok())
                        .map(ResultValue::Created)
                        .ok_or_else(|| {
                            tasty_i18n::t("remote_attach.create_failed_generic")
                                .to_owned()
                                .into()
                        })
                });
            crate::outbound::send_attempt_result(
                &tx,
                &token,
                Outcome {
                    id,
                    attempt: token.clone(),
                    result,
                },
            );
            wake();
        });
        if result.is_err()
            && let Some(session) = self.browsers.sessions.get_mut(&id)
        {
            session.attempt = None;
        }
        result.map_err(unavailable)
    }
    /// 만들기 요청을 아직 보내지 않았으면 보내지 않게 하고 조회는 남긴다. 이미 보냈으면 거짓이고, 그 결과는 그대로
    /// 온다.
    pub fn withdraw_creation(&mut self, id: BrowserId) -> bool {
        let Some(session) = self.browsers.sessions.get_mut(&id) else {
            return true;
        };
        if session.attempt.is_some() && !session.sending.pass(SendGate::WITHDRAWN) {
            return false;
        }
        if let Some(attempt) = session.attempt.take() {
            self.cancel_attempt(&attempt);
        }
        true
    }
    /// 시험용: `instance`에서 목록을 받은 조회 `id`를 둔다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn list_browser_for_test(&mut self, id: BrowserId, profile: &str, instance: Option<&str>) {
        self.browsers.sessions.insert(
            id,
            Session {
                attempt: None,
                profile: profile.to_owned(),
                instance: instance.map(str::to_owned),
                started: Instant::now(),
                creating: false,
                sending: Arc::default(),
            },
        );
    }
    /// 조회에 답한 인스턴스. 이어서 하는 요청은 이 인스턴스에만 간다. 조회가 끝나 세션이 없으면 `None`이다.
    pub fn browser_instance(&self, id: BrowserId) -> Option<&str> {
        self.browsers.sessions.get(&id)?.instance.as_deref()
    }
    pub fn cancel_browser(&mut self, id: BrowserId) {
        if let Some(session) = self.browsers.sessions.remove(&id)
            && let Some(attempt) = session.attempt
        {
            self.cancel_attempt(&attempt);
        }
    }
    /// 조회한 인스턴스를 고정해 새 연결이 다른 서버에 붙지 않도록 한다.
    pub fn take_browser_connection(
        &mut self,
        id: BrowserId,
    ) -> Result<crate::transport::AttachEndpoint, String> {
        let endpoint = self.browser_connection(id)?;
        self.browsers.sessions.remove(&id);
        Ok(endpoint)
    }
    /// [`Self::take_browser_connection`]과 같되 세션을 남긴다. 연결이 실패하면 같은 세션으로 다시 만들 수 있다.
    pub fn browser_connection(
        &self,
        id: BrowserId,
    ) -> Result<crate::transport::AttachEndpoint, String> {
        let session = self
            .browsers
            .sessions
            .get(&id)
            .ok_or_else(|| unavailable("remote browser not found"))?;
        if session.attempt.is_some() {
            return Err(unavailable("remote browser operation in progress"));
        }
        let instance = session
            .instance
            .clone()
            .ok_or_else(|| unavailable("remote browser has no endpoint"))?;
        Ok(
            crate::transport::AttachEndpoint::profile(session.profile.clone())
                .expecting_instance(Some(instance)),
        )
    }
    pub fn poll_browsers(&mut self) -> Vec<(BrowserId, BrowserUpdate)> {
        self.reap_attempts();
        let mut updates = Vec::new();
        for _ in 0..64 {
            let Ok(outcome) = self.browsers.rx.try_recv() else {
                break;
            };
            let valid = self
                .browsers
                .sessions
                .get(&outcome.id)
                .and_then(|session| session.attempt.as_ref())
                .is_some_and(|attempt| *attempt == outcome.attempt);
            if !valid {
                continue;
            }
            if self.finish_attempt(&outcome.attempt).is_none() {
                continue;
            }
            let Some(session) = self.browsers.sessions.get_mut(&outcome.id) else {
                continue;
            };
            session.attempt = None;
            let update = match outcome.result {
                Ok(ResultValue::Listed { instance, rows }) => {
                    session.instance = Some(instance);
                    BrowserUpdate::Listed(rows)
                }
                Ok(ResultValue::Created(id)) => BrowserUpdate::Created(id),
                Ok(ResultValue::Checked { instance, peer }) => {
                    session.instance = instance;
                    BrowserUpdate::Checked(peer)
                }
                Err(Failure { cause, message }) => {
                    let creating = session.creating;
                    // 목록을 받지 못한 세션에는 연결할 원격 인스턴스가 없다. 다시 시도는 새 조회로 시작한다.
                    if session.instance.is_none() {
                        self.browsers.sessions.remove(&outcome.id);
                    }
                    BrowserUpdate::Failed {
                        creating,
                        cause,
                        message,
                    }
                }
            };
            updates.push((outcome.id, update));
        }
        let expired: Vec<_> = self
            .browsers
            .sessions
            .iter()
            .filter(|(_, session)| {
                session.attempt.is_some()
                    && session.started.elapsed()
                        >= if session.creating {
                            CREATE_DEADLINE
                        } else {
                            BROWSE_DEADLINE
                        }
            })
            .map(|(id, session)| (*id, session.creating))
            .collect();
        for (id, creating) in expired {
            match self.browsers.sessions.get_mut(&id) {
                Some(session) if session.instance.is_some() => {
                    if let Some(attempt) = session.attempt.take() {
                        self.cancel_attempt(&attempt);
                    }
                }
                _ => self.cancel_browser(id),
            }
            updates.push((
                id,
                BrowserUpdate::Failed {
                    creating,
                    cause: FailureCause::TimedOut,
                    message: tasty_i18n::t(if creating {
                        "remote_attach.create_timeout"
                    } else {
                        "remote_attach.timeout"
                    })
                    .replace(
                        "{secs}",
                        &if creating {
                            CREATE_DEADLINE
                        } else {
                            BROWSE_DEADLINE
                        }
                        .as_secs()
                        .to_string(),
                    ),
                },
            ));
        }
        updates
    }
    pub(crate) fn shutdown_browsers(&mut self) {
        let ids: Vec<_> = self.browsers.sessions.keys().copied().collect();
        for id in ids {
            self.cancel_browser(id);
        }
        while self.browsers.rx.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_browser_attempts_cannot_open_a_channel() {
        let mut remote = Remote::new();
        let token = remote.begin_attempt(None, None).unwrap();
        remote.cancel_attempt(&token);
        assert!(
            matches!(open(String::new(),None,&token,BROWSE_DEADLINE), Err(error) if error.to_string()=="remote browser cancelled")
        );
    }

    /// 시작하지 못한 이유의 영어 원문은 로그에만 남고 화면에는 표시 언어의 안내가 나온다.
    #[test]
    fn a_browser_that_cannot_start_answers_in_the_display_language() {
        tasty_i18n::init("en");
        let mut remote = Remote::new();
        let expected = tasty_i18n::t("remote_attach.unavailable");
        assert_ne!(expected, "remote_attach.unavailable");
        let id: BrowserId = 1;
        assert_eq!(
            remote.create_in_browser(id, Arc::new(|| {}), None),
            Err(expected.to_owned())
        );
        running(&mut remote, id, true);
        assert_eq!(
            remote.create_in_browser(id, Arc::new(|| {}), None),
            Err(expected.to_owned())
        );
        assert_eq!(
            remote.browser_connection(id).err().as_deref(),
            Some(expected)
        );
    }

    /// Given 숫자 포트만 게시한 상대(발견이 `PeerTooOld`로 끝남), When 팝업 문구를 만들면, Then 행 안내와
    /// 같은 비호환 문장이고 라이브러리 오류 전문(토큰·handshake 설명)은 들어가지 않는다.
    #[test]
    fn the_popup_names_an_incompatible_peer_without_the_library_text() {
        tasty_i18n::init("en");
        let error = anyhow::Error::new(tasty_ipc::remote_link::ConnectError::PeerTooOld {
            evidence: tasty_ipc::remote_link::TooOldEvidence::PortOnlyDiscovery,
        });
        let library = error.to_string();
        let text = browser_error_text(error, "rv");
        assert_eq!(
            text,
            tasty_i18n::t_fmt("remote.row.reason.incompatible", "rv")
        );
        assert!(!text.contains(&library), "{text}");
    }

    /// 진행 중인 조회 또는 생성 하나. `listed`면 목록을 이미 받은 세션이다.
    fn running(remote: &mut Remote, id: BrowserId, listed: bool) -> AttemptToken {
        let attempt = remote.begin_attempt(None, None).unwrap();
        remote.browsers.sessions.insert(
            id,
            Session {
                attempt: Some(attempt.clone()),
                profile: "test".to_owned(),
                instance: listed.then(|| "peer".to_owned()),
                started: Instant::now(),
                creating: listed,
                sending: Arc::default(),
            },
        );
        attempt
    }

    fn refused(remote: &mut Remote, id: BrowserId, attempt: AttemptToken) -> Option<bool> {
        let outcome = Outcome {
            id,
            attempt,
            result: Err("refused".to_owned().into()),
        };
        assert!(remote.browsers.tx.try_send(outcome).is_ok());
        failed(remote)
    }

    /// 결과를 거두고, 실패 하나가 왔으면 그것이 생성 실패인지 돌려준다.
    fn failed(remote: &mut Remote) -> Option<bool> {
        match remote.poll_browsers().as_slice() {
            [(_, BrowserUpdate::Failed { creating, .. })] => Some(*creating),
            _ => None,
        }
    }

    fn expire(remote: &mut Remote, id: BrowserId) {
        let session = remote.browsers.sessions.get_mut(&id).unwrap();
        let deadline = if session.creating {
            CREATE_DEADLINE
        } else {
            BROWSE_DEADLINE
        };
        session.started = Instant::now().checked_sub(deadline).unwrap();
    }

    /// 최초 조회가 실패하거나 제한 시간을 넘기면 세션이 자리를 돌려준다.
    #[test]
    fn a_failed_or_expired_first_listing_releases_its_session() {
        let mut remote = Remote::new();
        let attempt = running(&mut remote, 1, false);
        assert_eq!(refused(&mut remote, 1, attempt), Some(false));
        assert_eq!(remote.browsers.sessions.len(), 0);

        let attempt = running(&mut remote, 2, false);
        expire(&mut remote, 2);
        assert_eq!(failed(&mut remote), Some(false));
        assert_eq!(remote.browsers.sessions.len(), 0);
        assert!(!attempt.is_active());
    }

    /// 목록을 받은 뒤 생성이 실패하거나 제한 시간을 넘겨도 세션은 남아 그 목록으로 연결할 수 있다.
    #[test]
    fn a_failed_or_expired_create_keeps_the_listed_session() {
        let mut remote = Remote::new();
        let attempt = running(&mut remote, 1, true);
        assert_eq!(refused(&mut remote, 1, attempt), Some(true));
        assert_eq!(remote.browsers.sessions.len(), 1);

        running(&mut remote, 1, true);
        expire(&mut remote, 1);
        assert_eq!(failed(&mut remote), Some(true));
        assert_eq!(remote.browsers.sessions.len(), 1);
        assert!(remote.take_browser_connection(1).is_ok());
    }

    #[test]
    fn only_a_finished_listing_can_be_taken_and_it_binds_the_peer() {
        let mut remote = Remote::new();
        remote.browsers.sessions.insert(
            1,
            Session {
                profile: "test".to_owned(),
                started: Instant::now(),
                creating: false,
                sending: Arc::default(),
                attempt: None,
                instance: None,
            },
        );
        assert!(remote.take_browser_connection(1).is_err());
        remote.browsers.sessions.get_mut(&1).unwrap().instance = Some("peer".into());
        let endpoint = remote.take_browser_connection(1).unwrap();
        assert_eq!(endpoint.expected_instance(), Some("peer"));
        assert!(remote.take_browser_connection(1).is_err());
    }

    fn answered(remote: &Remote, attempt: AttemptToken, instance: Option<&str>) {
        let outcome = Outcome {
            id: 1,
            attempt,
            result: Ok(ResultValue::Checked {
                instance: instance.map(str::to_owned),
                peer: CheckedPeer::default(),
            }),
        };
        assert!(remote.browsers.tx.try_send(outcome).is_ok());
    }

    /// 확인한 세션의 연결은 답한 인스턴스에 묶이고, 연결을 얻어도 세션이 남는다. 인스턴스를 모르는 상대에는
    /// 만들거나 붙지 않는다.
    #[test]
    fn a_checked_session_binds_later_connections_to_the_peer_that_answered() {
        let mut remote = Remote::new();
        let attempt = running(&mut remote, 1, false);
        answered(&remote, attempt, Some("peer"));
        assert!(matches!(
            remote.poll_browsers().as_slice(),
            [(1, BrowserUpdate::Checked(_))]
        ));
        for _ in 0..2 {
            let endpoint = remote.browser_connection(1).unwrap();
            assert_eq!(endpoint.expected_instance(), Some("peer"));
        }

        let attempt = running(&mut remote, 1, false);
        answered(&remote, attempt, None);
        assert_eq!(remote.poll_browsers().len(), 1);
        assert!(remote.browser_connection(1).is_err());
    }

    #[test]
    fn a_late_answer_of_a_cancelled_check_is_dropped() {
        let mut remote = Remote::new();
        let attempt = running(&mut remote, 1, false);
        remote.cancel_browser(1);
        answered(&remote, attempt, Some("peer"));
        assert!(remote.poll_browsers().is_empty());
        assert!(remote.browser_connection(1).is_err());
    }

    /// 보내지 않은 만들기는 그만두고, 보낸 만들기는 결과를 받을 때까지 남긴다.
    #[test]
    fn only_a_creation_that_was_not_sent_can_be_withdrawn() {
        let mut remote = Remote::new();
        let attempt = running(&mut remote, 1, true);
        assert!(remote.withdraw_creation(1));
        assert!(!attempt.is_active());
        assert!(!remote.browsers.sessions[&1].sending.pass(SendGate::SENT));
        assert!(remote.browser_connection(1).is_ok());

        let attempt = running(&mut remote, 1, true);
        assert!(remote.browsers.sessions[&1].sending.pass(SendGate::SENT));
        assert!(!remote.withdraw_creation(1));
        assert!(attempt.is_active());
        let outcome = Outcome {
            id: 1,
            attempt,
            result: Ok(ResultValue::Created(41)),
        };
        assert!(remote.browsers.tx.try_send(outcome).is_ok());
        assert!(matches!(
            remote.poll_browsers().as_slice(),
            [(1, BrowserUpdate::Created(41))]
        ));
    }

    #[test]
    fn a_check_without_an_answer_times_out() {
        let mut remote = Remote::new();
        running(&mut remote, 1, false);
        expire(&mut remote, 1);
        assert!(matches!(
            remote.poll_browsers().as_slice(),
            [(
                1,
                BrowserUpdate::Failed {
                    cause: FailureCause::TimedOut,
                    ..
                }
            )]
        ));
    }
}
