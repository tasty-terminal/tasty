//! 저장된 원격 행의 연결 팝업. 연결되지 않은 행이 활성 workspace 이면 그 콘텐츠 영역 가운데에 연다.
//! 형상(마지막 화면)이 남은 행은 콘텐츠 영역을 scrim 으로 덮고 scrim 이 포인터를 받는다. 빈 workspace 는
//! scrim 없이 띄운다. 연결 상태가 여닫기를 정하며 사용자 포커스는 옮기지 않는다.
//! 콘텐츠는 갤러리와 같은 `tasty_ui_widgets::remote_row_popup`이 그린다.

use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::popup::open_when::DrivenOpen;
use crate::adapters::ui::popup::{
    PopupAction, PopupChrome, PopupDecl, PopupDef, PopupDragHandle, PopupEscape, PopupOutsideClick,
    PopupPayload, PopupScope, PopupShadow, PopupShell, popup_size,
};
use crate::i18n::t;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::MainViewState;
use crate::theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    REMOTE_ROW_POPUP_WIDTH, REMOTE_ROW_USER_BODY_STAY, RemoteRowPopupBody, RemoteRowPopupKind,
    RemoteRowPopupView, RemoteRowState,
};

/// 연결 팝업. 빈 workspace 위에서는 scrim 없이 popover 그림자로, 마지막 화면 위에서는 콘텐츠 영역을
/// 덮어 scrim 과 modal 그림자로 연다. 어느 모양인지는 열 때 정한다(`OpenRequest::covers_scope`).
pub const REMOTE_ROW_POPUP_ID: &str = "remote_row";

/// 이 창의 연결 팝업 사건 상태. 팝업 데이터는 인스턴스에 있다.
#[derive(Debug, Clone, Default)]
pub struct RemoteRowPopupState {
    /// 직전 동기화에서 원한 모양(마지막 화면 위인지)과 그 행. 끊기는 순간을 알아보는 데 쓴다.
    shown: Option<(bool, u32)>,
    /// 콘텐츠 영역 폭. 팝업 폭이 영역에서 양쪽 space-md 를 뺀 값을 넘지 않게 한다.
    bounds_w: Option<LogicalPx>,
    /// 연결돼 있던 행이 이번 프레임에 끊겨 scrim 을 열었다. 링크 툴팁을 닫는 쪽이 꺼내 간다.
    dropped: bool,
}

/// 연결 팝업 인스턴스의 데이터.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RemoteRowPayload {
    /// 이 팝업을 띄운 저장된 원격 행.
    pub(crate) row: u32,
    /// 마지막 화면 위 모양(범위를 덮음)인지.
    pub(crate) over_screen: bool,
    /// 직전 프레임에 잰 콘텐츠 높이.
    pub(crate) measured_h: Option<LogicalPx>,
}

impl RemoteRowPopupState {
    /// 행이 끊겨 scrim 이 막 덮였는지 꺼낸다. 열려 있던 링크 툴팁은 닫히고 다시 열리지 않는다(Q1-a).
    pub(crate) fn take_dropped(&mut self) -> bool {
        std::mem::take(&mut self.dropped)
    }
}

/// 저장된 원격 행에 지금 팝업이 보이면 그 모양(마지막 화면 위인지). 연결된 행과 다른 workspace 는 없다.
pub(crate) fn wanted(engine: &EngineRead<'_>, ws: &crate::model::Workspace) -> Option<bool> {
    if !ws.is_saved_remote_row() {
        return None;
    }
    match engine.remote_row_state(ws.id) {
        RemoteRowState::Connected => None,
        state => Some(state.had_shape()),
    }
}

/// 연결 팝업의 여닫기 술어. 활성 workspace 가 팝업을 원할 때만 그 workspace 범위로, 마지막 화면 위면
/// 범위를 덮는 모양으로 연다. 팝업 관리자가 값이 바뀔 때 포커스 없이 열고 닫는다.
pub(crate) fn open_when(state: &MainViewState, engine: &EngineRead<'_>) -> Option<DrivenOpen> {
    let ws = state.active_workspace(engine);
    wanted(engine, ws).map(|over_screen| DrivenOpen {
        scope: PopupScope::Workspace(ws.id),
        covers_scope: Some(over_screen),
    })
}

/// 술어로 열 때의 인스턴스 데이터. 행은 범위의 workspace 다.
pub(crate) fn payload_for(open: &DrivenOpen) -> PopupPayload {
    let PopupScope::Workspace(row) = open.scope else {
        return PopupPayload::None;
    };
    PopupPayload::RemoteRow(RemoteRowPayload {
        row,
        over_screen: open.covers_scope == Some(true),
        measured_h: None,
    })
}

fn payload_of(payload: &PopupPayload) -> Option<&RemoteRowPayload> {
    match payload {
        PopupPayload::RemoteRow(row) => Some(row),
        _ => None,
    }
}

/// 활성 workspace 의 연결 팝업이 바뀌는 순간을 처리한다. 여닫기는 위 술어로 팝업 관리자가 한다.
/// 끊긴 행에서 연 파일 처리기 선택은 닫는다.
pub(crate) fn sync(
    state: &mut MainViewState,
    engine: &EngineRead<'_>,
    draw_ctx: &crate::adapters::ui::LayoutContext,
) {
    close_picker_of_dropped_row(state, engine);
    let ws = state.active_workspace(engine);
    let want = wanted(engine, ws).map(|over_screen| (over_screen, ws.id));
    let row = &mut state.dialogs.remote_row_popup;
    // 연결 팝업은 workspace 범위다. 폭은 배치·clamp 와 같은 범위 사각형에서 읽는다.
    row.bounds_w = crate::adapters::ui::PopupManager::scope_rect(
        &PopupScope::Workspace(ws.id),
        Some(draw_ctx),
    )
    .map(|r| LogicalPx(r.width()));
    if row.shown == want {
        return;
    }
    let previous = std::mem::replace(&mut row.shown, want);
    let Some((over_screen, ws_id)) = want else {
        return;
    };
    if over_screen && previous.is_none_or(|(_, row)| row == ws_id) {
        state.dialogs.remote_row_popup.dropped = true;
        // 다른 workspace 에서 연 picker 는 그 행으로 옮겨 와도 닫지 않는다.
        let opened_here: Vec<_> = super::super::kinds::file_handler_picker::open_pickers(state)
            .filter(|(_, picker)| picker.opened_in == Some(ws_id))
            .map(|(iid, _)| iid)
            .collect();
        for iid in opened_here {
            // intent-exempt: scrim 이 덮는 같은 프레임에 닫아야 picker 가 scrim 아래에서 입력을 받지 않는다.
            state
                .popups
                .close_instance(iid, crate::adapters::ui::popup::PopupCloseReason::Command);
        }
    }
}

/// 파일 처리기 선택을 연 workspace 가 저장된 원격 행이면 그 행과 지금 연결돼 있는지. 선택을 열 때
/// 기록하고 매 동기화에서 갱신한다. 열 때 기록하므로 첫 그리기 전에 끊겨도 끊기는 순간이 남는다.
pub(crate) fn picker_row_link(
    engine: &EngineRead<'_>,
    opened_in: Option<u32>,
) -> Option<(u32, bool)> {
    opened_in
        .filter(|id| {
            engine
                .find_workspace_index_for_id(*id)
                .and_then(|index| engine.workspace_at(index))
                .is_some_and(|ws| ws.is_saved_remote_row())
        })
        .map(|id| (id, engine.remote_row_state(id) == RemoteRowState::Connected))
}

/// 파일 처리기 선택을 연 저장 행이 끊기면 사용자가 어느 workspace 에 있든 그 순간 선택을 닫는다.
/// 다른 workspace 에서 연 선택은 두고, 끊긴 뒤 연 선택은 끊기는 순간이 없어 닫지 않는다.
fn close_picker_of_dropped_row(state: &mut MainViewState, engine: &EngineRead<'_>) {
    let mut dropped = Vec::new();
    for entry in state
        .popups
        .entries_of_mut(super::super::kinds::file_handler_picker::PICKER_POPUP_ID)
    {
        let open = entry.open;
        let Some(picker) =
            super::super::kinds::file_handler_picker::picker_of_mut(&mut entry.payload)
        else {
            continue;
        };
        let now = picker_row_link(engine, picker.opened_in);
        let before = std::mem::replace(&mut picker.row_link, now);
        if let (Some((was, true)), Some((row, false))) = (before, now)
            && was == row
            && open
        {
            dropped.push(entry.instance);
        }
    }
    for iid in dropped {
        // intent-exempt: 행이 끊기는 프레임에 닫아야 끊긴 연결에 보낼 선택을 받지 않는다.
        state
            .popups
            .close_instance(iid, crate::adapters::ui::popup::PopupCloseReason::Command);
    }
}

/// 연결 상태와 행 사실로 팝업 종류를 고른다. 이유는 사이드바 표지와 같은 안내다.
pub(crate) fn popup_kind(
    state: RemoteRowState,
    view: crate::remote::state::RowView,
    has_reason: bool,
) -> RemoteRowPopupKind {
    use RemoteRowPopupKind as K;
    match state {
        RemoteRowState::Connecting | RemoteRowState::Connected => K::Connecting,
        RemoteRowState::Reconnecting => K::Reconnecting,
        RemoteRowState::Disconnected if view.closed_elsewhere => K::Closed,
        RemoteRowState::Disconnected if view.user_disconnected => K::User,
        RemoteRowState::Disconnected if view.force_detached => K::Server,
        RemoteRowState::Disconnected if view.held => K::Held,
        RemoteRowState::Disconnected if has_reason => K::Failed,
        RemoteRowState::Disconnected => K::GaveUp,
        RemoteRowState::NotConnected if view.closed_elsewhere => K::Closed,
        // 첫 연결 중에 사용자가 끊은 행은 아직 화면이 없어도 사용자 끊음이다.
        RemoteRowState::NotConnected if view.user_disconnected => K::User,
        RemoteRowState::NotConnected if view.force_detached => K::Server,
        RemoteRowState::NotConnected if view.held => K::Held,
        RemoteRowState::NotConnected if has_reason => K::Failed,
        RemoteRowState::NotConnected => K::Idle,
    }
}

/// 팝업 버튼을 눌렀을 때 행에 할 동작. 다른 곳에서 닫힌 행은 같은 원격 workspace 로 다시 붙을 수 없어
/// 행을 이 Tasty 에서 없앤다(연결도 원격 닫기도 시작하지 않는다). 나머지는 연결한다.
pub(crate) fn remote_row_popup_action(kind: RemoteRowPopupKind) -> crate::intent::SavedRowAction {
    use crate::intent::SavedRowAction as A;
    use RemoteRowPopupKind as K;
    match kind {
        K::Closed => A::CloseLocally,
        K::Connecting
        | K::Idle
        | K::Failed
        | K::Reconnecting
        | K::GaveUp
        | K::User
        | K::Server
        | K::Held => A::Connect,
    }
}

fn width() -> LogicalPx {
    let th = theme::theme();
    let zoomed = REMOTE_ROW_POPUP_WIDTH * th.ui_zoom;
    LogicalPx(zoomed.value().round())
}

/// 첫 프레임의 높이 어림: 여백, 머리 한 줄, 필드 두 줄, 상태 블록 두 줄, 버튼. 이후는 잰 값을 쓴다.
fn estimate_h() -> LogicalPx {
    let th = theme::theme();
    let line = |size: LogicalPx| size * th.line_height_ui;
    th.spacing_md * 5.0
        + th.spacing_xs * 2.0
        + line(th.font_size_body) * 3.0
        + line(th.font_size_caption) * 2.0
        + th.item_height_tab
}

/// 팝업 크기. 영역 폭에서 양쪽 space-md 를 뺀 값을 넘지 않는다.
fn size(bounds_w: Option<LogicalPx>, measured_h: Option<LogicalPx>) -> (LogicalPx, LogicalPx) {
    let md = theme::theme().spacing_md;
    let w = bounds_w.map_or(width(), |bounds| {
        width().min((bounds - md * 2.0).max(LogicalPx(0.0)))
    });
    (w, measured_h.unwrap_or_else(estimate_h))
}

fn sizer(state: &MainViewState, _engine: &EngineRead<'_>, payload: &PopupPayload) -> egui::Vec2 {
    let (w, h) = size(
        state.dialogs.remote_row_popup.bounds_w,
        payload_of(payload).and_then(|p| p.measured_h),
    );
    egui::vec2(w.value(), h.value())
}

fn row_reason(
    payload: &PopupPayload,
    notices: &crate::adapters::ui::notices::attach_notice::AttachNotices,
) -> Option<tasty_ui_widgets::RemoteRowReason> {
    notices
        .get(payload_of(payload)?.row)
        .map(|notice| crate::adapters::ui::chrome::sidebar::remote_row::reason_of(notice.kind))
}

fn draw(
    ui: &mut egui::Ui,
    reason: Option<tasty_ui_widgets::RemoteRowReason>,
    dispatch: impl FnOnce(crate::intent::DispatchedIntent),
    engine: &EngineRead<'_>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    let Some(&RemoteRowPayload {
        row, over_screen, ..
    }) = payload_of(cx.payload)
    else {
        return PopupAction::None;
    };
    let Some(ws) = engine.workspaces().into_iter().find(|ws| ws.id == row) else {
        return PopupAction::None;
    };
    let Some(binding) = ws.remote_row.clone() else {
        return PopupAction::None;
    };
    let name = ws.name.clone();
    let row_state = engine.remote_row_state(row);
    let view = engine.remote_row_view(row);
    let kind = popup_kind(row_state, view, reason.is_some());
    let copy =
        tasty_ui_widgets::remote_row_popup_copy(kind, over_screen, REMOTE_ROW_USER_BODY_STAY);
    let reason = if kind == RemoteRowPopupKind::Closed {
        Some(tasty_ui_widgets::RemoteRowReason::WorkspaceMissing)
    } else {
        reason
    };
    let seconds = engine
        .settings
        .remote_attach
        .reconnect_timeout_secs
        .to_string();
    let body = match copy.body {
        RemoteRowPopupBody::None => None,
        RemoteRowPopupBody::Seconds(key) => Some(crate::i18n::t_fmt(key, &seconds)),
        RemoteRowPopupBody::Plain(key) => Some(t(key).to_owned()),
        RemoteRowPopupBody::Reason => reason
            .map(|r| crate::adapters::ui::chrome::sidebar::remote_row::reason_text(r, &binding)),
    };
    let remote = crate::adapters::ui::chrome::sidebar::remote_row::remote_label(&binding);
    let remote_glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        icons::REMOTE.image(rect.height(), c).paint_at(ui, rect);
    };
    let warn_glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        icons::ALERT_TRIANGLE
            .image(rect.height(), c)
            .paint_at(ui, rect);
    };
    let th = theme::theme();
    let top = ui.cursor().top();
    let clicked = tasty_ui_widgets::remote_row_popup(
        ui,
        &th,
        &RemoteRowPopupView {
            name: &name,
            profile_label: t("remote.row.popup.profile"),
            profile: &binding.profile,
            remote_label: t("remote.row.popup.remote_workspace"),
            remote: &remote,
            title: copy.title.map(t),
            body: body.as_deref(),
            button: t(copy.button),
            copy,
            remote_glyph: &remote_glyph,
            warn_glyph: &warn_glyph,
        },
    );
    if let PopupPayload::RemoteRow(p) = cx.payload {
        p.measured_h = Some(LogicalPx(ui.cursor().top() - top));
    }
    if clicked {
        dispatch(
            crate::intent::Intent::SavedRow {
                workspace_id: row,
                action: remote_row_popup_action(kind),
            }
            .from_user_menu(REMOTE_ROW_POPUP_ID),
        );
    }
    PopupAction::None
}

/// 연결 팝업의 정의. 제목줄·닫기·이동이 없고 바깥을 눌러도 닫히지 않는다. 선언은 빈 workspace 위 모양
/// (덮지 않음, popover 그림자)이다. 마지막 화면 위에서는 열 때 범위를 덮게 해 콘텐츠 영역을 scrim 으로 덮고
/// 그 scrim 이 포인터를 받는다. 마지막 화면은 선택·복사·스크롤·링크가 막힌다.
pub(crate) fn def() -> PopupDef {
    let over_screen = false;
    PopupDef {
        id: REMOTE_ROW_POPUP_ID,
        keymap: None,
        decl: PopupDecl {
            outside_click: PopupOutsideClick::Unfocus,
            sticky_focus: false,
            chrome: PopupChrome::Headless,
            drag_handle: PopupDragHandle::None,
            resizable: false,
            min_size: None,
            covers_scope: over_screen,
            shell: PopupShell::Panel,
            shadow: if over_screen {
                PopupShadow::Modal
            } else {
                PopupShadow::Popover
            },
            // 범위 경계는 workspace 콘텐츠 영역이고 안쪽 여백이 없다.
            scope_inset: false,
            escape: PopupEscape::Unfocus,
            focus_on_open: false,
            ..super::super::defs::host_decl(popup_size(egui::vec2(
                width().value(),
                estimate_h().value(),
            )))
        },
        title_key: "remote.row.popup.connect",
        fullscreen_stage: None,
        title_fn: None,
        sizer: Some(sizer),
        drag_region: None,
        on_open: None,
        draw_fn: |ui, state, engine, cx| {
            draw(
                ui,
                row_reason(cx.payload, &state.attach_notices),
                |intent| state.dispatch_intent(intent),
                engine,
                cx,
            )
        },
        #[cfg(debug_assertions)]
        debug_payload: None,
        on_close: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::state::RowView;
    use RemoteRowPopupKind as K;

    /// 열린 연결 팝업의 모양. 마지막 화면 위면 true 다.
    fn shown(state: &MainViewState) -> Option<bool> {
        state
            .popups
            .instances_of(REMOTE_ROW_POPUP_ID)
            .next()
            .map(|p| payload_of(&p.payload).expect("row payload").over_screen)
    }

    /// 그리기 전 단계와 같이 전이 처리 뒤 여닫기 술어를 맞춘다.
    fn sync(
        state: &mut MainViewState,
        engine: &EngineRead<'_>,
        draw_ctx: &crate::adapters::ui::LayoutContext,
    ) {
        super::sync(state, engine, draw_ctx);
        super::super::super::frame::sync_open_when(state, engine);
    }

    /// 끊긴 행은 다른 곳에서 닫힘 › 사용자 끊음 › 원격 끊음 › 보류 › 이유 › 시간 초과 순서로 종류를 고른다.
    #[test]
    fn a_disconnected_row_picks_closed_user_server_held_reason_then_timed_out() {
        let view = |closed, user| RowView {
            closed_elsewhere: closed,
            user_disconnected: user,
            ..RowView::default()
        };
        let marked = |forced, held| RowView {
            force_detached: forced,
            held,
            ..RowView::default()
        };
        let d = RemoteRowState::Disconnected;
        assert_eq!(popup_kind(d, view(true, true), true), K::Closed);
        assert_eq!(popup_kind(d, view(false, true), true), K::User);
        assert_eq!(popup_kind(d, view(false, false), true), K::Failed);
        assert_eq!(popup_kind(d, view(false, false), false), K::GaveUp);
        assert_eq!(popup_kind(d, marked(true, false), true), K::Server);
        assert_eq!(popup_kind(d, marked(false, true), true), K::Held);
        let closed_and_forced = RowView {
            closed_elsewhere: true,
            ..marked(true, true)
        };
        assert_eq!(popup_kind(d, closed_and_forced, true), K::Closed);
        let n = RemoteRowState::NotConnected;
        assert_eq!(popup_kind(n, view(false, false), true), K::Failed);
        assert_eq!(popup_kind(n, view(true, false), true), K::Closed);
        assert_eq!(popup_kind(n, view(false, false), false), K::Idle);
        assert_eq!(popup_kind(n, view(false, true), false), K::User);
        assert_eq!(popup_kind(n, view(true, true), false), K::Closed);
        assert_eq!(popup_kind(n, marked(true, false), true), K::Server);
        assert_eq!(popup_kind(n, marked(false, true), true), K::Held);
        assert_eq!(
            popup_kind(RemoteRowState::Reconnecting, RowView::default(), false),
            K::Reconnecting
        );
    }

    /// 버튼 동작은 종류만으로 정해진다. 다른 곳에서 닫힌 행만 로컬 닫기이고 나머지는 연결이다.
    #[test]
    fn only_a_closed_row_popup_closes_the_row_locally() {
        use crate::intent::SavedRowAction as A;
        let table = [
            (K::Connecting, A::Connect),
            (K::Idle, A::Connect),
            (K::Failed, A::Connect),
            (K::Reconnecting, A::Connect),
            (K::GaveUp, A::Connect),
            (K::User, A::Connect),
            (K::Server, A::Connect),
            (K::Held, A::Connect),
            (K::Closed, A::CloseLocally),
        ];
        for (kind, action) in table {
            assert_eq!(remote_row_popup_action(kind), action, "{kind:?}");
        }
    }

    fn layout(workspace_id: u32) -> crate::adapters::ui::LayoutContext {
        crate::adapters::ui::LayoutContext {
            active_workspace: 0,
            active_workspace_id: workspace_id,
            pane_rects: Vec::new(),
            surface_rects: Vec::new(),
            active_tab_ids: Vec::new(),
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        }
    }

    /// 활성 workspace 를 저장된 원격 행으로 만들고 그 ID 를 돌려준다.
    fn saved_row(
        state: &mut crate::state::RequestContext,
        session: &mut crate::runtime::engine::engine_session::EngineSession,
    ) -> u32 {
        let engine = session.borrow_mut();
        let id = 900_001;
        let mut workspace =
            crate::model::Workspace::new_with_terminal_marker(id, "row".into(), id, id, id);
        workspace.mirror = true;
        workspace.remote_row = Some(crate::model::RemoteBinding {
            profile: "host".into(),
            remote_workspace: 4,
        });
        engine.core.push_mirror_workspace(workspace);
        state.set_active_workspace_index(&engine.read(), engine.workspaces().len() - 1);
        id
    }

    /// 연결된 저장 행이 Resync 로 소켓을 놓으면 상태는 재연결 중이고 scrim 팝업이 덮는다.
    /// 다시 연결되면 scrim 이 걷힌다.
    #[test]
    fn a_resync_on_a_connected_row_shows_the_scrim_until_it_is_connected_again() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let row = saved_row(&mut state, &mut session);
        let publish = |session: &mut crate::runtime::engine::engine_session::EngineSession,
                       name| {
            session.remote.client.row_states = std::collections::HashMap::from([(row, name)]);
        };

        publish(&mut session, "connected");
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), None);

        // Resync 구간: App 은 단계가 Connected 여도 소켓이 끊겼으면 reconnecting 을 싣는다.
        publish(&mut session, "reconnecting");
        let engine = session.read();
        assert_eq!(engine.remote_row_state(row), RemoteRowState::Reconnecting);
        sync(&mut state, &engine, &layout(row));
        assert_eq!(shown(&state), Some(true));
        assert!(
            !state.popups.is_focused(REMOTE_ROW_POPUP_ID),
            "no focus taken"
        );
        assert!(state.dialogs.remote_row_popup.take_dropped());
        drop(engine);

        publish(&mut session, "connected");
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), None);
    }

    /// `opened_in` workspace 에서 연 파일 처리기 선택을 둔다. 실제로 열 때처럼 출처 행의 연결 사실을 싣는다.
    fn open_picker(
        state: &mut crate::state::RequestContext,
        engine: &EngineRead<'_>,
        opened_in: u32,
    ) {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let data = crate::state::FileHandlerPickerData {
            origin_surface_id: None,
            result_place: Default::default(),
            dispatch_origin: crate::file::dispatch::FileDispatchOrigin::User,
            target: crate::file::format::FileTarget::new("/tmp/row-picker.txt").into(),
            target_display: "/tmp/row-picker.txt".to_string(),
            detector: None,
            candidates: vec![],
            candidates_are_fallback: false,
            recent: vec![],
            default_handler: None,
            selected: None,
            result: None,
            ignore_size_limit: false,
            run: None,
            remote_host: None,
            remote_reconnecting: false,
            opened_in: Some(opened_in),
            row_link: picker_row_link(engine, Some(opened_in)),
        };
        super::super::super::kinds::file_handler_picker::open_for_test(
            state,
            crate::model::popup_kind::PopupScope::Window,
            data,
        );
        assert!(state.popups.is_open(picker));
    }

    /// Given 저장 행에서 연 파일 처리기 선택, When 그 행이 끊기면, Then 선택은 닫히고 다시 연결돼도
    /// 다시 열리지 않는다(Q1-a).
    #[test]
    fn a_picker_open_on_the_row_closes_when_it_drops_and_stays_closed() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let row = saved_row(&mut state, &mut session);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        sync(&mut state, &session.read(), &layout(row));
        open_picker(&mut state, &session.read(), row);

        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(row));
        assert!(!state.popups.is_open(picker));

        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        sync(&mut state, &session.read(), &layout(row));
        assert!(!state.popups.is_open(picker));
    }

    /// Given 다른 workspace 에서 연 파일 처리기 선택, When 끊긴 저장 행으로 옮겨 가면, Then 선택은 남는다.
    #[test]
    fn a_picker_opened_in_another_workspace_stays_on_the_dropped_row() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let local = session.read().workspace_at(0).unwrap().id;
        let row = saved_row(&mut state, &mut session);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "disconnected")]);
        state.set_active_workspace_index(&session.read(), 0);
        sync(&mut state, &session.read(), &layout(local));
        open_picker(&mut state, &session.read(), local);

        let last = session.read().workspaces().len() - 1;
        state.set_active_workspace_index(&session.read(), last);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), Some(true));
        assert!(state.popups.is_open(picker));
    }

    /// Given 사용자는 로컬 L 에 있고 IPC 가 저장 행 R 의 surface 를 출처로 파일 처리기 선택을 열었다,
    /// When R 이 끊기면, Then 선택은 그 순간 닫힌다. 선택의 출처 workspace 는 요청 출처 surface 의 것이다.
    #[test]
    fn a_picker_an_ipc_request_opened_from_the_row_closes_when_the_row_drops_elsewhere() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let local = session.read().workspace_at(0).unwrap().id;
        let row = saved_row(&mut state, &mut session);
        state.set_active_workspace_index(&session.read(), 0);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        open_picker(&mut state, &session.read(), local);
        let engine = session.read();
        crate::file::dispatch::set_picker_origin(
            super::super::super::kinds::file_handler_picker::pickers_mut(&mut state)
                .next()
                .unwrap(),
            &engine,
            Some(row),
        );
        assert_eq!(
            super::super::super::kinds::file_handler_picker::open_pickers(&state)
                .next()
                .unwrap()
                .1
                .opened_in,
            Some(row)
        );
        sync(&mut state, &engine, &layout(local));
        drop(engine);
        assert!(state.popups.is_open(picker));

        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(local));
        assert!(!state.popups.is_open(picker));
        assert_eq!(shown(&state), None);
    }

    /// Given 사용자는 로컬 L 에 있고 IPC 가 연결된 저장 행 R 의 surface 를 출처로 파일 처리기 선택을 열었다,
    /// When 선택을 한 번도 그리기 전에 R 이 재연결 중이 되면, Then 첫 동기화에서 닫히고 다시 붙어도
    /// 다시 열리지 않는다.
    #[test]
    fn a_picker_from_the_row_closes_when_the_row_drops_before_its_first_draw() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let local = session.read().workspace_at(0).unwrap().id;
        let row = saved_row(&mut state, &mut session);
        state.set_active_workspace_index(&session.read(), 0);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        open_picker(&mut state, &session.read(), local);
        crate::file::dispatch::set_picker_origin(
            super::super::super::kinds::file_handler_picker::pickers_mut(&mut state)
                .next()
                .unwrap(),
            &session.read(),
            Some(row),
        );

        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(local));
        assert!(!state.popups.is_open(picker));

        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        sync(&mut state, &session.read(), &layout(local));
        assert!(!state.popups.is_open(picker));
    }

    /// Given 이미 끊긴 저장 행 R 을 출처로 연 파일 처리기 선택, When 동기화가 돌면, Then 선택은 남는다.
    #[test]
    fn a_picker_opened_from_an_already_dropped_row_stays() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let local = session.read().workspace_at(0).unwrap().id;
        let row = saved_row(&mut state, &mut session);
        state.set_active_workspace_index(&session.read(), 0);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        open_picker(&mut state, &session.read(), row);
        sync(&mut state, &session.read(), &layout(local));
        assert!(state.popups.is_open(picker));
    }

    /// Given 로컬 L 에서 연 파일 처리기 선택, When 저장 행 R 이 끊기면, Then 선택은 남는다.
    #[test]
    fn a_picker_opened_in_a_local_stays_when_a_row_drops() {
        let picker = super::super::super::kinds::file_handler_picker::PICKER_POPUP_ID;
        let (mut state, mut session) = crate::state::tests::test_state();
        let local = session.read().workspace_at(0).unwrap().id;
        let row = saved_row(&mut state, &mut session);
        state.set_active_workspace_index(&session.read(), 0);
        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        open_picker(&mut state, &session.read(), local);
        sync(&mut state, &session.read(), &layout(local));

        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(local));
        assert!(state.popups.is_open(picker));
    }

    /// 팝업 크기는 길이 타입으로 계산해도 원래 f32 식과 같은 값이다. 좁은 영역에서는 양쪽 space-md 를 뺀다.
    #[test]
    fn the_popup_size_keeps_its_drawn_values() {
        let th = theme::theme();
        let raw_w = (REMOTE_ROW_POPUP_WIDTH.value() * th.ui_zoom).round();
        let line = |size: f32| size * th.line_height_ui;
        let raw_h = th.spacing_md.value() * 5.0
            + th.spacing_xs.value() * 2.0
            + line(th.font_size_body.value()) * 3.0
            + line(th.font_size_caption.value()) * 2.0
            + th.item_height_tab.value();
        let (w, h) = size(None, None);
        assert_eq!((w.value(), h.value()), (raw_w, raw_h));
        let (w, h) = size(Some(LogicalPx(100.0)), Some(LogicalPx(77.0)));
        let md = th.spacing_md.value();
        assert_eq!(
            (w.value(), h.value()),
            (raw_w.min((100.0 - md * 2.0).max(0.0)), 77.0)
        );
    }

    /// 빈 workspace(형상 없음)는 scrim 없는 팝업, 끊긴 형상은 scrim 팝업이다.
    #[test]
    fn the_bare_row_gets_the_popup_without_a_scrim() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let row = saved_row(&mut state, &mut session);
        session.remote.client.row_states =
            std::collections::HashMap::from([(row, "not_connected")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), Some(false));
        assert!(!state.dialogs.remote_row_popup.take_dropped());
        assert!(!state.popups.covers_scope(REMOTE_ROW_POPUP_ID));
    }

    /// Given 빈 workspace 위에 연 연결 팝업, When 그 행이 형상을 얻은 뒤 끊기면, Then 앞 인스턴스는 닫히고
    /// 마지막 화면 위 모양의 새 인스턴스가 열린다. 다시 연결되면 닫힌다.
    #[test]
    fn a_row_that_drops_while_shown_switches_to_the_covering_look() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let row = saved_row(&mut state, &mut session);
        session.remote.client.row_states =
            std::collections::HashMap::from([(row, "not_connected")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), Some(false));
        let bare = state
            .popups
            .instances_of(REMOTE_ROW_POPUP_ID)
            .next()
            .unwrap()
            .instance;
        drop(state.popups.take_closed_queue());

        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), Some(true));
        let closed: Vec<_> = state
            .popups
            .take_closed_queue()
            .into_iter()
            .map(|c| c.instance)
            .collect();
        assert_eq!(closed, [bare]);
        assert_eq!(state.popups.instances_of(REMOTE_ROW_POPUP_ID).count(), 1);

        session.remote.client.row_states = std::collections::HashMap::from([(row, "connected")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(shown(&state), None);
    }

    /// 마지막 화면 위 모양은 범위를 덮고(포인터도 그 팝업 것이다) modal 그림자다. 빈 workspace 위 모양은
    /// 덮지 않고 popover 그림자다(선언 값).
    #[test]
    fn the_covering_look_covers_the_scope_and_the_bare_one_does_not() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let row = saved_row(&mut state, &mut session);
        let look = |state: &MainViewState| {
            let p = state
                .popups
                .instances_of(REMOTE_ROW_POPUP_ID)
                .next()
                .unwrap();
            (p.look.covers_scope, p.look.shadow)
        };
        session.remote.client.row_states =
            std::collections::HashMap::from([(row, "not_connected")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(look(&state), (false, PopupShadow::Popover));
        session.remote.client.row_states = std::collections::HashMap::from([(row, "reconnecting")]);
        sync(&mut state, &session.read(), &layout(row));
        assert_eq!(look(&state), (true, PopupShadow::Modal));
    }
}
