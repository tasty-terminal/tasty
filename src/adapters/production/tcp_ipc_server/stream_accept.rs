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
}

impl RemoteAccept {
    pub(crate) fn new(
        key: remote_link::DeviceKey,
        token: tasty_ipc::connection_record::ConnectionToken,
        hub: StreamHub,
    ) -> Self {
        Self {
            config: remote_link::accept_config(key, token, Arc::new(TastyDomain { hub })),
        }
    }

    /// 이 연결의 설정. 시간 제한은 연결을 받은 때의 설정값이다. clone은 bulk 자격 장부와 동시
    /// handshake 상한을 공유한다.
    pub(crate) fn config_for(&self, timeout: std::time::Duration) -> AcceptConfig {
        self.config
            .clone()
            .with_timeouts(remote_link::link_timeouts(timeout))
    }
}

/// tasty의 attach 도메인 검사.
struct TastyDomain {
    hub: StreamHub,
}

/// attach 링크의 grant: workspace attach면 그 workspace ID(LE 4바이트), 아니면 비어 있다.
fn workspace_grant(target: AttachTarget) -> Vec<u8> {
    match target {
        AttachTarget::Workspace(id) => id.to_le_bytes().to_vec(),
        AttachTarget::Surface(_) | AttachTarget::None => Vec::new(),
    }
}

impl DomainPolicy for TastyDomain {
    fn accept_attach(&self, request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        let target = AttachTarget::parse(request.ext())?;
        Ok(DomainAccept {
            client_id: Some(self.hub.alloc_id()),
            grant: workspace_grant(target),
            ..DomainAccept::default()
        })
    }

    /// bulk는 부모가 workspace attach이고 같은 workspace로 갈 때만 받는다. 저장 허가(그 workspace의
    /// holder인지)는 전송 시작·commit 때 지금처럼 다시 본다.
    fn accept_bulk(&self, request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        let workspace = remote_link::parse_bulk_ext(request.ext())
            .ok_or_else(|| DomainReject::new(remote_link::NO_TARGET))?;
        if request.grant() != workspace.to_le_bytes() {
            return Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT));
        }
        Ok(DomainAccept::default())
    }

    /// 요청 채널은 다음 단계에서 받는다.
    fn accept_request(&self, _peer: &PeerInfo) -> Result<(), DomainReject> {
        Err(DomainReject::new(remote_link::REQUEST_UNSUPPORTED))
    }
}
