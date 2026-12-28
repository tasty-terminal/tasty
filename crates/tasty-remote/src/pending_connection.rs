//! Resource ownership while a host waits for its fixed engine's durable logical ID reservation.
use super::outbound::{AttemptToken, Remote};
use super::transport::PreparedConnection;
use super::transport_end::EndReason;
use std::collections::HashSet;
use tasty_ipc::remote_link::ResumeClaim;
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
impl ConnectionOutcome {
    /// 그 대상의 자동 연결을 막는 결과면 강제 해제인지와 실패 분류. 강제 해제·점유 거절과, 준비된 뒤 서버가
    /// 강제로 끊은 연결이다. 이쪽의 취소는 전송 끝을 강제 끊김으로 확정하지 않는다.
    fn blocking_refusal(&self) -> Option<(bool, FailureOrigin)> {
        match &self.result {
            Ok(prepared) => (prepared.transport.end.settled() == Some(EndReason::Forced))
                .then_some((true, FailureOrigin::Message)),
            Err(failure) => (failure.force_detached
                || matches!(failure.origin, FailureOrigin::Occupied { .. }))
            .then_some((failure.force_detached, failure.origin)),
        }
    }
    /// 서버가 점유자로 알 수 있는 이 결과의 링크. 준비된 연결과, 답을 받지 못하고 끝난 링크다.
    fn link(&self) -> Option<ResumeClaim> {
        match &self.result {
            Ok(prepared) => prepared.resume_claim(),
            Err(failure) => failure.unanswered,
        }
    }
}
/// 연결 실패. 문구와 함께, 문구로 평탄화하기 전의 분류([`FailureOrigin`])를 남긴다.
#[derive(Clone, Debug)]
pub(crate) struct ConnectFailure {
    message: String,
    origin: FailureOrigin,
    /// 첫 Control에서 읽은 강제 해제 거절인지(문구가 아니라 원인 사슬로 판정).
    force_detached: bool,
    /// 서버의 답을 받지 못하고 끝난 링크([`super::transport::UnansweredLink`]).
    unanswered: Option<ResumeClaim>,
}
impl ConnectFailure {
    fn from_error(error: anyhow::Error) -> Self {
        Self {
            origin: FailureOrigin::of(&error),
            force_detached: super::transport::is_force_detached_refusal(&error),
            unanswered: error
                .chain()
                .find_map(|cause| cause.downcast_ref::<super::transport::UnansweredLink>())
                .map(|failure| failure.link),
            message: connect_failure_message(error),
        }
    }
}

/// 늦은 결과를 받기로 하고 버린 시도가 붙으려던 행과 연결 대상.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExpiredConnection {
    row: u32,
    target: tasty_attach_client::TargetKey,
    explicit_since: HashSet<u32>,
    /// 점유 거절만 받는지. 강제 해제는 버린다.
    occupied_only: bool,
    /// 버린 뒤 같은 대상에 설치된 연결. 이 행의 것도 든다. `occupied_only`인 기록에는 적지 않는다.
    newer_install: Option<NewerInstall>,
}
impl ExpiredConnection {
    /// 이 시도의 늦은 거절을 아직 받는지.
    fn keeps_refusal(&self, force_detached: bool) -> bool {
        match self.newer_install {
            Some(NewerInstall::Explicit) => false,
            Some(NewerInstall::Automatic) => !force_detached,
            None => !(self.occupied_only && force_detached),
        }
    }
}

/// 시도를 버린 뒤 같은 대상에 설치된 연결의 출처. 자동 연결 뒤에는 강제 해제를, 명시적 연결 뒤에는 모든 거절을 더
/// 받지 않는다. 늦은 링크는 어느 쪽이든 받되 [`LateLink::superseded`]로 표시한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NewerInstall {
    Automatic,
    Explicit,
}

/// 재연결 시간이 지나 버린 시도([`Remote::expect_late_refusal`])가 뒤늦게 돌려준, 서버가 점유자로 알 수 있는 링크.
/// 준비된 연결이거나 답을 받지 못하고 끝난 링크다. 준비된 연결 자체는 회수한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateLink {
    pub row: u32,
    pub target: tasty_attach_client::TargetKey,
    pub link: ResumeClaim,
    /// 시도를 버린 뒤 같은 대상에 연결이 설치됐는지(어느 행이든). 그러면 이 링크는 대상의 최신 연결이 아니다.
    pub superseded: bool,
}

/// 버린 시도의 worker가 취소보다 먼저 읽고 뒤늦게 돌려준 거절. 준비된 뒤 강제로 끊긴 연결도 든다. 그 대상의
/// 자동 연결을 막는 것만 남긴다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateRefusal {
    pub row: u32,
    pub target: tasty_attach_client::TargetKey,
    /// 강제 해제(거절 또는 준비된 연결의 통지)인지. 아니면 `origin`이 [`FailureOrigin::Occupied`]다.
    pub force_detached: bool,
    pub origin: FailureOrigin,
    /// 시도를 버린 뒤 같은 대상에 명시적 연결을 한 다른 행. 거절은 그 연결들보다 먼저 온 것으로 다룬다.
    pub explicit_since: HashSet<u32>,
    /// 점유 거절만 받기로 하고 버린 시도([`Remote::expect_late_occupied_refusal`])의 거절인지. 그 대상의 새 연결
    /// 설치가 명시적이든 자동이든 지우지 않는다.
    occupied_only: bool,
}

/// 연결 실패를 무엇으로 분류하는지. 라이브러리 오류(SSH 연결·발견·handshake)는 라이브러리 분류로 보고
/// 문구를 읽지 않는다. 그 문구에는 상대가 보낸 거절 설명이 들어갈 수 있어 서버의 workspace 거절 사유처럼
/// 읽힐 수 있기 때문이다. 점유 거절도 첫 Control에서 읽은 오류의 타입으로만 정한다. 그 밖의 실패(링크가 열린 뒤 서버가 Control로 보낸 attach 거절 등)는 문구의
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
    /// 서버가 첫 Control로 보낸 점유 거절([`super::transport::OccupiedRefusal`]). 번호는 그 서버 인스턴스
    /// 안에서만 뜻이 있다.
    Occupied {
        holder: Option<u32>,
        server: Option<u128>,
    },
    /// 그 밖의 실패. 문구로 분류한다.
    Message,
}

impl FailureOrigin {
    /// 오류 사슬에 점유 거절이나 라이브러리 오류가 있으면 그 분류, 없으면 [`FailureOrigin::Message`]다.
    pub fn of(error: &anyhow::Error) -> Self {
        use crate::refusal::RowNoticeKind;
        use tasty_ipc::remote_link::{self as link, ConnectError, HandshakeError, LinkError};
        if let Some(refusal) = super::transport::occupied_refusal(error) {
            return Self::Occupied {
                holder: refusal.holder,
                server: refusal.server,
            };
        }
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
    /// 서버에 밝힐 양보 의사와 직전 연결.
    pub options: tasty_ipc::remote_link::AttachOptions,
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
            options,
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
                &options,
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
    /// 도착한 연결 결과를 거둔다. 늦은 결과를 받기로 하고 버린 시도의 결과에서는 그 대상의 자동 연결을 막는
    /// 거절([`Self::take_late_refusals`])을 남기고, 재연결 시간이 지나 버린 시도면 서버가 점유자로 알 수 있는
    /// 링크([`Self::take_late_links`])도 남긴다. 한 결과가 둘 다일 수 있다. 그 밖의 버린 결과는 회수만 한다.
    pub fn collect_connections(&mut self) {
        self.reap_attempts();
        while let Ok(outcome) = self.connection_rx.try_recv() {
            if let Ok(prepared) = &outcome.result {
                self.track_workers(prepared.transport.workers.receipt());
            }
            let expired = self.expired_connections.remove(&outcome.ticket);
            let Some(PendingConnection::Connecting(token)) =
                self.pending_connections.remove(&outcome.ticket)
            else {
                if let Some(expired) = expired {
                    self.keep_late_outcome(expired, &outcome);
                }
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
        // worker는 끝나기 전에 결과를 보낸다. 남은 worker가 없으면 위에서 모두 받았고 더 올 결과가 없다.
        if self.attempts_idle() {
            self.expired_connections.clear();
        }
    }
    fn keep_late_outcome(&mut self, expired: ExpiredConnection, outcome: &ConnectionOutcome) {
        if let Some(link) = outcome.link()
            && !expired.occupied_only
        {
            self.late_links.push(LateLink {
                row: expired.row,
                target: expired.target.clone(),
                link,
                superseded: expired.newer_install.is_some(),
            });
        }
        if let Some((force_detached, origin)) = outcome.blocking_refusal()
            && expired.keeps_refusal(force_detached)
        {
            self.late_refusals.push(LateRefusal {
                row: expired.row,
                target: expired.target,
                force_detached,
                origin,
                explicit_since: expired.explicit_since,
                occupied_only: expired.occupied_only,
            });
        }
    }
    /// 재연결 시간이 지나 버릴 연결을 기억한다. 늦은 거절과 함께 늦은 링크([`LateLink`])도 받는다.
    /// [`Self::cancel_connection`]보다 먼저 부른다. 아직 결과가 없는 연결만 대상이다.
    pub fn expect_late_refusal(
        &mut self,
        ticket: ConnectionTicket,
        row: u32,
        target: tasty_attach_client::TargetKey,
    ) {
        self.expect_late(ticket, row, target, false);
    }
    /// [`Self::expect_late_refusal`]과 같되 점유 거절만 받는다. 늦은 링크도 받지 않는다. 같은 대상의 다른 행이 더 새
    /// 연결을 설치해 버리는 시도에 쓴다. 그 시도의 강제 해제는 이미 대체된 연결을 이은 결과일 수 있어 대상을 막지 않는다.
    pub fn expect_late_occupied_refusal(
        &mut self,
        ticket: ConnectionTicket,
        row: u32,
        target: tasty_attach_client::TargetKey,
    ) {
        self.expect_late(ticket, row, target, true);
    }
    fn expect_late(
        &mut self,
        ticket: ConnectionTicket,
        row: u32,
        target: tasty_attach_client::TargetKey,
        occupied_only: bool,
    ) {
        if matches!(
            self.pending_connections.get(&ticket),
            Some(PendingConnection::Connecting(_))
        ) {
            self.expired_connections.insert(
                ticket,
                ExpiredConnection {
                    row,
                    target,
                    explicit_since: HashSet::new(),
                    occupied_only,
                    newer_install: None,
                },
            );
        }
    }
    /// 버리기 전에 기억한 시도([`Self::expect_late_refusal`], [`Self::expect_late_occupied_refusal`]) 가운데
    /// 뒤늦게 온 거절을 꺼낸다.
    pub fn take_late_refusals(&mut self) -> Vec<LateRefusal> {
        std::mem::take(&mut self.late_refusals)
    }
    /// 재연결 시간이 지나 버린 시도가 뒤늦게 돌려준 링크를 꺼낸다.
    pub fn take_late_links(&mut self) -> Vec<LateLink> {
        std::mem::take(&mut self.late_links)
    }
    /// `row`가 이 대상에 명시적 연결을 했음을, 그때까지 버린 시도의 늦은 거절에 남긴다
    /// ([`LateRefusal::explicit_since`]). 그 뒤에 버린 시도에는 남지 않는다.
    pub fn note_explicit_connect(&mut self, row: u32, target: &tasty_attach_client::TargetKey) {
        let expired = self
            .expired_connections
            .values_mut()
            .filter(|expired| expired.target == *target)
            .map(|expired| &mut expired.explicit_since);
        let arrived = self
            .late_refusals
            .iter_mut()
            .filter(|late| late.target == *target)
            .map(|late| &mut late.explicit_since);
        for rows in expired.chain(arrived) {
            rows.insert(row);
        }
    }
    /// 이 행에서 버린 시도의 늦은 거절과 늦은 링크를 더 받지 않는다. 행이 없어졌거나 사용자가 요청한 연결이 그 결과를
    /// 대신할 때 부른다. 자동 연결의 설치는 행의 결과를 지우지 않고 [`Self::forget_late_refusals_of_target`]만 따른다.
    pub fn forget_late_refusals(&mut self, row: u32) {
        self.expired_connections
            .retain(|_, expired| expired.row != row);
        self.late_refusals.retain(|late| late.row != row);
        self.late_links.retain(|late| late.row != row);
    }
    /// 이 연결 대상의 모든 행에서, 재연결 시간이 지나 지금까지 버린 시도([`Self::expect_late_refusal`])의 늦은 거절을
    /// 정리한다. 그 대상에 새 연결이 설치됐을 때 부르며, 설치한 행이 버린 시도도 같다. 사용자가 요청한 연결(`explicit`)이면 더 받지 않는다. 자동
    /// 연결이면 강제 해제만 더 받지 않고 점유 거절은 남긴다. 남의 점유로 거절된 대상은 명시적 연결만 풀기 때문이다.
    /// 늦은 링크는 어느 설치에도 계속 받되, 대상의 최신 연결이 아니라고 표시한다([`LateLink::superseded`]).
    /// 그 뒤에 버린 시도의 결과는 다시 받는다. 같은 대상의 새 연결에 밀려 버린
    /// 시도([`Self::expect_late_occupied_refusal`])의 점유 거절은 어느 설치에도 남긴다.
    pub fn forget_late_refusals_of_target(
        &mut self,
        target: &tasty_attach_client::TargetKey,
        explicit: bool,
    ) {
        for expired in self.expired_connections.values_mut() {
            if expired.target != *target || expired.occupied_only {
                continue;
            }
            // 명시적 연결 뒤의 자동 연결이 거절을 다시 받게 하지 않는다.
            if explicit {
                expired.newer_install = Some(NewerInstall::Explicit);
            } else {
                expired.newer_install.get_or_insert(NewerInstall::Automatic);
            }
        }
        for late in &mut self.late_links {
            if late.target == *target {
                late.superseded = true;
            }
        }
        self.late_refusals.retain(|late| {
            let dropped = if explicit {
                !late.occupied_only
            } else {
                late.force_detached
            };
            !dropped || late.target != *target
        });
    }
    /// 시험용: `ticket`의 worker가 `error`로 실패한 결과를 결과 채널에 넣는다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn send_failure(&self, ticket: ConnectionTicket, error: anyhow::Error) {
        let result = Err(ConnectFailure::from_error(error));
        assert!(
            self.connection_tx
                .try_send(ConnectionOutcome { ticket, result })
                .is_ok(),
            "the result queue is full"
        );
    }
    /// 시험용: `ticket`의 worker가 연결을 준비한 결과를 결과 채널에 넣는다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn send_prepared(&self, ticket: ConnectionTicket, prepared: PreparedConnection) {
        let result = Ok(prepared);
        assert!(
            self.connection_tx
                .try_send(ConnectionOutcome { ticket, result })
                .is_ok(),
            "the result queue is full"
        );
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
    /// 서버의 답을 받지 못하고 실패한 링크. 서버가 아직 그 링크를 점유자로 볼 수 있다.
    pub fn connection_unanswered_link(&self, ticket: ConnectionTicket) -> Option<ResumeClaim> {
        match self.pending_connections.get(&ticket) {
            Some(PendingConnection::Failed(_, failure)) => failure.unanswered,
            _ => None,
        }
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

    /// 재연결 시간이 지나 버린 연결의 늦은 결과 가운데 점유 거절과 강제 해제 거절만 남는다. 일반 실패와 성공,
    /// 다른 이유로 버린 연결의 거절은 버린다.
    #[test]
    fn only_a_blocking_refusal_of_an_expired_connection_is_kept() {
        use super::super::transport::{ForceDetachedRefusal, OccupiedRefusal};
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        let occupied = || {
            anyhow::Error::new(OccupiedRefusal {
                holder: Some(43),
                server: Some(5),
            })
        };
        let mut remote = Remote::new();
        let mut late = |expired: bool, error: anyhow::Error| {
            let ticket = ConnectionTicket(1);
            let token = remote.begin_attempt(Some(9), Some(target.clone())).unwrap();
            remote.hold_connecting(ticket, token);
            if expired {
                remote.expect_late_refusal(ticket, 9, target.clone());
            }
            remote.cancel_connection(ticket);
            remote.send_failure(ticket, error);
            remote.collect_connections();
            assert!(remote.pending_connections.is_empty());
            assert!(remote.expired_connections.is_empty());
            remote.take_late_refusals()
        };
        let kept = late(true, occupied());
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].row, &kept[0].target), (9, &target));
        assert!(!kept[0].force_detached);
        assert_eq!(
            kept[0].origin,
            FailureOrigin::Occupied {
                holder: Some(43),
                server: Some(5),
            }
        );
        let kept = late(true, anyhow::Error::new(ForceDetachedRefusal));
        assert!(matches!(kept.as_slice(), [refusal] if refusal.force_detached));
        assert!(late(true, anyhow::anyhow!("workspace attach rejected: busy")).is_empty());
        assert!(late(false, occupied()).is_empty());
    }

    /// 점유 거절만 받기로 하고 버린 연결은 점유 거절만 남기고 강제 해제는 버린다.
    #[test]
    fn an_occupied_only_connection_keeps_no_force_detach() {
        use super::super::transport::{ForceDetachedRefusal, OccupiedRefusal};
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        let mut remote = Remote::new();
        let mut late = |error: anyhow::Error| {
            let ticket = ConnectionTicket(1);
            let token = remote.begin_attempt(Some(9), Some(target.clone())).unwrap();
            remote.hold_connecting(ticket, token);
            remote.expect_late_occupied_refusal(ticket, 9, target.clone());
            remote.cancel_connection(ticket);
            remote.send_failure(ticket, error);
            remote.collect_connections();
            assert!(remote.expired_connections.is_empty());
            remote.take_late_refusals()
        };
        let kept = late(anyhow::Error::new(OccupiedRefusal {
            holder: Some(43),
            server: Some(5),
        }));
        assert!(matches!(kept.as_slice(), [refusal] if !refusal.force_detached));
        assert!(late(anyhow::Error::new(ForceDetachedRefusal)).is_empty());
    }

    /// 재연결 시간이 지나 버린 연결이 늦게 성공하면 연결을 회수하고 거절 없이 그 링크만 남긴다.
    #[test]
    fn a_late_success_of_an_expired_connection_is_released_and_leaves_its_link() {
        let (refusals, links, expected) = late_success(None, |_| {});
        assert!(refusals.is_empty());
        assert_eq!(links, [expected]);
    }

    /// 버린 연결이 늦게 성공해도 그 행의 늦은 결과를 잊었으면 링크를 남기지 않는다.
    #[test]
    fn a_late_success_of_a_forgotten_row_leaves_no_link() {
        let (refusals, links, _) = late_success(None, |remote| remote.forget_late_refusals(9));
        assert!(refusals.is_empty());
        assert!(links.is_empty());
    }

    /// 재연결 시간이 지나 버린 연결이 답을 받지 못하고 끝나면 그 링크가 남는다. 행의 늦은 결과를 잊으면 이미 온 것과
    /// 아직 오지 않은 것 모두 사라진다. 같은 대상에 연결이 설치되면 자동이든 명시적이든 최신이 아니라고 표시한다.
    /// 새 연결에 밀려 버린 시도의 링크는 남기지 않는다.
    #[test]
    fn a_late_unanswered_link_of_an_expired_connection_is_kept() {
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        let link = ResumeClaim {
            client: 44,
            instance: 5,
            explicit: false,
        };
        let install = |explicit| {
            let target = target.clone();
            move |remote: &mut Remote| remote.forget_late_refusals_of_target(&target, explicit)
        };
        type Change<'a> = Box<dyn Fn(&mut Remote) + 'a>;
        let cases: [(&str, Change<'_>, Option<bool>); 5] = [
            ("nothing", Box::new(|_| {}), Some(false)),
            ("automatic install", Box::new(install(false)), Some(true)),
            ("explicit install", Box::new(install(true)), Some(true)),
            (
                "row",
                Box::new(|remote| remote.forget_late_refusals(9)),
                None,
            ),
            (
                "other row",
                Box::new(|remote| remote.forget_late_refusals(10)),
                Some(false),
            ),
        ];
        for (name, change, superseded) in cases {
            for change_first in [true, false] {
                let mut remote = Remote::new();
                let ticket = ConnectionTicket(1);
                let token = remote.begin_attempt(Some(9), Some(target.clone())).unwrap();
                remote.hold_connecting(ticket, token);
                remote.expect_late_refusal(ticket, 9, target.clone());
                remote.cancel_connection(ticket);
                if change_first {
                    change(&mut remote);
                }
                remote.send_failure(
                    ticket,
                    super::super::transport::UnansweredLink::dropped(link),
                );
                remote.collect_connections();
                if !change_first {
                    change(&mut remote);
                }
                let expected: Vec<LateLink> = superseded
                    .map(|superseded| LateLink {
                        row: 9,
                        target: target.clone(),
                        link,
                        superseded,
                    })
                    .into_iter()
                    .collect();
                assert_eq!(remote.take_late_links(), expected, "{name} {change_first}");
                assert!(remote.take_late_refusals().is_empty(), "{name}");
            }
        }

        let mut remote = Remote::new();
        let ticket = ConnectionTicket(1);
        let token = remote.begin_attempt(Some(9), Some(target.clone())).unwrap();
        remote.hold_connecting(ticket, token);
        remote.expect_late_occupied_refusal(ticket, 9, target);
        remote.cancel_connection(ticket);
        remote.send_failure(
            ticket,
            super::super::transport::UnansweredLink::dropped(link),
        );
        remote.collect_connections();
        assert!(remote.take_late_links().is_empty(), "an outdated attempt");
    }

    /// 번호를 받은 뒤 닫개를 등록하기 전에 재연결 시간이 지나 버린 연결도 그 링크를 남긴다. 문구는 취소 문구 그대로다.
    /// 서버 인스턴스를 읽지 못한 링크는 남기지 않는다.
    #[test]
    fn a_link_retired_between_its_ack_and_the_closer_is_kept() {
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        for (peer, instance) in [
            ("0000000000000000000000000000000a", Some(0xa)),
            ("fake-remote-tasty", None),
        ] {
            let mut remote = Remote::new();
            let ticket = ConnectionTicket(1);
            let token = remote.begin_attempt(Some(9), Some(target.clone())).unwrap();
            remote.hold_connecting(ticket, token.clone());
            remote.expect_late_refusal(ticket, 9, target.clone());
            let (error, client) =
                super::super::transport::tests::retired_after_the_ack(peer, &token, || {
                    remote.cancel_connection(ticket);
                });
            let link = instance.map(|instance| ResumeClaim {
                client,
                instance,
                explicit: false,
            });
            assert_eq!(
                error.to_string(),
                super::super::outbound::ATTEMPT_RETIRED,
                "{peer}"
            );
            let failure = ConnectFailure::from_error(error);
            assert_eq!(failure.unanswered, link, "{peer}");
            assert_eq!(
                failure.message,
                super::super::outbound::ATTEMPT_RETIRED,
                "{peer}"
            );
            assert_eq!(failure.origin, FailureOrigin::Message, "{peer}");
            assert!(!failure.force_detached, "{peer}");

            remote
                .connection_tx
                .send(ConnectionOutcome {
                    ticket,
                    result: Err(failure),
                })
                .unwrap();
            remote.collect_connections();
            let expected: Vec<LateLink> = link
                .map(|link| LateLink {
                    row: 9,
                    target: target.clone(),
                    link,
                    superseded: false,
                })
                .into_iter()
                .collect();
            assert_eq!(remote.take_late_links(), expected, "{peer}");
            assert!(remote.take_late_refusals().is_empty(), "{peer}");
        }
    }

    /// 재연결 시간이 지나 버린 연결이 준비된 뒤 서버가 강제로 끊은 것이면 강제 해제와 그 링크를 남기고 연결을 회수한다.
    #[test]
    fn a_late_success_that_was_already_forced_is_kept_as_a_force_detach() {
        let notice = serde_json::json!({"event": "force_detached", "reason": "yielded"});
        let (kept, links, expected) = late_success(Some(notice), |_| {});
        assert_eq!(links, [expected]);
        assert!(
            matches!(kept.as_slice(), [late] if late.force_detached && late.row == 9),
            "{kept:?}"
        );
    }

    /// 만료로 버린 연결이 뒤늦게 준비된 채 도착했을 때 남는 거절과 링크, 그리고 그 연결의 링크. `notice`가 있으면
    /// 서버가 그 통지를 보내 전송이 강제 끊김으로 확정된 뒤에 도착한다. `before`는 버린 뒤 도착하기 전에 할 일이다.
    /// 어느 쪽이든 연결은 회수된다.
    fn late_success(
        notice: Option<serde_json::Value>,
        before: impl FnOnce(&mut Remote),
    ) -> (Vec<LateRefusal>, Vec<LateLink>, LateLink) {
        let forced = notice.is_some();
        let (endpoint, peer) = super::super::transport::tests::serve_attach(
            std::time::Duration::from_secs(30),
            move |peer| {
                peer.control(&serde_json::json!({
                    "event": "attached_workspace", "name": "remote", "tree": null, "surfaces": [],
                }));
                if let Some(notice) = notice {
                    peer.control(&notice);
                }
                peer
            },
        );
        let mut remote = Remote::new();
        let ticket = ConnectionTicket(1);
        let token = remote.begin_attempt(Some(9), None).unwrap();
        let mut prepared = PreparedConnection::connect(
            token.clone(),
            endpoint,
            3,
            &Default::default(),
            std::sync::Arc::new(|| {}),
            |_| None,
            std::time::Duration::from_secs(30),
        )
        .unwrap();
        let _peer = peer.join().unwrap();
        let receipt = prepared.transport.workers.receipt();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(
            !forced
                || tasty_utils::test_wait::holds_by(until, || {
                    prepared.transport.end.settled() == Some(EndReason::Forced)
                }),
            "the connection never got forced"
        );
        remote.hold_connecting(ticket, token);
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        // 시험 상대의 인스턴스 ID는 16진수가 아니라 읽히지 않는다.
        prepared.server_instance = Some(5);
        let expected = LateLink {
            row: 9,
            target: target.clone(),
            link: ResumeClaim {
                client: prepared.client_id,
                instance: 5,
                explicit: false,
            },
            superseded: false,
        };
        remote.expect_late_refusal(ticket, 9, target);
        remote.cancel_connection(ticket);
        before(&mut remote);
        remote.send_prepared(ticket, prepared);
        remote.collect_connections();
        let kept = (
            remote.take_late_refusals(),
            remote.take_late_links(),
            expected,
        );
        assert!(remote.pending_connections.is_empty());
        assert!(tasty_utils::test_wait::holds_by(
            std::time::Instant::now() + std::time::Duration::from_secs(10),
            || receipt.is_done()
        ));
        kept
    }

    /// 행의 늦은 거절을 잊으면 이미 온 것과 아직 오지 않은 것이 모두 사라지고, 다른 행의 것은 남는다.
    #[test]
    fn forgetting_a_row_drops_its_late_refusals_only() {
        use super::super::transport::OccupiedRefusal;
        let refusal = || {
            anyhow::Error::new(OccupiedRefusal {
                holder: None,
                server: None,
            })
        };
        let mut remote = Remote::new();
        for (ticket, row) in [(1, 9), (2, 9), (3, 10)] {
            let ticket = ConnectionTicket(ticket);
            let token = remote.begin_attempt(None, None).unwrap();
            remote.hold_connecting(ticket, token);
            let target = tasty_attach_client::TargetKey {
                profile: "host".into(),
                remote_workspace: row,
            };
            remote.expect_late_refusal(ticket, row, target);
            remote.cancel_connection(ticket);
        }
        remote.forget_late_refusals(10);
        remote.send_failure(ConnectionTicket(3), refusal());
        remote.send_failure(ConnectionTicket(1), refusal());
        remote.collect_connections();
        assert_eq!(remote.late_refusals.len(), 1);
        remote.forget_late_refusals(9);
        assert!(remote.take_late_refusals().is_empty());
    }

    /// 명시적 연결은 그때까지 버린 같은 대상의 시도에만 남고, 다른 대상과 그 뒤에 버린 시도에는 남지 않는다.
    #[test]
    fn an_explicit_connect_is_noted_on_the_earlier_refusals_of_its_target() {
        use super::super::transport::ForceDetachedRefusal;
        let target = |remote_workspace| tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace,
        };
        let mut remote = Remote::new();
        let expire = |remote: &mut Remote, ticket, workspace| {
            let ticket = ConnectionTicket(ticket);
            let token = remote.begin_attempt(None, None).unwrap();
            remote.hold_connecting(ticket, token);
            remote.expect_late_refusal(ticket, 9, target(workspace));
            remote.cancel_connection(ticket);
        };
        let refuse = |remote: &mut Remote, tickets: &[u64]| {
            for ticket in tickets {
                let refusal = anyhow::Error::new(ForceDetachedRefusal);
                remote.send_failure(ConnectionTicket(*ticket), refusal);
            }
            remote.collect_connections();
        };
        let noted = |remote: &mut Remote| -> Vec<bool> {
            let late = remote.take_late_refusals();
            late.iter()
                .map(|late| late.explicit_since.contains(&10))
                .collect()
        };
        for (ticket, workspace) in [(1, 3), (2, 4)] {
            expire(&mut remote, ticket, workspace);
        }
        refuse(&mut remote, &[1, 2]);
        remote.note_explicit_connect(10, &target(3));
        assert_eq!(noted(&mut remote), [true, false], "already collected");

        for (ticket, workspace) in [(3, 3), (4, 4)] {
            expire(&mut remote, ticket, workspace);
        }
        remote.note_explicit_connect(10, &target(3));
        expire(&mut remote, 5, 3);
        refuse(&mut remote, &[3, 4, 5]);
        assert_eq!(
            noted(&mut remote),
            [true, false, false],
            "not collected yet"
        );
    }

    /// 명시적 연결이 설치돼 대상의 늦은 거절을 잊으면 어느 행의 것이든 이미 온 것과 아직 오지 않은 것이 사라진다. 다른 대상의 것과, 그
    /// 뒤에 버린 시도의 것은 남는다.
    #[test]
    fn forgetting_a_target_drops_the_late_refusals_of_all_its_rows() {
        use super::super::transport::ForceDetachedRefusal;
        let target = |remote_workspace| tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace,
        };
        let expire = |remote: &mut Remote, ticket, row, workspace| {
            let ticket = ConnectionTicket(ticket);
            let token = remote.begin_attempt(None, None).unwrap();
            remote.hold_connecting(ticket, token);
            remote.expect_late_refusal(ticket, row, target(workspace));
            remote.cancel_connection(ticket);
        };
        let refuse = |remote: &mut Remote, tickets: &[u64]| {
            for ticket in tickets {
                let refusal = anyhow::Error::new(ForceDetachedRefusal);
                remote.send_failure(ConnectionTicket(*ticket), refusal);
            }
            remote.collect_connections();
        };
        let kept = |remote: &mut Remote| -> Vec<(u32, u32)> {
            let late = remote.take_late_refusals();
            late.iter()
                .map(|late| (late.row, late.target.remote_workspace))
                .collect()
        };
        let mut remote = Remote::new();

        for (ticket, row, workspace) in [(1, 9, 3), (2, 10, 3), (3, 11, 4)] {
            expire(&mut remote, ticket, row, workspace);
        }
        refuse(&mut remote, &[1, 2, 3]);
        remote.forget_late_refusals_of_target(&target(3), true);
        assert_eq!(kept(&mut remote), [(11, 4)], "already collected");

        for (ticket, row, workspace) in [(4, 9, 3), (5, 10, 3), (6, 11, 4)] {
            expire(&mut remote, ticket, row, workspace);
        }
        remote.forget_late_refusals_of_target(&target(3), true);
        expire(&mut remote, 7, 9, 3);
        refuse(&mut remote, &[4, 5, 6, 7]);
        assert_eq!(kept(&mut remote), [(11, 4), (9, 3)], "not collected yet");
    }

    /// 명시적 연결이 설치돼 대상의 늦은 거절을 잊어도 점유 거절만 받기로 한 시도의 것은 이미 온 것과 아직 오지 않은 것 모두 남고, 재연결
    /// 시간이 지나 버린 시도의 것은 사라진다. 행의 늦은 거절을 잊으면 둘 다 사라진다.
    #[test]
    fn forgetting_a_target_keeps_the_occupied_only_refusals() {
        use super::super::transport::OccupiedRefusal;
        const TIMED_OUT: u32 = 9;
        const OUTDATED: u32 = 10;
        let target = tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace: 3,
        };
        let drop_both = |remote: &mut Remote, tickets: [u64; 2]| {
            let [timed_out, outdated] = tickets.map(ConnectionTicket);
            for ticket in [timed_out, outdated] {
                let token = remote.begin_attempt(None, None).unwrap();
                remote.hold_connecting(ticket, token);
            }
            remote.expect_late_refusal(timed_out, TIMED_OUT, target.clone());
            remote.expect_late_occupied_refusal(outdated, OUTDATED, target.clone());
            remote.cancel_connection(timed_out);
            remote.cancel_connection(outdated);
        };
        let refuse = |remote: &mut Remote, tickets: [u64; 2]| {
            for ticket in tickets {
                let refusal = anyhow::Error::new(OccupiedRefusal {
                    holder: Some(43),
                    server: Some(5),
                });
                remote.send_failure(ConnectionTicket(ticket), refusal);
            }
            remote.collect_connections();
        };
        let kept = |remote: &mut Remote| -> Vec<u32> {
            let late = remote.take_late_refusals();
            late.iter().map(|late| late.row).collect()
        };
        let mut remote = Remote::new();

        drop_both(&mut remote, [1, 2]);
        refuse(&mut remote, [1, 2]);
        assert_eq!(remote.late_refusals.len(), 2);
        remote.forget_late_refusals_of_target(&target, true);
        assert_eq!(kept(&mut remote), [OUTDATED], "already collected");

        drop_both(&mut remote, [3, 4]);
        remote.forget_late_refusals_of_target(&target, true);
        refuse(&mut remote, [3, 4]);
        assert_eq!(kept(&mut remote), [OUTDATED], "not collected yet");

        drop_both(&mut remote, [5, 6]);
        remote.forget_late_refusals(OUTDATED);
        refuse(&mut remote, [5, 6]);
        assert_eq!(kept(&mut remote), [TIMED_OUT], "the row forgets its own");
    }

    /// 자동 연결이 설치되면 대상의 늦은 거절 가운데 강제 해제만 사라지고 점유 거절은 이미 온 것과 아직 오지 않은 것
    /// 모두 남는다. 다른 대상의 것은 그대로다. 그 뒤 명시적 연결이 설치되면 재연결 시간이 지나 버린 시도의 점유
    /// 거절도 사라지고, 새 연결에 밀려 버린 시도의 것은 남는다.
    #[test]
    fn an_automatic_install_drops_only_the_late_force_detaches_of_its_target() {
        use super::super::transport::{ForceDetachedRefusal, OccupiedRefusal};
        const OUTDATED: u32 = 12;
        let target = |remote_workspace| tasty_attach_client::TargetKey {
            profile: "host".into(),
            remote_workspace,
        };
        // 행 9·10은 대상 3의, 11은 대상 4의 만료된 시도고 12는 대상 3의 새 연결에 밀린 시도다. 10·11이 강제 해제다.
        let drop_all = |remote: &mut Remote, first: u64| {
            for (offset, row, workspace) in [(0, 9, 3), (1, 10, 3), (2, 11, 4), (3, OUTDATED, 3)] {
                let ticket = ConnectionTicket(first + offset);
                let token = remote.begin_attempt(None, None).unwrap();
                remote.hold_connecting(ticket, token);
                if row == OUTDATED {
                    remote.expect_late_occupied_refusal(ticket, row, target(workspace));
                } else {
                    remote.expect_late_refusal(ticket, row, target(workspace));
                }
                remote.cancel_connection(ticket);
            }
        };
        let refuse = |remote: &mut Remote, first: u64| {
            for offset in 0..4 {
                let refusal = if matches!(offset, 1 | 2) {
                    anyhow::Error::new(ForceDetachedRefusal)
                } else {
                    anyhow::Error::new(OccupiedRefusal {
                        holder: Some(43),
                        server: Some(5),
                    })
                };
                remote.send_failure(ConnectionTicket(first + offset), refusal);
            }
            remote.collect_connections();
        };
        let kept = |remote: &mut Remote| -> Vec<u32> {
            let late = remote.take_late_refusals();
            late.iter().map(|late| late.row).collect()
        };
        for (installs, expected) in [
            (vec![false], vec![9, 11, OUTDATED]),
            (vec![false, false], vec![9, 11, OUTDATED]),
            (vec![false, true], vec![11, OUTDATED]),
        ] {
            let mut remote = Remote::new();
            drop_all(&mut remote, 1);
            refuse(&mut remote, 1);
            for explicit in &installs {
                remote.forget_late_refusals_of_target(&target(3), *explicit);
            }
            assert_eq!(kept(&mut remote), expected, "collected before {installs:?}");

            drop_all(&mut remote, 5);
            for explicit in &installs {
                remote.forget_late_refusals_of_target(&target(3), *explicit);
            }
            refuse(&mut remote, 5);
            assert_eq!(kept(&mut remote), expected, "collected after {installs:?}");
        }
    }
}
