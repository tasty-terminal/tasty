//! 저장된 원격 행을 연결하지 못한 이유의 안내를 정리하고 각 창에 넘긴다.
//! 안내 자체는 `tasty_remote::refusal::Refusals`가 보관한다.

use std::collections::HashMap;

use tasty_remote::refusal::RowNoticeKind;

use crate::adapters::ui::notices::attach_notice::AttachNoticeView;
use crate::app::App;
use crate::view::ui::View as _;

/// 행이 가리키는 attach 프로필이 없다. 해석 실패 가운데 이것만 안내 이유가 따로 있다.
#[derive(Debug)]
pub(super) struct ProfileNotFound(pub(super) String);

impl std::fmt::Display for ProfileNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::t_fmt("cli.remote_profile.not_found", &self.0))
    }
}

impl std::error::Error for ProfileNotFound {}

/// 엔드포인트 해석 실패 이유. 자기 자신 거절은 이 경로로 오지 않는다(연결 실패의 `self_attach`).
/// SSH 포트 발견과 터널의 대상 불일치는 `Unresolved`다.
pub(super) fn resolve_failure_kind(error: &anyhow::Error) -> RowNoticeKind {
    if error.downcast_ref::<ProfileNotFound>().is_some() {
        RowNoticeKind::ProfileMissing
    } else if tasty_ipc::remote_link::is_incompatible(error) {
        RowNoticeKind::Incompatible
    } else {
        RowNoticeKind::Unresolved
    }
}

/// 재연결 중 해석 실패 가운데 재연결을 이어 가면서 행 안내로 남길 것(프로필 없음). 다시 시도해도
/// 같은 실패는 이것 말고도 비호환(숫자 포트만 발견)과 SSH 대상 불일치가 있지만, 그 둘은 영구
/// 실패라 `on_reconnect_attempt_failed` 가 안내를 남기고 행을 바로 끊긴 행으로 둔다.
/// 연결 지점 준비 실패는 일시적일 수 있어 남기지 않는다. 남기면 재연결 중인 행에 이유 표지가
/// 붙고, 시간 창이 끝난 뒤의 팝업도 재연결 포기 대신 연결 실패로 그려진다.
pub(super) fn reconnect_keeps_resolve_notice(kind: &RowNoticeKind) -> bool {
    matches!(kind, RowNoticeKind::ProfileMissing)
}

pub(crate) use tasty_remote::transport::connect_failure_kind;

/// 실패의 행 안내 이유. 라이브러리 실패는 그 분류가 든 안내(비호환·이 인스턴스 자신)만, 점유 거절은 그
/// 타입으로, 그 밖의 실패는
/// 문구의 서버 거절 사유([`connect_failure_kind`])로 정한다. 없으면 `None`이다.
pub(crate) fn failure_notice(
    err: &anyhow::Error,
    origin: tasty_remote::pending_connection::FailureOrigin,
) -> Option<RowNoticeKind> {
    match origin {
        tasty_remote::pending_connection::FailureOrigin::Library { notice, .. } => notice,
        tasty_remote::pending_connection::FailureOrigin::Occupied { .. } => {
            Some(RowNoticeKind::Occupied)
        }
        tasty_remote::pending_connection::FailureOrigin::Message => {
            connect_failure_kind(&err.to_string())
        }
    }
}

impl App {
    /// 닫혔거나 연결 대상이 바뀐 행의 안내를 지우고, 세대가 바뀐 창에 남은 안내를 넘긴다.
    /// 창과 parked engine의 행을 모두 본다.
    pub(super) fn sync_row_notices(&mut self) {
        if !self.remote.refusals.notices().is_empty() {
            let live: HashMap<u32, tasty_model::RemoteBinding> = self
                .engines()
                .sessions()
                .flat_map(|(_, engine)| {
                    engine
                        .workspaces()
                        .into_iter()
                        .filter_map(|ws| ws.remote_row.clone().map(|b| (ws.id, b)))
                        .collect::<Vec<_>>()
                })
                .collect();
            self.remote
                .refusals
                .retain_current_notices(|row| live.get(&row));
        }
        let generation = self.remote.refusals.notice_generation();
        let notices: HashMap<u32, AttachNoticeView> = self
            .remote
            .refusals
            .notices()
            .into_iter()
            .map(|(anchor, notice)| (anchor, AttachNoticeView { kind: notice.kind }))
            .collect();
        for (_, main, _) in self.engines_mut().window_pairs() {
            if main.state.attach_notices.generation() == Some(generation) {
                continue;
            }
            if main
                .state
                .attach_notices
                .replace(generation, notices.clone())
            {
                main.mark_dirty();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_profile_has_its_own_reason_and_other_failures_are_unresolved() {
        let missing = anyhow::Error::new(ProfileNotFound("prod-web".into()));
        assert_eq!(
            resolve_failure_kind(&missing),
            RowNoticeKind::ProfileMissing
        );
        let tunnel = anyhow::anyhow!("ssh: connect to host build-eu port 22: timed out");
        assert_eq!(resolve_failure_kind(&tunnel), RowNoticeKind::Unresolved);
        let port_only = anyhow::Error::new(tasty_ipc::remote_link::LinkError::port_only())
            .context("remote record lookup");
        assert_eq!(
            resolve_failure_kind(&port_only),
            RowNoticeKind::Incompatible
        );
    }

    #[test]
    fn a_server_rejection_that_will_repeat_has_its_own_reason() {
        let rejected = |reason: &str| {
            format!(
                "{}{reason} (holder 3)",
                tasty_remote::transport::ATTACH_REJECTED
            )
        };
        // 점유 거절은 타입으로만 읽는다. 같은 문구를 담은 다른 오류는 점유 안내가 아니다.
        let occupied = anyhow::Error::new(tasty_remote::transport::OccupiedRefusal {
            holder: Some(3),
            server: None,
        });
        assert_eq!(occupied.to_string(), rejected("already_attached"));
        let notice = |error: &anyhow::Error| {
            failure_notice(
                error,
                tasty_remote::pending_connection::FailureOrigin::of(error),
            )
        };
        assert_eq!(notice(&occupied), Some(RowNoticeKind::Occupied));
        assert_eq!(
            notice(&occupied.context("attach handshake")),
            Some(RowNoticeKind::Occupied)
        );
        assert_eq!(notice(&anyhow::anyhow!(rejected("already_attached"))), None);
        assert_eq!(
            connect_failure_kind(&rejected("workspace_not_found")),
            Some(RowNoticeKind::RemoteWorkspaceMissing)
        );
        assert_eq!(
            connect_failure_kind(&rejected("mirror_workspace")),
            Some(RowNoticeKind::MirrorChain)
        );
        assert_eq!(
            connect_failure_kind(&tasty_remote::transport::incompatible_message()),
            Some(RowNoticeKind::Incompatible)
        );
        let itself = anyhow::Error::new(tasty_ipc::remote_link::LinkError::from(
            tasty_ipc::remote_link::HandshakeError::SelfAttach,
        ));
        assert_eq!(
            connect_failure_kind(&tasty_remote::transport::self_attach_message(&itself)),
            Some(RowNoticeKind::SelfInstance)
        );
        assert_eq!(connect_failure_kind("connection refused"), None);
    }

    /// Given 판이 맞지 않는 상대, When run 결과·토스트 문구를 만들면, Then 행 안내와 같은 비호환 문장이고
    /// 내부 사유 코드와 라이브러리 오류 전문은 들어가지 않는다. 라이브러리 실패의 문구에 든 상대 설명은
    /// 서버 거절 사유로 읽지 않는다(대조: 같은 문구가 라이브러리 오류가 아니면 체인 문장이 된다).
    #[test]
    fn shown_attach_failures_use_the_user_notice_and_ignore_peer_text() {
        use crate::app::attach::attach_client::pending::{
            describe_attach_error, incompatible_text,
        };
        use tasty_remote::pending_connection::FailureOrigin;
        let notice = incompatible_text("rv");
        let incompatible = FailureOrigin::Library {
            permanent: true,
            notice: Some(RowNoticeKind::Incompatible),
        };
        let shown = describe_attach_error(
            &tasty_remote::transport::incompatible_message(),
            incompatible,
            Some(3),
            Some("rv"),
        );
        assert_eq!(shown, notice);
        assert!(
            !shown.contains(tasty_remote::transport::ATTACH_REJECTED),
            "{shown}"
        );
        let port_only = anyhow::Error::new(tasty_ipc::remote_link::LinkError::port_only());
        assert_eq!(
            super::super::resolve_failure_text(&port_only, Some("rv")),
            notice
        );
        let peer_text = format!(
            "handshake refused: busy: {}mirror_workspace",
            tasty_remote::transport::ATTACH_REJECTED
        );
        let passing = FailureOrigin::Library {
            permanent: false,
            notice: None,
        };
        assert_eq!(
            describe_attach_error(&peer_text, passing, Some(3), Some("rv")),
            peer_text
        );
        assert_ne!(
            describe_attach_error(&peer_text, FailureOrigin::Message, Some(3), Some("rv")),
            peer_text
        );
        // 조회한 상대와 다른 인스턴스에 닿아 거절한 연결은 프로필 이름을 넣은 대상 변경 문장이다. 팝업이
        // 넘겨받은 저장 행이면 같은 이유가 행 안내로 남는다.
        let changed = tasty_remote::transport::target_changed_message();
        let shown = describe_attach_error(&changed, FailureOrigin::Message, Some(3), Some("rv"));
        assert_eq!(
            shown,
            crate::i18n::t_fmt("remote.row.reason.target_changed", "rv")
        );
        assert_ne!(shown, changed);
        assert!(shown.contains("rv"), "{shown}");
        assert_eq!(
            connect_failure_kind(&changed),
            Some(RowNoticeKind::TargetChanged)
        );
    }

    /// 재연결 중에는 프로필이 없어진 것만 안내로 남기고 연결 지점 준비 실패는 남기지 않는다.
    #[test]
    fn a_reconnect_keeps_only_a_missing_profile_as_a_notice() {
        let missing = anyhow::Error::new(ProfileNotFound("rv".into()));
        let unresolved = anyhow::anyhow!("IPC read failed");
        assert!(reconnect_keeps_resolve_notice(&resolve_failure_kind(
            &missing
        )));
        assert!(!reconnect_keeps_resolve_notice(&resolve_failure_kind(
            &unresolved
        )));
    }
}
