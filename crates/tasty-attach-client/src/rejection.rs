use crate::refusal::RowNoticeKind;

/// 서버가 workspace attach를 거절했을 때 연결 오류의 머리. 뒤에 서버의 거절 사유가 붙는다.
pub const ATTACH_REJECTED: &str = "workspace attach rejected: ";

/// 서버가 다시 mirror할 수 없는 대상(mirror workspace나 그 surface)이라 거절한 사유.
pub const REJECTED_MIRROR_WORKSPACE: &str = "mirror_workspace";

/// 상대 Tasty와 판이 맞지 않아 연결하지 않은 사유. 다시 시도해도 같다.
pub const REJECTED_INCOMPATIBLE: &str = "incompatible";

/// 상대가 이 인스턴스 자신이라 연결하지 않은 사유(handshake가 판정). 다시 시도해도 같다.
pub const REJECTED_SELF: &str = "self_attach";

/// 목록 조회·생성 때 본 상대와 attach handshake 상대가 달라 연결하지 않은 사유(`TargetChanged`).
/// 같은 프로필로 다시 걸어도 같다.
pub const REJECTED_TARGET_CHANGED: &str = "target_changed";

/// 연결 오류 문자열에서 서버의 거절 사유를 읽는다. 서버 거절이 아니면 `None`이다.
pub fn attach_rejection_reason(error: &str) -> Option<&str> {
    let (_, rest) = error.split_once(ATTACH_REJECTED)?;
    rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .filter(|reason| !reason.is_empty())
}

/// 서버가 점유 거절과 함께 보낸 클라이언트 번호만 읽는다.
pub fn rejected_holder(error: &str) -> Option<u32> {
    error
        .strip_prefix(ATTACH_REJECTED)?
        .strip_prefix("already_attached (holder ")?
        .strip_suffix(')')?
        .parse()
        .ok()
}

/// 연결을 거절한 사유 가운데 다시 시도해도 같은 것(서버의 거절과, 이쪽이 handshake 뒤 판정한 대상 변경).
/// 그 밖의 실패는 `None`이다.
pub fn connect_failure_kind(error: &str) -> Option<RowNoticeKind> {
    match attach_rejection_reason(error)? {
        "already_attached" => Some(RowNoticeKind::Occupied),
        "workspace_not_found" => Some(RowNoticeKind::RemoteWorkspaceMissing),
        REJECTED_MIRROR_WORKSPACE => Some(RowNoticeKind::MirrorChain),
        REJECTED_INCOMPATIBLE => Some(RowNoticeKind::Incompatible),
        REJECTED_TARGET_CHANGED => Some(RowNoticeKind::TargetChanged),
        // 연결의 handshake가 상대를 이 인스턴스 자신으로 판정했다(SSH 너머의 자기 자신).
        REJECTED_SELF => Some(RowNoticeKind::SelfInstance),
        _ => None,
    }
}
