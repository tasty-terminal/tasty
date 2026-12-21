//! 저장된 원격 행의 사이드바 표지 값. 연결 상태, 실행 수 숨김, 이유 표지 툴팁을 행 뷰에 싣는다.
//! 그리기는 `tasty_sidebar`의 `view::card_status`가 맡는다.

use tasty_remote::refusal::RowNoticeKind;
use tasty_ui_widgets::{RemoteRowReason, RemoteRowState};

use crate::adapters::ui::notices::attach_notice::{AttachNoticeView, AttachNotices};
use crate::runtime::engine::engine_read::EngineRead;
use tasty_sidebar::WorkspaceEntryView;

/// 행 표지(상태어·레일 칩)가 보이는 상태. 아직 화면이 없는 행이라도 이번 실행에서 사용자나 원격 Tasty 가
/// 끊었으면 `disconnected` 다. 연결 팝업의 모양(마지막 화면 위인지)은 이 값이 아니라 연결 상태로 정한다.
pub(crate) fn mark_state(
    state: RemoteRowState,
    view: crate::remote::state::RowView,
) -> RemoteRowState {
    let ended = (view.user_disconnected || view.force_detached) && !view.closed_elsewhere;
    match state {
        RemoteRowState::NotConnected if ended => RemoteRowState::Disconnected,
        state => state,
    }
}

/// 안내 이유를 행 팝업·툴팁의 이유 문장으로 옮긴다.
pub(crate) fn reason_of(kind: RowNoticeKind) -> RemoteRowReason {
    match kind {
        RowNoticeKind::SelfInstance => RemoteRowReason::SelfInstance,
        RowNoticeKind::ProfileMissing => RemoteRowReason::ProfileMissing,
        RowNoticeKind::Unresolved => RemoteRowReason::Endpoint,
        RowNoticeKind::RemoteWorkspaceMissing => RemoteRowReason::WorkspaceMissing,
        RowNoticeKind::Occupied => RemoteRowReason::Occupied,
        RowNoticeKind::MirrorChain => RemoteRowReason::Chain,
        RowNoticeKind::Incompatible => RemoteRowReason::Incompatible,
        RowNoticeKind::TargetChanged => RemoteRowReason::TargetChanged,
    }
}

/// 원격 workspace 칸의 값. 저장 행은 원격 workspace 의 ID 만 기록하므로 그 번호를 보인다.
pub(crate) fn remote_label(binding: &crate::model::RemoteBinding) -> String {
    binding.remote_workspace.to_string()
}

/// 이유 문장. 인자는 이유에 따라 프로필 이름이나 원격 workspace 다.
pub(crate) fn reason_text(
    reason: RemoteRowReason,
    binding: &crate::model::RemoteBinding,
) -> String {
    let arg = if reason.names_profile() {
        binding.profile.clone()
    } else {
        remote_label(binding)
    };
    crate::i18n::t_fmt(reason.key(), &arg)
}

/// 행 툴팁: 무엇인지, 어디를 가리키는지, 이유.
fn row_tip(binding: &crate::model::RemoteBinding, notice: &AttachNoticeView) -> String {
    format!(
        "{}\n{} → {}\n{}",
        crate::i18n::t("attach.mirror_workspace"),
        binding.profile,
        remote_label(binding),
        reason_text(reason_of(notice.kind), binding)
    )
}

/// 저장된 원격 행이면 연결 상태를 싣는다. 연결되지 않은 동안의 실행 수는 끊긴 연결의 낡은 값이라
/// 숨기고(idle 점), 거절 표지 툴팁은 원격 행의 이유 문장으로 바꾼다.
pub(super) fn with_remote_row(
    mut view: WorkspaceEntryView,
    notices: &AttachNotices,
    engine: &EngineRead<'_>,
    ws: &crate::model::Workspace,
) -> WorkspaceEntryView {
    let Some(binding) = ws.remote_row.as_ref().filter(|_| ws.mirror) else {
        return view;
    };
    let state = engine.remote_row_state(ws.id);
    view.row_state = Some(mark_state(state, engine.remote_row_view(ws.id)));
    if state != RemoteRowState::Connected {
        view.busy_count = 0;
    }
    view.attach_refusal = notices.get(ws.id).map(|notice| row_tip(binding, notice));
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 화면이 없는 행의 표지는 사용자·원격 끊음이면 disconnected, 보류·다른 곳에서 닫힘·그 밖은 그대로다.
    #[test]
    fn a_bare_row_ended_by_a_disconnect_marks_disconnected() {
        use crate::remote::state::RowView;
        let n = RemoteRowState::NotConnected;
        let d = RemoteRowState::Disconnected;
        let user = RowView {
            user_disconnected: true,
            ..RowView::default()
        };
        let forced = RowView {
            force_detached: true,
            ..RowView::default()
        };
        let held = RowView {
            held: true,
            ..RowView::default()
        };
        let closed = RowView {
            closed_elsewhere: true,
            ..user
        };
        assert_eq!(mark_state(n, user), d);
        assert_eq!(mark_state(n, forced), d);
        assert_eq!(mark_state(n, held), n);
        assert_eq!(mark_state(n, closed), n);
        assert_eq!(mark_state(n, RowView::default()), n);
        assert_eq!(
            mark_state(RemoteRowState::Connecting, user),
            RemoteRowState::Connecting
        );
        assert_eq!(mark_state(d, held), d);
    }

    /// 대상 변경 안내는 행 팝업·툴팁에서 프로필 이름을 넣은 `remote.row.reason.target_changed` 문장이다.
    #[test]
    fn a_changed_target_notice_reads_the_target_changed_sentence() {
        let binding = crate::model::RemoteBinding {
            profile: "rv".to_string(),
            remote_workspace: 3,
        };
        assert_eq!(
            reason_text(reason_of(RowNoticeKind::TargetChanged), &binding),
            crate::i18n::t_fmt("remote.row.reason.target_changed", "rv")
        );
    }
}
