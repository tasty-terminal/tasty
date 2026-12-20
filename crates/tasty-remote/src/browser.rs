//! Popup browse/create execution. UI owns only a request ID and copied progress values.
use crate::{
    browse::RemoteWorkspace,
    outbound::{AttemptToken, Remote},
};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
/// Browse timeout shared with the host's progress display.
pub const BROWSE_DEADLINE: Duration = Duration::from_secs(20);

pub type BrowserId = u64;
pub enum BrowserUpdate {
    Listed(Vec<RemoteWorkspace>),
    Created(u32),
    Failed { creating: bool, message: String },
}
struct Session {
    attempt: Option<AttemptToken>,
    profile: String,
    instance: Option<String>,
    started: Instant,
    creating: bool,
}
enum ResultValue {
    Listed {
        instance: String,
        rows: Vec<RemoteWorkspace>,
    },
    Created(u32),
}
struct Outcome {
    id: BrowserId,
    attempt: AttemptToken,
    result: Result<ResultValue, String>,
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
/// 요청 채널을 열고 이전에 조회한 인스턴스인지 확인한 뒤에만 요청한다.
fn open(
    profile: String,
    instance: Option<String>,
    token: &AttemptToken,
) -> anyhow::Result<tasty_ipc::remote_link::RequestClient> {
    if !token.is_active() {
        anyhow::bail!("remote browser cancelled");
    }
    crate::transport::AttachEndpoint::profile(profile)
        .expecting_instance(instance)
        .request_with_cancel(crate::browse::PROBE_TIMEOUT, token.link_cancel())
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

impl Remote {
    pub fn begin_browser(
        &mut self,
        id: BrowserId,
        profile: String,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(), String> {
        self.cancel_browser(id);
        if self.browsers.sessions.len() >= 64 {
            return Err("remote browser capacity exhausted".into());
        }
        let attempt = self.begin_attempt(None, None).map_err(str::to_owned)?;
        let cancel = crate::ssh::SshCancel::new();
        attempt.register_ssh(cancel.clone())?;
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
            },
        );
        let shown_profile = profile.clone();
        let result = self.spawn_attempt(attempt, move || {
            let _scope = cancel.scope();
            let result = open(profile, None, &token)
                .and_then(|client| {
                    Ok(ResultValue::Listed {
                        instance: client.peer().instance_id().to_owned(),
                        rows: crate::browse::list_on(&client)?,
                    })
                })
                .map_err(|error| browser_error_text(error, &shown_profile));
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
        result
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
            .ok_or("remote browser not found")?;
        if session.attempt.is_some() {
            return Err("remote browser operation in progress".into());
        }
        let instance = session
            .instance
            .clone()
            .ok_or("remote browser has no endpoint")?;
        let profile = session.profile.clone();
        let attempt = self.begin_attempt(None, None).map_err(str::to_owned)?;
        let token = attempt.clone();
        let tx = self.browsers.tx.clone();
        if let Some(session) = self.browsers.sessions.get_mut(&id) {
            session.attempt = Some(attempt.clone());
            session.started = Instant::now();
            session.creating = true;
        }
        let mut params = serde_json::json!({});
        if let Some(inherit_cwd) = &inherit_cwd {
            params["inherit_cwd"] = serde_json::json!(inherit_cwd);
        }
        let result = self.spawn_attempt(attempt, move || {
            let result = open(profile.clone(), Some(instance), &token)
                .and_then(|client| {
                    if !token.is_active() {
                        anyhow::bail!("remote browser cancelled");
                    }
                    Ok(client.call("workspace.create", params, crate::browse::PROBE_TIMEOUT)?)
                })
                .map_err(|error| browser_error_text(error, &profile))
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(|id| id.as_u64())
                        .and_then(|id| u32::try_from(id).ok())
                        .map(ResultValue::Created)
                        .ok_or_else(|| {
                            tasty_i18n::t("remote_attach.create_failed_generic").to_owned()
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
        result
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
        let session = self
            .browsers
            .sessions
            .get(&id)
            .ok_or("remote browser not found")?;
        if session.attempt.is_some() {
            return Err("remote browser operation in progress".into());
        }
        let instance = session
            .instance
            .clone()
            .ok_or("remote browser has no endpoint")?;
        let endpoint = crate::transport::AttachEndpoint::profile(session.profile.clone())
            .expecting_instance(Some(instance));
        self.browsers.sessions.remove(&id);
        Ok(endpoint)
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
                Err(message) => {
                    let creating = session.creating;
                    // 목록을 받지 못한 세션에는 연결할 원격 인스턴스가 없다. 다시 시도는 새 조회로 시작한다.
                    if session.instance.is_none() {
                        self.browsers.sessions.remove(&outcome.id);
                    }
                    BrowserUpdate::Failed { creating, message }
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
                            Duration::from_secs(10)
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
                    message: tasty_i18n::t(if creating {
                        "remote_attach.create_timeout"
                    } else {
                        "remote_attach.timeout"
                    })
                    .replace(
                        "{secs}",
                        &if creating {
                            10
                        } else {
                            BROWSE_DEADLINE.as_secs()
                        }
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
            matches!(open(String::new(),None,&token), Err(error) if error.to_string()=="remote browser cancelled")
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
            },
        );
        attempt
    }

    fn refused(remote: &mut Remote, id: BrowserId, attempt: AttemptToken) -> Option<bool> {
        let outcome = Outcome {
            id,
            attempt,
            result: Err("refused".into()),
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
        session.started = Instant::now().checked_sub(BROWSE_DEADLINE).unwrap();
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
}
