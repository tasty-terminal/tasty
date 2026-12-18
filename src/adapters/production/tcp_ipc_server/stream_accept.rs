//! `stream.open` 첫 줄로 시작한 연결의 handshake v2 수락과 도메인 검사.
//!
//! 라이브러리(`accept_handshake`)가 proto·토큰·서명·자기 자신·역할·bulk 자격을 먼저 검사하고, 그
//! 뒤에만 [`TastyDomain`]을 부른다. 도메인 검사는 대상 해석과 연결 번호 발급만 한다. StreamHub
//! 등록·점유 요청은 성공 ACK가 나간 뒤 연결 스레드가 한다. 그래서 ACK 쓰기 실패·시간 초과로 끝난
//! handshake에는 되돌릴 등록·점유·보류 작업이 없다.

use std::sync::Arc;

use tasty_ipc::remote_link::{
    self, AcceptConfig, AttachRequest, AttachTarget, BulkRequest, DomainAccept, DomainPolicy,
    DomainReject, PeerInfo,
};
use tasty_ipc::stream_hub::StreamHub;

/// 원격 attach 수락 설정. 기기 키와 레코드 토큰이 있을 때만 있다.
#[derive(Clone)]
pub(crate) struct RemoteAccept {
    config: AcceptConfig,
    #[cfg(feature = "gui")]
    offers: Option<std::sync::mpsc::SyncSender<crate::ports::ipc_server::OfferEvent>>,
}

impl RemoteAccept {
    pub(crate) fn new(
        key: remote_link::DeviceKey,
        token: tasty_ipc::connection_record::ConnectionToken,
        hub: StreamHub,
    ) -> Self {
        Self {
            #[cfg(feature = "gui")]
            offers: None,
            config: remote_link::accept_config(key, token, Arc::new(TastyDomain { hub })),
        }
    }

    #[cfg(feature = "gui")]
    pub(super) fn with_offers(
        mut self,
        tx: std::sync::mpsc::SyncSender<crate::ports::ipc_server::OfferEvent>,
        wake: tasty_ipc::server::IpcWaker,
    ) -> Self {
        self.offers = Some(tx.clone());
        self.config = self.config.with_role_proposals(move |proposal| {
            let event =
                crate::ports::ipc_server::OfferEvent::Ask(std::time::Instant::now(), proposal);
            if tx.try_send(event).is_ok() {
                wake();
            }
        });
        self
    }
    #[cfg(feature = "gui")]
    pub(super) fn accept_mirror(&self, link: Box<remote_link::Link>) -> bool {
        self.offers.as_ref().is_some_and(|tx| {
            tx.try_send(crate::ports::ipc_server::OfferEvent::Accepted(link))
                .is_ok()
        })
    }

    /// 이 연결의 설정. 시간 제한은 연결을 받은 때의 설정값이다. clone은 bulk 자격 장부와 동시
    /// handshake 상한을 공유한다.
    pub(crate) fn config_for(&self, timeout: std::time::Duration) -> AcceptConfig {
        self.config.clone().with_timeouts(
            remote_link::link_timeouts(timeout)
                .with_role_proposal_timeout(std::time::Duration::from_secs(60)),
        )
    }
}

/// tasty의 attach 도메인 검사.
struct TastyDomain {
    hub: StreamHub,
}

impl DomainPolicy for TastyDomain {
    fn accept_attach(&self, request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        let target = AttachTarget::parse(request.ext())?;
        let client = self.hub.alloc_id();
        Ok(DomainAccept {
            client_id: Some(client),
            grant: remote_link::attach_grant(target, client),
            ..DomainAccept::default()
        })
    }

    /// bulk는 부모가 workspace attach이고, ext가 부모의 grant와 같은 workspace·부모 연결 번호를 대며,
    /// 그 부모가 아직 이 서버에 등록된 attach 연결일 때만 받는다. 점유는 engine 루프의 상태라 이
    /// 연결 스레드에서 볼 수 없으므로, 부모가 그 workspace의 holder인지는 전송 시작·commit 때
    /// 부모 번호로 대조한다(`TransferOwner::capture`).
    fn accept_bulk(&self, request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        use tasty_ipc::client::stream::reverse;
        if request.parent().holder() == Some(remote_link::Holder::Acceptor) {
            if let Some(target) = remote_link::parse_attach_grant(request.grant())
                && remote_link::parse_bulk_ext(request.ext()) == Some(target)
                && reverse::requested(request.ext(), target)
            {
                return Ok(DomainAccept::default());
            }
            return Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT));
        }
        if reverse::is_reply(request.ext()) {
            return Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT));
        }
        accept_bulk_under(&self.hub, request.ext(), request.grant())
    }

    /// 인증된 요청 채널은 받는다. 메서드 허용 목록은 연결 스레드의 처리기가 갖는다(`request_channel`).
    fn accept_request(&self, _peer: &PeerInfo) -> Result<(), DomainReject> {
        Ok(())
    }
}

/// [`TastyDomain::accept_bulk`]의 판정. `ext`가 대는 workspace·부모 번호가 부모의 `grant`와 같고, 그
/// 부모가 `hub`에 등록된 비-bulk 연결일 때만 받는다. 부모 연결이 끝나면 라이브러리가 bulk 자격을 먼저
/// 거두므로, 등록이 풀린 부모는 그 사이에 겹친 bulk만 이 검사에 닿는다.
fn accept_bulk_under(
    hub: &StreamHub,
    ext: Option<&str>,
    grant: &[u8],
) -> Result<DomainAccept, DomainReject> {
    let target = remote_link::parse_bulk_ext(ext)
        .ok_or_else(|| DomainReject::new(remote_link::NO_TARGET))?;
    let outside = || DomainReject::new(remote_link::BULK_OUTSIDE_PARENT);
    if remote_link::parse_attach_grant(grant) != Some(target) {
        return Err(outside());
    }
    if hub.client_binding(target.parent).is_none() || hub.bulk_binding(target.parent).is_some() {
        return Err(outside());
    }
    Ok(DomainAccept::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Given 부모의 grant와 같은 workspace·부모 번호를 대는 bulk `ext`, When 그 부모가 hub에 등록되지
    /// 않았거나(연결이 끝나 등록이 풀림) bulk 연결로 결속돼 있으면, Then `bulk_outside_parent`로 거절되고,
    /// 등록된 비-bulk 부모일 때만 받는다.
    #[test]
    fn a_bulk_under_a_parent_that_is_gone_or_is_a_bulk_is_refused() {
        let hub = StreamHub::new();
        let parent = hub.alloc_id();
        let grant = remote_link::attach_grant(AttachTarget::Workspace(7), parent);
        let ext = remote_link::bulk_ext(remote_link::BulkTarget {
            workspace: 7,
            parent,
        });
        let refused = |case: &str| match accept_bulk_under(&hub, Some(&ext), &grant) {
            Err(reject) => assert_eq!(reject.code(), remote_link::BULK_OUTSIDE_PARENT, "{case}"),
            Ok(_) => panic!("{case}: accepted"),
        };
        refused("a parent whose registration ended");
        let _sink = hub.register(parent);
        assert!(
            accept_bulk_under(&hub, Some(&ext), &grant).is_ok(),
            "a registered attach parent"
        );
        hub.register_bulk(parent, 7, parent + 1);
        refused("a parent number bound as a bulk");
    }
}
