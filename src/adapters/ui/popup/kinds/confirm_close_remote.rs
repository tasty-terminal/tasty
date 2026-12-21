//! 저장된 원격 행을 원격에서 닫기 전 확인한다. 행 메뉴의 "원격 워크스페이스 닫기…"와, 연결된 행의
//! 마지막 탭·pane·surface 닫기(명령 팔레트·단축키의 서피스 닫기가 보내는 mirror 구조 요청 포함)가 연다. 확인하면 담아 둔 구조 요청을 이 팝업 출처로 다시 보내고,
//! dispatch는 그 출처를 확인을 마친 요청으로 읽어 서버로 보낸다. 대상이 사라지면 닫는다.
//! 콘텐츠는 갤러리와 같은 `tasty_ui_widgets::close_remote_confirm`이 그린다.

use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::popup::{PopupAction, PopupPayload};
use crate::app::attach::attach_client::workspace_close::SavedRowClose;
use crate::app::command::DomainIntent;
use crate::i18n::t;
use crate::state::MainViewState;
use crate::theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::CloseRemoteConfirmView;

pub const CONFIRM_CLOSE_REMOTE_POPUP_ID: &str = "confirm_close_remote";

/// 확인하면 다시 보낼 요청.
#[derive(Debug, Clone)]
pub(crate) enum CloseResend {
    /// dispatch가 mirror로 바꿔 보낼 구조 요청.
    Domain(Box<DomainIntent>),
    /// 화면이 mirror로 바로 보내는 구조 요청(`Intent::ForwardMirror`)과 그 로컬 포커스 후보.
    Forward {
        op: crate::ipc::stream::StructuralOp,
        close_focus_candidates: Vec<u32>,
    },
}

/// 확인을 기다리는 닫기.
#[derive(Debug, Clone)]
pub struct PendingCloseRemote {
    pub(crate) close: SavedRowClose,
    pub(crate) resend: CloseResend,
    /// 직전 프레임에 잰 콘텐츠 높이. 처음 프레임은 글자 수로 어림한다.
    pub(crate) measured_h: Option<LogicalPx>,
    /// Cancel에 기본 포커스를 준 뒤에는 다시 옮기지 않는다.
    pub(crate) focused: bool,
}

/// 확인을 연다. 이미 열려 있으면 인스턴스의 보류 요청을 새 요청으로 통째로 바꾼다.
/// 닫을 원격 행의 workspace 자체를 다루므로 범위는 그 행이 보이는 창이다.
pub(crate) fn open(state: &mut MainViewState, close: SavedRowClose, intent: DomainIntent) {
    open_pending(state, PendingCloseRemote::new(close, intent));
}

/// mirror 구조 요청(`Intent::ForwardMirror`)을 담아 확인을 연다. 확인하면 같은 요청과 포커스 후보를 보낸다.
pub(crate) fn open_forward(
    state: &mut MainViewState,
    close: SavedRowClose,
    op: crate::ipc::stream::StructuralOp,
    close_focus_candidates: Vec<u32>,
) {
    open_pending(
        state,
        PendingCloseRemote::new_forward(close, op, close_focus_candidates),
    );
}

fn open_pending(state: &mut MainViewState, pending: PendingCloseRemote) {
    crate::adapters::ui::menus::workspace_action_popup::open(
        state,
        CONFIRM_CLOSE_REMOTE_POPUP_ID,
        PopupPayload::ConfirmCloseRemote(Box::new(pending)),
        |intent| intent.from_user_menu("workspace/close-remote"),
    );
}

impl PendingCloseRemote {
    pub(crate) fn new(close: SavedRowClose, intent: DomainIntent) -> Self {
        Self::with_resend(close, CloseResend::Domain(Box::new(intent)))
    }

    pub(crate) fn new_forward(
        close: SavedRowClose,
        op: crate::ipc::stream::StructuralOp,
        close_focus_candidates: Vec<u32>,
    ) -> Self {
        Self::with_resend(
            close,
            CloseResend::Forward {
                op,
                close_focus_candidates,
            },
        )
    }

    fn with_resend(close: SavedRowClose, resend: CloseResend) -> Self {
        Self {
            close,
            resend,
            measured_h: None,
            focused: false,
        }
    }
}

/// 인스턴스가 기다리는 닫기.
pub(crate) fn pending_of(payload: &PopupPayload) -> Option<&PendingCloseRemote> {
    match payload {
        PopupPayload::ConfirmCloseRemote(p) => Some(p),
        _ => None,
    }
}

/// 이 확인에서 다시 보낸 요청인지. dispatch가 같은 요청을 다시 묻지 않게 한다.
pub(crate) fn is_confirmed(origin: &crate::intent::IntentOrigin) -> bool {
    matches!(
        origin,
        crate::intent::IntentOrigin::User {
            source: crate::intent::UserSource::Menu(CONFIRM_CLOSE_REMOTE_POPUP_ID),
        }
    )
}

/// 표시할 이름과 프로필. 행이 없어졌거나 저장된 원격 행이 아니면 None이다.
fn target(
    payload: &PopupPayload,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Option<(String, String, bool)> {
    let pending = pending_of(payload)?;
    let ws = engine
        .workspaces()
        .into_iter()
        .find(|ws| ws.id == pending.close.row)?;
    let binding = ws.remote_row.as_ref().filter(|_| ws.mirror)?;
    Some((ws.name.clone(), binding.profile.clone(), pending.close.last))
}

/// 닫을 원격 행이 아직 저장된 원격 행으로 있는지. 범위가 창이라 팝업 정리 단계가 인스턴스마다 매 프레임 부른다.
pub(crate) fn target_alive(
    payload: &PopupPayload,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> bool {
    target(payload, engine).is_some()
}

pub fn confirm_close_remote_title(
    _state: &MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &PopupPayload,
) -> String {
    let name = target(payload, engine).map(|(name, _, _)| name);
    crate::i18n::t_fmt(
        "remote.row.close_remote.title",
        name.as_deref().unwrap_or(""),
    )
}

/// 글리프 줄·본문·버튼 행의 어림 높이. 폭 440에서 본문 한 줄 글자 수로 줄 수를 센다.
fn estimate_h(last: bool) -> LogicalPx {
    let th = theme::theme();
    const APPROX_CHARS_PER_LINE: usize = 60;
    let lines = |key: &'static str| t(key).chars().count().div_ceil(APPROX_CHARS_PER_LINE) as f32;
    let body_lines = lines("remote.row.close_remote.body")
        + if last {
            lines("remote.row.close_remote.last")
        } else {
            0.0
        };
    let line = th.font_size_body * th.line_height_ui;
    let title = th.font_size_max * th.line_height_ui;
    th.spacing_md * 3.0
        + th.spacing_sm * 2.0
        + title * 2.0
        + line * body_lines
        + th.item_height_interactive
}

pub fn confirm_close_remote_default_size() -> egui::Vec2 {
    egui::vec2(
        theme::theme().info_modal_width().value(),
        estimate_h(false).value(),
    )
}

pub fn confirm_close_remote_sizer(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &PopupPayload,
) -> egui::Vec2 {
    let h = pending_of(payload)
        .map(|p| p.measured_h.unwrap_or_else(|| estimate_h(p.close.last)))
        .unwrap_or_else(|| estimate_h(false));
    egui::vec2(theme::theme().info_modal_width().value(), h.value())
}

pub fn draw_confirm_close_remote(
    ui: &mut egui::Ui,
    confirm: impl FnOnce(&PendingCloseRemote),
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    let Some((name, profile, last)) = target(cx.payload, engine) else {
        return PopupAction::Close;
    };
    let th = theme::theme();
    let title = crate::i18n::t_fmt("remote.row.close_remote.title", &name);
    let body = crate::i18n::t_fmt("remote.row.close_remote.body", &profile);
    let glyph = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
        icons::ALERT_TRIANGLE
            .image(rect.height(), c)
            .paint_at(ui, rect);
    };
    let focus_cancel = pending_of(cx.payload).is_some_and(|p| !p.focused);
    let top = ui.cursor().top();
    let out = tasty_ui_widgets::close_remote_confirm(
        ui,
        &th,
        &CloseRemoteConfirmView {
            title: &title,
            last: last.then(|| t("remote.row.close_remote.last")),
            body: &body,
            cancel: t("button.cancel"),
            confirm: t("remote.row.close_remote.confirm"),
            glyph: &glyph,
            focus_cancel,
        },
    );
    let measured = LogicalPx(ui.cursor().top() - top);
    if let PopupPayload::ConfirmCloseRemote(pending) = cx.payload {
        pending.focused = true;
        pending.measured_h = Some(measured);
    }
    if out.cancel {
        return PopupAction::Close;
    }
    if out.confirm {
        if let Some(pending) = pending_of(cx.payload) {
            confirm(pending);
        }
        return PopupAction::Close;
    }
    PopupAction::None
}

/// 담아 둔 요청을 확인을 마친 출처로 다시 보낸다. 버튼 없이도 시험에서 부를 수 있다.
pub(crate) fn confirm(state: &mut MainViewState, pending: &PendingCloseRemote) {
    let resend = match &pending.resend {
        CloseResend::Domain(intent) => (**intent)
            .clone()
            .from_user_menu(CONFIRM_CLOSE_REMOTE_POPUP_ID),
        CloseResend::Forward {
            op,
            close_focus_candidates,
        } => crate::intent::Intent::ForwardMirror {
            op: op.clone(),
            close_focus_candidates: close_focus_candidates.clone(),
        }
        .from_user_menu(CONFIRM_CLOSE_REMOTE_POPUP_ID),
    };
    state.dispatch_intent(resend);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 이 팝업이 다시 보낸 요청만 확인을 마친 것으로 본다. 다른 메뉴·컨텍스트 메뉴 요청은 다시 묻는다.
    #[test]
    fn only_the_resend_from_this_popup_counts_as_confirmed() {
        let intent = || DomainIntent::CloseWorkspace { workspace_id: 1 };
        assert!(is_confirmed(
            &intent()
                .from_user_menu(CONFIRM_CLOSE_REMOTE_POPUP_ID)
                .origin
        ));
        assert!(!is_confirmed(
            &intent().from_user_menu("workspace/close").origin
        ));
        assert!(!is_confirmed(&intent().from_user_context_menu().origin));
        assert!(!is_confirmed(&intent().from_agent_ipc().origin));
    }

    /// 닫을 원격 workspace 자체를 다루므로 창 범위로 연다.
    #[test]
    fn the_confirm_opens_in_the_window() {
        let (mut state, _session) = crate::state::tests::two_pane_fixture();
        open(
            &mut state,
            SavedRowClose {
                row: 9,
                last: false,
            },
            DomainIntent::CloseWorkspace { workspace_id: 9 },
        );
        let intents = state.take_pending_intents();
        assert!(
            matches!(
                &intents[..],
                [crate::intent::DispatchedIntent {
                    body: crate::intent::Intent::Ui(crate::intent::UiIntent::ReopenPopup(
                        crate::intent::OpenRequest {
                            id: CONFIRM_CLOSE_REMOTE_POPUP_ID,
                            scope: crate::model::popup_kind::PopupScope::Window,
                            placement: crate::intent::PopupPlacement::ScopeCenter,
                            focus: true,
                            ..
                        }
                    )),
                    ..
                }]
            ),
            "{intents:?}"
        );
    }

    /// W1 에서 연 확인창에 W2 요청이 오면 범위는 창 그대로이고 대상만 W2 로 바뀐다.
    #[test]
    fn a_second_request_for_another_workspace_retargets_the_confirm() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        for ws in [8, 9] {
            open(
                &mut state,
                SavedRowClose {
                    row: ws,
                    last: false,
                },
                DomainIntent::CloseWorkspace { workspace_id: ws },
            );
            crate::intent::popup::apply_pending(&mut state, &mut session);
        }
        assert_eq!(
            state.popups.open_scope(CONFIRM_CLOSE_REMOTE_POPUP_ID),
            Some(&crate::model::popup_kind::PopupScope::Window)
        );
        let rows: Vec<_> = state
            .popups
            .instances_of(CONFIRM_CLOSE_REMOTE_POPUP_ID)
            .filter_map(|p| pending_of(&p.payload).map(|p| p.close.row))
            .collect();
        assert_eq!(rows, [9]);
        assert!(state.popups.take_closed_ids().is_empty());
    }
}

#[cfg(test)]
#[path = "tests/confirm_close_remote_dismiss_tests.rs"]
mod dismiss_tests;
