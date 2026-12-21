//! Resource ownership while a host waits for its fixed engine's durable logical ID reservation.
use super::outbound::{AttemptToken, Remote};
use super::transport::PreparedConnection;
// This slot transfers the endpoint with Option::take; it does not protect protocol frame writes.
static ENDPOINT_POISON_REPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionTicket(pub u64);
pub(crate) enum PendingConnection {
    Connecting(AttemptToken),
    Ready(AttemptToken, Box<PreparedConnection>),
    Failed(AttemptToken, ConnectFailure),
}
pub(crate) struct ConnectionOutcome {
    pub ticket: ConnectionTicket,
    pub result: Result<PreparedConnection, ConnectFailure>,
}
/// 연결 실패. 문구와 함께, 문구로 평탄화하기 전의 분류([`FailureOrigin`])를 남긴다.
#[derive(Clone, Debug)]
pub(crate) struct ConnectFailure {
    message: String,
    origin: FailureOrigin,
    /// 첫 Control에서 읽은 강제 해제 거절인지(문구가 아니라 원인 사슬로 판정).
    force_detached: bool,
}
impl ConnectFailure {
    fn from_error(error: anyhow::Error) -> Self {
        Self {
            origin: FailureOrigin::of(&error),
            force_detached: super::transport::is_force_detached_refusal(&error),
            message: connect_failure_message(error),
        }
    }
}

/// 연결 실패를 무엇으로 분류하는지. 라이브러리 오류(SSH 연결·발견·handshake)는 라이브러리 분류로 보고
/// 문구를 읽지 않는다. 그 문구에는 상대가 보낸 거절 설명이 들어갈 수 있어 서버의 workspace 거절 사유처럼
/// 읽힐 수 있기 때문이다. 그 밖의 실패(링크가 열린 뒤 서버가 Control로 보낸 attach 거절 등)는 문구의
/// 거절 사유로 분류한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureOrigin {
    /// 라이브러리가 분류한 실패. `permanent`는 다시 걸어도 같은 실패인지
    /// ([`tasty_ipc::remote_link::is_permanent`]), `notice`는 행 안내로 구별하는 영구 실패(비호환·이
    /// 인스턴스 자신)다.
    Library {
        permanent: bool,
        notice: Option<crate::refusal::RowNoticeKind>,
    },
    /// 라이브러리 오류가 아닌 실패. 문구로 분류한다.
    Message,
}

impl FailureOrigin {
    /// 오류 사슬에 라이브러리 오류가 있으면 그 분류, 없으면 [`FailureOrigin::Message`]다.
    pub fn of(error: &anyhow::Error) -> Self {
        use crate::refusal::RowNoticeKind;
        use tasty_ipc::remote_link::{self as link, ConnectError, HandshakeError, LinkError};
        let library = error.chain().any(|cause| {
            cause.is::<LinkError>() || cause.is::<HandshakeError>() || cause.is::<ConnectError>()
        });
        if !library {
            return Self::Message;
        }
        let notice = if link::is_incompatible(error) {
            Some(RowNoticeKind::Incompatible)
        } else if link::is_self_attach(error) {
            Some(RowNoticeKind::SelfInstance)
        } else {
            None
        };
        Self::Library {
            permanent: link::is_permanent(error),
            notice,
        }
    }
}
/// 연결이 무엇에 붙는지 — 원격 끝점과 그것을 받을 로컬 자리. 어떻게 붙는지를
/// 정하는 끝점·깨우기·디코더와 달리 이 넷은 대상 하나를 함께 가리킨다.
pub struct ConnectionTarget {
    /// 직접 포트. 끝점을 함께 넘기면(SSH 경로) 그 끝점의 [`super::transport::AttachEndpoint::port`]다.
    pub port: u16,
    /// 이 연결을 받을 로컬 workspace.
    pub workspace: u32,
    /// 연결할 저장된 원격 행. 같은 행의 이전 시도를 대체한다. 수동 요청은 None이다.
    pub row: Option<u32>,
    /// 저장된 원격 행의 연결 대상.
    pub binding: Option<tasty_attach_client::TargetKey>,
    /// 터널 없이 직접 건 포트의 연결 레코드 파일. 없으면 같은 사용자의 알려진 홈에서 찾는다.
    pub record: Option<std::path::PathBuf>,
}

/// 첫 attach 연결의 실패를 연결 오류 문구로 바꾼다. 상대 Tasty와 판이 맞지 않으면
/// [`super::transport::incompatible_message`], 상대가 이 인스턴스 자신이면
/// [`super::transport::self_attach_message`], 조회한 상대와 다른 인스턴스에 닿았으면
/// [`super::transport::target_changed_message`]로 사유를 남긴다. 라이브러리가 SSH 채널이 닫힌 것을 원격
/// 포트에 리스너가 없다고 판정했으면 그 안내([`crate::ssh::RemoteListenerAbsent`])를 앞에 두고 원래 원인을
/// 뒤에 붙인다.
fn connect_failure_message(error: anyhow::Error) -> String {
    if tasty_ipc::remote_link::is_incompatible(&error) {
        tracing::warn!("attach peer runs an incompatible version: {error:#}");
        return super::transport::incompatible_message();
    }
    if tasty_ipc::remote_link::is_self_attach(&error) {
        return super::transport::self_attach_message(&error);
    }
    if error
        .chain()
        .any(|cause| cause.is::<super::transport::TargetChanged>())
    {
        return super::transport::target_changed_message();
    }
    match crate::ssh::listener_absent_port(&error) {
        Some(remote_port) => format!(
            "{:#}",
            error.context(crate::ssh::RemoteListenerAbsent { remote_port })
        ),
        None => error.to_string(),
    }
}

impl Remote {
    pub fn queue_connection(
        &mut self,
        target: ConnectionTarget,
        endpoint: Option<super::transport::AttachEndpoint>,
        wake: std::sync::Arc<dyn Fn() + Send + Sync>,
        decode: fn(&[u8]) -> Option<super::client_session::MirrorEvent>,
        heartbeat_timeout: std::time::Duration,
    ) -> Result<ConnectionTicket, String> {
        let ConnectionTarget {
            port,
            workspace,
            row,
            binding,
            record,
        } = target;
        if self.pending_connections.len() >= 8 {
            self.retire_endpoint(endpoint);
            return Err("pending remote connection capacity exhausted".into());
        }
        let ticket = ConnectionTicket(self.next_connection);
        let Some(next) = self.next_connection.checked_add(1) else {
            self.retire_endpoint(endpoint);
            return Err("connection ticket exhausted".into());
        };
        let token = match self.begin_attempt(row, binding) {
            Ok(token) => token,
            Err(error) => {
                self.retire_endpoint(endpoint);
                return Err(error.into());
            }
        };
        self.next_connection = next;
        self.pending_connections
            .insert(ticket, PendingConnection::Connecting(token.clone()));
        let tx = self.connection_tx.clone();
        let worker_wake = wake.clone();
        let worker_token = token.clone();
        // Spawn rejection drops its closure on the caller thread; keep the endpoint recoverable.
        let endpoint = std::sync::Arc::new(std::sync::Mutex::new(endpoint));
        let worker_endpoint = endpoint.clone();
        if let Err(error) = self.spawn_attempt(token.clone(), move || {
            let endpoint = worker_endpoint
                .lock()
                .unwrap_or_else(|poison| {
                    tasty_utils::poison::recover_poisoned(
                        poison,
                        "pending remote connection endpoint",
                        &ENDPOINT_POISON_REPORTED,
                    )
                })
                .take();
            // 끝점이 없으면 직접 포트다. 그 포트의 레코드 토큰으로 127.0.0.1에 건다.
            let endpoint = endpoint.unwrap_or_else(|| {
                super::transport::AttachEndpoint::direct(port, record.as_deref())
            });
            let result = PreparedConnection::connect(
                worker_token,
                endpoint,
                workspace,
                worker_wake,
                decode,
                heartbeat_timeout,
            )
            .map_err(ConnectFailure::from_error);
            // Deliver cancelled success too: collect_connections tracks the exact I/O retirement
            // receipt before dropping its prepared owner. Shutdown keeps draining this bounded queue.
            if let Err(error) = tx.send(ConnectionOutcome { ticket, result }) {
                drop(error);
            }
            wake();
        }) {
            self.pending_connections.remove(&ticket);
            self.retire_endpoint(
                endpoint
                    .lock()
                    .unwrap_or_else(|poison| {
                        tasty_utils::poison::recover_poisoned(
                            poison,
                            "pending remote connection endpoint",
                            &ENDPOINT_POISON_REPORTED,
                        )
                    })
                    .take(),
            );
            return Err(error);
        }
        Ok(ticket)
    }
    pub fn collect_connections(&mut self) {
        self.reap_attempts();
        while let Ok(outcome) = self.connection_rx.try_recv() {
            if let Ok(prepared) = &outcome.result {
                self.track_workers(prepared.transport.workers.receipt());
            }
            let Some(PendingConnection::Connecting(token)) =
                self.pending_connections.remove(&outcome.ticket)
            else {
                drop(outcome);
                continue;
            };
            if !token.is_active() || self.shutdown_started.is_some() {
                drop(outcome);
                continue;
            }
            self.pending_connections.insert(
                outcome.ticket,
                match outcome.result {
                    Ok(prepared) => PendingConnection::Ready(token, Box::new(prepared)),
                    Err(error) => PendingConnection::Failed(token, error),
                },
            );
        }
    }
    pub fn prepared_connection(&self, ticket: ConnectionTicket) -> Option<&PreparedConnection> {
        match self.pending_connections.get(&ticket) {
            Some(PendingConnection::Ready(token, prepared)) if token.is_active() => Some(prepared),
            _ => None,
        }
    }
    /// 시험 전용: 대기 중인 연결의 시도 토큰.
    #[cfg(any(test, feature = "test-support"))]
    pub fn connection_token(&self, ticket: ConnectionTicket) -> Option<AttemptToken> {
        match self.pending_connections.get(&ticket)? {
            PendingConnection::Connecting(token)
            | PendingConnection::Ready(token, _)
            | PendingConnection::Failed(token, _) => Some(token.clone()),
        }
    }
    pub fn connection_error(&self, ticket: ConnectionTicket) -> Option<String> {
        match self.pending_connections.get(&ticket) {
            Some(PendingConnection::Failed(_, failure)) => Some(failure.message.clone()),
            Some(PendingConnection::Connecting(token) | PendingConnection::Ready(token, _))
                if !token.is_active() =>
            {
                Some("connection attempt was retired".into())
            }
            None => Some("connection attempt no longer exists".into()),
            _ => None,
        }
    }
    /// 실패한 연결을 문구로 평탄화하기 전의 분류. 실패하지 않았거나 없는 연결은
    /// [`FailureOrigin::Message`]다(설치 단계의 실패 문구로 분류한다).
    pub fn connection_failure_origin(&self, ticket: ConnectionTicket) -> FailureOrigin {
        match self.pending_connections.get(&ticket) {
            Some(PendingConnection::Failed(_, failure)) => failure.origin,
            _ => FailureOrigin::Message,
        }
    }
    /// 실패한 연결이 서버가 첫 Control로 보낸 강제 해제 거절로 끝났는지. 문구가 아니라 실패를 평탄화하기 전의
    /// 원인 사슬로 판정한 값이다([`super::transport::ForceDetachedRefusal`]).
    pub fn connection_refused_as_force_detached(&self, ticket: ConnectionTicket) -> bool {
        matches!(
            self.pending_connections.get(&ticket),
            Some(PendingConnection::Failed(_, failure)) if failure.force_detached
        )
    }
    /// 시험용: `ticket`을 `token`의 실패한 연결로 둔다. 연결 worker 없이 실패 처리를 잰다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_failed(
        &mut self,
        ticket: ConnectionTicket,
        token: AttemptToken,
        error: anyhow::Error,
    ) {
        self.pending_connections.insert(
            ticket,
            PendingConnection::Failed(token, ConnectFailure::from_error(error)),
        );
    }
    pub fn take_connection(&mut self, ticket: ConnectionTicket) -> Option<PreparedConnection> {
        let PendingConnection::Ready(token, prepared) = self.pending_connections.remove(&ticket)?
        else {
            return None;
        };
        let active = self.finish_attempt(&token).is_some();
        active.then_some(*prepared)
    }
    /// 대기 중인 연결에 큐가 발급한 시도 번호. 응답에 준 번호와는 다를 수 있다(해석 시도의 번호는
    /// mirror 대상의 `resolve_attempt`에 따로 있다). 없으면 None이다.
    pub fn connection_attempt(&self, ticket: ConnectionTicket) -> Option<u64> {
        self.pending_connections
            .get(&ticket)
            .map(|pending| match pending {
                PendingConnection::Connecting(token)
                | PendingConnection::Ready(token, _)
                | PendingConnection::Failed(token, _) => token.id(),
            })
    }

    /// 시험용: `ticket`을 `token`의 연결 대기로 둔다. 연결 worker 없이 실패 처리를 잰다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_connecting(&mut self, ticket: ConnectionTicket, token: AttemptToken) {
        self.pending_connections
            .insert(ticket, PendingConnection::Connecting(token));
    }

    pub fn cancel_connection(&mut self, ticket: ConnectionTicket) {
        if let Some(pending) = self.pending_connections.remove(&ticket) {
            let token = match &pending {
                PendingConnection::Connecting(token)
                | PendingConnection::Ready(token, _)
                | PendingConnection::Failed(token, _) => token,
            };
            self.cancel_attempt(token);
            drop(pending);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 라이브러리가 SSH 채널이 닫힌 것을 리스너 없음으로 판정하면 그 안내가 연결 오류에 들어간다. 그 판정이
    /// 없으면 원래 문구 그대로다.
    #[test]
    fn a_first_connection_dropped_by_a_missing_listener_says_so() {
        use tasty_ipc::remote_link::{HandshakeError, LinkError};
        tasty_i18n::init("en");
        let absent = anyhow::Error::new(LinkError::from(HandshakeError::RemoteListenerAbsent(
            crate::ssh::LibraryListenerAbsent { remote_port: 4321 },
        )));
        let message = connect_failure_message(absent);
        let expected = crate::ssh::RemoteListenerAbsent { remote_port: 4321 }.to_string();
        assert!(message.starts_with(&expected), "{message}");

        let closed = anyhow::Error::new(LinkError::from(HandshakeError::PeerClosed));
        let plain = closed.to_string();
        assert_eq!(connect_failure_message(closed), plain);
        assert!(!plain.contains(&expected), "{plain}");
    }

    /// Given 상대가 옛 판(v1 ACK·숫자 포트만 게시)이라 handshake가 비호환으로 끝난 연결, When 연결 오류
    /// 문구를 만들면, Then 사유는 incompatible이고 라이브러리 문구(업데이트 권유 포함)는 붙지 않는다.
    /// 이 문구가 run 결과·토스트 상세·`--into-gui --ssh` 둘째 JSON으로 그대로 나간다.
    #[test]
    fn an_incompatible_peer_names_only_the_incompatible_reason() {
        use tasty_ipc::remote_link::{HandshakeError, LinkError, TooOldEvidence};
        for evidence in [TooOldEvidence::V1Ack, TooOldEvidence::PortOnlyDiscovery] {
            let error =
                anyhow::Error::new(LinkError::from(HandshakeError::PeerTooOld { evidence }));
            let library = error.to_string();
            let message = connect_failure_message(error);
            assert_eq!(
                super::super::transport::attach_rejection_reason(&message),
                Some(super::super::transport::REJECTED_INCOMPATIBLE),
                "{message}"
            );
            assert_eq!(message, super::super::transport::incompatible_message());
            assert!(!message.contains(&library), "{message}");
            assert!(!message.contains("update"), "{message}");
        }
    }

    /// handshake가 상대를 이 인스턴스 자신으로 판정하면 연결 오류가 self_attach 거절 사유를 싣는다.
    #[test]
    fn a_self_attach_handshake_names_the_self_reason() {
        use tasty_ipc::remote_link::{HandshakeError, LinkError};
        let message = connect_failure_message(anyhow::Error::new(LinkError::from(
            HandshakeError::SelfAttach,
        )));
        assert_eq!(
            super::super::transport::attach_rejection_reason(&message),
            Some(super::super::transport::REJECTED_SELF),
            "{message}"
        );
        // 대조: 닫힘은 거절 사유가 없다.
        let closed = connect_failure_message(anyhow::Error::new(LinkError::from(
            HandshakeError::PeerClosed,
        )));
        assert_eq!(
            super::super::transport::attach_rejection_reason(&closed),
            None
        );
    }

    /// handshake 상대가 조회한 인스턴스와 달라 attach를 거절하면(`TargetChanged`), 문맥이 붙어도 연결 오류가
    /// target_changed 거절 사유를 싣는다. 라이브러리 오류가 아니라 문구로 분류된다.
    #[test]
    fn a_changed_target_names_the_target_changed_reason() {
        use super::super::transport::{
            REJECTED_TARGET_CHANGED, TargetChanged, attach_rejection_reason,
        };
        for error in [
            anyhow::Error::new(TargetChanged),
            anyhow::Error::new(TargetChanged).context("attach handshake"),
        ] {
            assert_eq!(FailureOrigin::of(&error), FailureOrigin::Message);
            let message = connect_failure_message(error);
            assert_eq!(
                attach_rejection_reason(&message),
                Some(REJECTED_TARGET_CHANGED),
                "{message}"
            );
        }
    }

    /// 강제 해제 거절은 첫 Control에서 읽은 오류(문맥이 붙어도)로만 판정한다. 같은 문구를 담은 다른 오류는
    /// 강제 해제가 아니다. 문구는 둘이 같다.
    #[test]
    fn only_the_refusal_read_from_the_first_control_is_a_force_detach() {
        use super::super::transport::ForceDetachedRefusal;
        for (error, forced) in [
            (anyhow::Error::new(ForceDetachedRefusal), true),
            (
                anyhow::Error::new(ForceDetachedRefusal).context("attach handshake"),
                true,
            ),
            (
                anyhow::anyhow!("workspace attach rejected: force_detached"),
                false,
            ),
            (
                anyhow::anyhow!(
                    "unexpected attach control event: Some(\"x workspace attach rejected: force_detached\")"
                ),
                false,
            ),
        ] {
            let text = format!("{error:#}");
            assert_eq!(
                ConnectFailure::from_error(error).force_detached,
                forced,
                "{text}"
            );
        }
    }
}
