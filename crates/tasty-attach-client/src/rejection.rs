use crate::refusal::RowNoticeKind;

/// 서버가 workspace attach를 거절했을 때 연결 오류의 머리. 뒤에 서버의 거절 사유가 붙는다.
pub const ATTACH_REJECTED: &str = "workspace attach rejected: ";

/// 대상을 다른 연결이 점유하고 있어 거절한 사유.
pub const REJECTED_OCCUPIED: &str = "already_attached";

/// 서버가 다시 mirror할 수 없는 대상(mirror workspace나 그 surface)이라 거절한 사유.
pub const REJECTED_MIRROR_WORKSPACE: &str = "mirror_workspace";

/// 상대 Tasty와 판이 맞지 않아 연결하지 않은 사유. 다시 시도해도 같다.
pub const REJECTED_INCOMPATIBLE: &str = "incompatible";

/// 상대가 이 인스턴스 자신이라 연결하지 않은 사유(handshake가 판정). 다시 시도해도 같다.
pub const REJECTED_SELF: &str = "self_attach";

/// 목록 조회·생성 때 본 상대와 attach handshake 상대가 달라 연결하지 않은 사유(`TargetChanged`).
/// 같은 프로필로 다시 걸어도 같다.
pub const REJECTED_TARGET_CHANGED: &str = "target_changed";

/// 서버가 연결을 준비하는 동안(첫 Control 전) 점유를 강제로 풀어 거절한 사유. 연결된 뒤의 `force_detached`
/// 통지와 같이 다루어 명시적 연결 전까지 다시 붙지 않는다.
pub const REJECTED_FORCE_DETACHED: &str = tasty_attach_protocol::ATTACH_REJECTED_FORCE_DETACHED;

/// 첫 Control에서 읽은 강제 해제 거절([`REJECTED_FORCE_DETACHED`], 이전 서버의 첫 `force_detached` 포함).
/// 문구는 다른 거절과 같은 꼴(`workspace attach rejected: force_detached`)이지만, 강제 끊김으로 다룰지는
/// 문구가 아니라 이 오류가 원인 사슬에 있는지로 정한다([`is_force_detached_refusal`]). 예상 밖 이벤트의
/// 이름처럼 상대가 보낸 문자열이 같은 문구를 담아도 강제 끊김이 아니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForceDetachedRefusal;

impl std::fmt::Display for ForceDetachedRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{ATTACH_REJECTED}{REJECTED_FORCE_DETACHED}")
    }
}

impl std::error::Error for ForceDetachedRefusal {}

/// 연결 오류의 원인 사슬에 첫 Control에서 읽은 강제 해제 거절이 있는지.
pub fn is_force_detached_refusal(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| cause.is::<ForceDetachedRefusal>())
}

/// 첫 Control에서 읽은 점유 거절(`already_attached`). 다른 거절과 같은 꼴의 문구를 내지만, 점유 거절로
/// 다룰지는 문구가 아니라 이 오류가 원인 사슬에 있는지로 정한다([`occupied_refusal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OccupiedRefusal {
    /// 점유한 연결의 번호. 서버의 표시 점유처럼 연결이 아니거나 이전 서버면 없다.
    pub holder: Option<u32>,
    /// 거절한 서버의 인스턴스. 번호는 이 인스턴스 안에서만 뜻이 있다. 링크를 연 쪽이 채운다.
    pub server: Option<u128>,
}

impl std::fmt::Display for OccupiedRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{ATTACH_REJECTED}{REJECTED_OCCUPIED}")?;
        match self.holder {
            Some(holder) => write!(f, " (holder {holder})"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for OccupiedRefusal {}

/// 연결 오류의 원인 사슬에 있는 점유 거절.
pub fn occupied_refusal(error: &anyhow::Error) -> Option<OccupiedRefusal> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<OccupiedRefusal>())
        .copied()
}

/// 연결 오류 문자열에서 서버의 거절 사유를 읽는다. 서버 거절이 아니면 `None`이다.
pub fn attach_rejection_reason(error: &str) -> Option<&str> {
    let (_, rest) = error.split_once(ATTACH_REJECTED)?;
    rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .filter(|reason| !reason.is_empty())
}

/// 연결을 거절한 사유 가운데 다시 시도해도 같은 것(서버의 거절과, 이쪽이 handshake 뒤 판정한 대상 변경).
/// 점유 거절은 문구로 읽지 않는다([`occupied_refusal`]). 그 밖의 실패는 `None`이다.
pub fn connect_failure_kind(error: &str) -> Option<RowNoticeKind> {
    match attach_rejection_reason(error)? {
        "workspace_not_found" => Some(RowNoticeKind::RemoteWorkspaceMissing),
        REJECTED_MIRROR_WORKSPACE => Some(RowNoticeKind::MirrorChain),
        REJECTED_INCOMPATIBLE => Some(RowNoticeKind::Incompatible),
        REJECTED_TARGET_CHANGED => Some(RowNoticeKind::TargetChanged),
        // 연결의 handshake가 상대를 이 인스턴스 자신으로 판정했다(SSH 너머의 자기 자신).
        REJECTED_SELF => Some(RowNoticeKind::SelfInstance),
        _ => None,
    }
}
