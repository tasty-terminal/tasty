//! 마우스 캡처 배너의 더보기 메뉴. 대상 surface는 dialogs에 보관한다.
//! 알림 끄기는 배너를 닫고, 캡처 비활성화는 배너를 남긴다.
//! 행은 공용 `banner_more_row` 다. 프로그램 이름만 줄이고, 고정 문구가 상한 폭을 넘으면 그 행만 줄을 바꾼다.
//! 프로그램 이름을 모르면(첫 foreground 조회 전, 조회 실패, 원격 mirror의 첫 값 수신 전·구버전 서버) 같은 메뉴를
//! 이름 미상 형태로 연다. mirror는 서버가 보낸 원격 foreground 이름을 쓴다.
//! 사유 줄과 비활성 두 행이며(공용 `banner_more_unknown`), 행을 눌러도 저장·닫기 없이 메뉴와 배너가 남는다.
//! Tab·Shift+Tab·↑↓는 메뉴의 행만 고르고 egui 포커스는 움직이지 않는다. Enter·Space는 고른 행을 실행하며, 고른 행이
//! 없으면 입력에 남겨 포커스를 가진 ⋯ 버튼이 메뉴를 닫게 한다.

use crate::adapters::ui::chrome::icons;
use crate::adapters::ui::notices::banner::BannerScope;
use crate::adapters::ui::popup::PopupChoice;
use crate::adapters::ui::popup::key_input::keys::PopupKeys;
use crate::i18n::t;
use crate::intent::UiIntent;
use crate::state::MainViewState;
use crate::theme::{self, Theme};
use tasty_icons::Icon;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    BannerMoreLabel, BannerMoreUnknownCopy, MenuPress, MenuStep, banner_more_row,
    banner_more_row_height, banner_more_row_natural_width, banner_more_unknown,
    banner_more_unknown_height,
};

pub const MOUSE_CAPTURE_BANNER_MENU_POPUP_ID: crate::adapters::ui::popup::PopupId =
    "mouse_capture_banner_menu";

/// 셸 크기. 폭은 테두리를 뺀 안쪽 폭이다(셸 테두리는 바깥으로 그린다). 높이는 두 행과 위아래 패딩이다.
fn menu_size_for(th: &Theme, inner_width: LogicalPx, rows_height: f32) -> egui::Vec2 {
    let pad = th.banner_more_menu_padding().value();
    egui::vec2(inner_width.value(), pad * 2.0 + rows_height)
}

/// 시안의 메뉴 폭은 테두리까지 포함한 border-box다. 두 행 중 넓은 내용에 맞추고
/// `banner-more-menu-min-width`..`banner-more-menu-max-width` 로 제한한 뒤 테두리를 뺀 셸 폭을 돌려준다.
/// 상한에 걸리면 프로그램 이름만 줄이고, 고정 문구도 들어가지 않는 행은 줄을 바꾼다(공용 `banner_more_row`).
fn menu_inner_width(th: &Theme, widest_row: f32) -> LogicalPx {
    let pad = th.banner_more_menu_padding().value();
    let bw = th.border_width.value();
    let outer = (widest_row + pad * 2.0 + bw * 2.0).clamp(
        th.banner_more_menu_min_width().value(),
        th.banner_more_menu_max_width().value(),
    );
    LogicalPx(outer - bw * 2.0)
}

/// 셸 안쪽 폭에서 위아래 패딩과 같은 좌우 패딩을 뺀 행 폭.
fn row_width(th: &Theme, inner_width: LogicalPx) -> f32 {
    inner_width.value() - th.banner_more_menu_padding().value() * 2.0
}

/// 등록 시점의 크기. 대상이 정해지기 전이라 하한 폭과 한 줄 행 두 개를 쓴다.
pub fn menu_default_size() -> egui::Vec2 {
    let th = theme::theme();
    let min = th.banner_more_menu_min_width().value() - th.border_width.value() * 2.0;
    menu_size_for(&th, LogicalPx(min), th.menu_item_height().value() * 2.0)
}

/// 메뉴 인스턴스의 데이터.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuPayload {
    /// 배너가 있는 surface. 메뉴 범위도 이 surface다.
    pub surface_id: u32,
    /// 이 버튼에서 시작한 누름은 바깥 클릭으로 닫지 않고 버튼을 놓을 때 토글한다.
    pub trigger_rect: egui::Rect,
    /// 지금 메뉴 자리를 정한 버튼 자리.
    pub placed_at: egui::Rect,
    /// 열 때 프로그램 이름을 몰라 이름 미상 형태(사유 줄 + 비활성 두 행)로 열었는지.
    pub unknown: bool,
    /// 열 때 잰 셸 크기(폭, 높이).
    pub size: (LogicalPx, LogicalPx),
    /// 키나 움직인 포인터로 고른 행(0 알림, 1 캡처).
    pub marked: Option<usize>,
    /// 마지막으로 본 포인터 자리. 멈춰 있는 포인터 아래의 행은 고르지 않는다.
    pub pointer: Option<egui::Pos2>,
}

fn payload_of(payload: &crate::adapters::ui::popup::PopupPayload) -> Option<&MenuPayload> {
    match payload {
        crate::adapters::ui::popup::PopupPayload::MouseCaptureMenu(m) => Some(m),
        _ => None,
    }
}

fn payload_of_mut(
    payload: &mut crate::adapters::ui::popup::PopupPayload,
) -> Option<&mut MenuPayload> {
    match payload {
        crate::adapters::ui::popup::PopupPayload::MouseCaptureMenu(m) => Some(m),
        _ => None,
    }
}

/// 메뉴가 열려 있는 surface들.
pub(crate) fn open_targets(state: &MainViewState) -> impl Iterator<Item = u32> + '_ {
    state
        .popups
        .instances_of(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID)
        .filter_map(|p| payload_of(&p.payload).map(|m| m.surface_id))
}

/// `PopupDef.sizer` — 열 때 잰 크기를 쓴다. 매 프레임 호출되므로 글꼴 측정은 열 때 한 번만 한다.
pub fn menu_sizer(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    match payload_of(payload) {
        Some(MenuPayload {
            size: (width, height),
            ..
        }) => egui::vec2(width.value(), height.value()),
        None => menu_default_size(),
    }
}

/// 두 행의 라벨. 언어마다 프로그램 이름의 위치가 달라 앞·뒤 문구를 따로 둔다.
fn row_labels(app_name: &str) -> [BannerMoreLabel<'_>; 2] {
    [
        BannerMoreLabel {
            prefix: t("popup.mouse_capture_banner_menu.suppress_prefix"),
            app: app_name,
            suffix: t("popup.mouse_capture_banner_menu.suppress_suffix"),
        },
        BannerMoreLabel {
            prefix: t("popup.mouse_capture_banner_menu.disable_prefix"),
            app: app_name,
            suffix: t("popup.mouse_capture_banner_menu.disable_suffix"),
        },
    ]
}

/// 이름 미상 형태의 문구. 이름 자리 없이 문장 전체를 쓴다.
fn unknown_copy() -> BannerMoreUnknownCopy<'static> {
    BannerMoreUnknownCopy {
        reason: t("popup.mouse_capture_banner_menu.unknown_reason"),
        rows: [
            t("popup.mouse_capture_banner_menu.notice_unknown"),
            t("popup.mouse_capture_banner_menu.capture_unknown"),
        ],
    }
}

/// 이름 미상 형태의 셸 크기. 줄을 바꾸는 문장을 담으므로 폭은 `banner-more-menu-max-width` 로 고정하고,
/// 높이는 그 폭에서 잰 사유 줄·구분선·두 행이다.
fn unknown_size(ctx: &egui::Context, th: &Theme) -> (LogicalPx, LogicalPx) {
    let width = th.banner_more_menu_max_width() - th.border_width * 2.0;
    let body = banner_more_unknown_height(ctx, th, unknown_copy(), LogicalPx(row_width(th, width)));
    (width, LogicalPx(menu_size_for(th, width, body.value()).y))
}

/// 메뉴 행이 저장할 foreground 프로그램 이름. trim 뒤 빈 이름은 모르는 것으로 본다.
pub(crate) fn known_app_name<'a>(
    engine: &'a crate::runtime::engine::engine_read::EngineRead<'_>,
    surface_id: u32,
) -> Option<&'a str> {
    engine
        .foreground_name(surface_id)
        .map(tasty_utils::program_stem)
        .filter(|name| !name.trim().is_empty())
}

/// 프로그램 이름에 맞춘 셸 크기. 폭은 넓은 행의 한 줄 폭을 상하한으로 묶고, 높이는 그 폭에서 잰 두 행이다.
fn measured_size(
    ctx: &egui::Context,
    th: &Theme,
    labels: &[BannerMoreLabel<'_>; 2],
) -> (LogicalPx, LogicalPx) {
    let widest = labels
        .iter()
        .map(|l| banner_more_row_natural_width(ctx, th, *l))
        .fold(0.0_f32, f32::max);
    let width = menu_inner_width(th, widest);
    let rows: f32 = labels
        .iter()
        .map(|l| banner_more_row_height(ctx, th, *l, row_width(th, width)))
        .sum();
    (width, LogicalPx(menu_size_for(th, width, rows).y))
}

/// 버튼 `trigger` 아래, 공간이 부족하면 위의 메뉴 자리.
fn place(
    th: &Theme,
    trigger: egui::Rect,
    (width, height): (LogicalPx, LogicalPx),
    screen: egui::Rect,
) -> egui::Pos2 {
    // 셸 테두리는 바깥으로 그리므로 border-box 의 오른쪽 끝이 트리거 오른쪽에 맞도록 테두리만큼 당긴다.
    let bw = th.border_width.value();
    let offset = th.banner_more_menu_offset().value();
    let below = trigger.bottom() + offset + bw;
    let y = if below + height.value() + bw > screen.bottom() {
        trigger.top() - offset - bw - height.value()
    } else {
        below
    };
    egui::pos2(trigger.right() - bw - width.value(), y)
}

/// 이번 프레임에 그린 버튼 자리 `trigger`를 메뉴에 적는다. 창 크기가 바뀌어 버튼이 옮겨졌으면 새 메뉴 자리를
/// 돌려준다. 버튼을 그리지 않은 프레임(`Rect::NOTHING`)에는 메뉴를 옮기지 않는다.
pub(crate) fn follow_trigger(
    menu: &mut MenuPayload,
    trigger: egui::Rect,
    screen: egui::Rect,
) -> Option<egui::Pos2> {
    menu.trigger_rect = trigger;
    if trigger == egui::Rect::NOTHING || trigger == menu.placed_at {
        return None;
    }
    menu.placed_at = trigger;
    Some(place(&theme::theme(), trigger, menu.size, screen))
}

/// 배너의 더보기 버튼에 맞춰 팝업을 연다. 아래 공간이 부족하면 위에 배치한다.
pub fn open(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ctx: &egui::Context,
    scope: &BannerScope,
    trigger_rect: egui::Rect,
) {
    let BannerScope::Surface(surface_id) = scope else {
        return;
    };
    let th = theme::theme();
    let app_name = known_app_name(engine, *surface_id);
    let (width, height) = match app_name {
        Some(name) => measured_size(ctx, &th, &row_labels(name)),
        None => unknown_size(ctx, &th),
    };
    let menu = MenuPayload {
        surface_id: *surface_id,
        trigger_rect,
        placed_at: trigger_rect,
        unknown: app_name.is_none(),
        size: (width, height),
        marked: None,
        pointer: ctx.input(|i| i.pointer.latest_pos()),
    };
    let pos = place(&th, trigger_rect, menu.size, ctx.viewport_rect());

    state.dispatch_intent(
        // 메뉴는 배너가 있는 surface 하나에 작용한다. 배너와 같은 surface 범위로 연다.
        // 같은 패스에 여러 요청이 있어도 처리 순서대로 그때의 상태를 토글한다.
        UiIntent::TogglePopup(
            crate::intent::OpenRequest::new(
                MOUSE_CAPTURE_BANNER_MENU_POPUP_ID,
                tasty_model::popup_kind::PopupScope::Surface(*surface_id),
            )
            .at(pos)
            .focused()
            .with_payload(crate::adapters::ui::popup::PopupPayload::MouseCaptureMenu(
                menu,
            )),
        )
        .from_user_menu("mouse_capture_banner"),
    );
}

pub(crate) enum MenuChoice {
    SuppressHint { surface: u32, app: String },
    DisableCapture(String),
}

/// 이번 프레임의 키가 메뉴에 한 일.
#[derive(Default)]
struct KeyOutcome {
    /// 고른 행이 옮겨졌는지.
    moved: bool,
    /// 실행할 행.
    run: Option<usize>,
}

/// 이번 프레임의 메뉴 조작 누름을 도착한 순서로 소비해 고른 행을 옮긴다. 키 주인이 아니면 아무 일도 하지 않는다.
///
/// 이름 미상 형태(`unknown`)에는 고를 행이 없어 이동 키를 소비만 한다. 고른 행이 없을 때의 Enter·Space는 소비하지 않고
/// ⋯ 버튼의 몫으로 남긴다. 되풀이된 Enter·Space는 행을 실행하지 않는다.
fn take_keys(keys: &mut PopupKeys, marked: &mut Option<usize>, unknown: bool) -> KeyOutcome {
    let super_held = keys.super_held();
    let mut outcome = KeyOutcome::default();
    keys.take_presses_with_repeat(
        |modifiers, key, repeat| {
            super::menu_keys::step(key, modifiers, super_held)
                .map(|step| MenuPress { step, repeat })
        },
        |press| {
            match press.step {
                MenuStep::Next | MenuStep::Previous if unknown => {}
                // 행이 둘이라 다음 행과 앞 행이 같다. 고른 행이 없을 때만 방향이 첫 행을 가른다.
                MenuStep::Next | MenuStep::Previous => {
                    let first = usize::from(press.step == MenuStep::Previous);
                    *marked = Some(marked.map_or(first, |row| 1 - row));
                    outcome.moved = true;
                }
                MenuStep::Run => {
                    let Some(row) = *marked else {
                        return false;
                    };
                    if !press.repeat {
                        outcome.run.get_or_insert(row);
                    }
                }
                MenuStep::Into | MenuStep::Back | MenuStep::Fold => return false,
            }
            true
        },
    );
    outcome
}

/// 열린 메뉴의 행에서 고른 설정만 돌려준다.
pub(crate) fn draw_menu<'a>(
    ui: &mut egui::Ui,
    payload: &mut crate::adapters::ui::popup::PopupPayload,
    keys: &mut PopupKeys,
    foreground_name: impl FnOnce(u32) -> Option<&'a str>,
) -> PopupChoice<MenuChoice> {
    let Some(menu) = payload_of_mut(payload) else {
        return PopupChoice::Close;
    };
    let surface_id = menu.surface_id;
    let th = theme::theme();
    let KeyOutcome { moved, run } = take_keys(keys, &mut menu.marked, menu.unknown);
    if menu.unknown {
        // 비활성 행은 클릭을 받지 않는다. 저장·닫기 없이 메뉴를 유지하고 Esc·바깥 클릭으로만 닫는다.
        let _rows = draw_unknown_rows(ui, &th);
        return PopupChoice::Stay;
    }
    let app_name = foreground_name(surface_id)
        .map(tasty_utils::program_stem)
        .unwrap_or("");
    let rows = draw_menu_rows(ui, &th, row_labels(app_name), menu.marked);

    let pointer = ui.ctx().input(|i| i.pointer.latest_pos());
    let pointed = rows.iter().position(egui::Response::hovered);
    if !moved && pointer != menu.pointer && pointed.is_some() && pointed != menu.marked {
        menu.marked = pointed;
        // 고른 행은 이미 그렸다. 다음 패스에 새 행을 칠한다.
        ui.ctx().request_repaint();
    }
    menu.pointer = pointer;

    match rows.iter().position(egui::Response::clicked).or(run) {
        Some(0) => PopupChoice::Submit(MenuChoice::SuppressHint {
            surface: surface_id,
            app: app_name.to_owned(),
        }),
        Some(_) => PopupChoice::Submit(MenuChoice::DisableCapture(app_name.to_owned())),
        None => PopupChoice::Stay,
    }
}

impl MenuChoice {
    pub(crate) fn apply(self, state: &mut MainViewState) {
        use crate::app::engine_action::SettingsPatch;
        match self {
            Self::SuppressHint { surface, app } => {
                state.dispatch_intent(
                    crate::intent::Intent::PatchSettings(SettingsPatch::SuppressMouseHint(app))
                        .from_user_context_menu(),
                );
                state.banners.close_shown_if_id(
                    &BannerScope::Surface(surface),
                    crate::adapters::ui::notices::banner::defs::BANNER_MOUSE_CAPTURE,
                );
            }
            Self::DisableCapture(app) => {
                state.dispatch_intent(
                    crate::intent::Intent::PatchSettings(SettingsPatch::DisableMouseCapture(app))
                        .from_user_context_menu(),
                );
            }
        }
    }
}

/// 두 행을 간격 없이 붙여 그린다. `marked`는 고른 행이다. 셸 높이(`measured_size`)도 간격 없이 잰다.
fn draw_menu_rows(
    ui: &mut egui::Ui,
    th: &Theme,
    [suppress, disable]: [BannerMoreLabel<'_>; 2],
    marked: Option<usize>,
) -> [egui::Response; 2] {
    ui.spacing_mut().item_spacing.y = 0.0;
    [
        draw_menu_row(ui, th, icons::BELL, suppress, marked == Some(0)),
        draw_menu_row(ui, th, icons::MOUSE, disable, marked == Some(1)),
    ]
}

/// 이름 미상 형태 — 사유 줄, 구분선, 비활성 두 행(알림 bell, 캡처 mouse). 행 사이 간격은 없다.
fn draw_unknown_rows(ui: &mut egui::Ui, th: &Theme) -> [egui::Response; 2] {
    ui.spacing_mut().item_spacing.y = 0.0;
    let paint = |icon: Icon| {
        move |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
            icon.image(rect.height(), c).paint_at(ui, rect)
        }
    };
    let (info, bell, mouse) = (paint(icons::INFO), paint(icons::BELL), paint(icons::MOUSE));
    banner_more_unknown(ui, th, &info, [&bell, &mouse], unknown_copy())
}

fn draw_menu_row(
    ui: &mut egui::Ui,
    th: &Theme,
    icon: Icon,
    label: BannerMoreLabel<'_>,
    marked: bool,
) -> egui::Response {
    banner_more_row(
        ui,
        th,
        &|ui, rect, c| icon.image(rect.height(), c).paint_at(ui, rect),
        label,
        marked,
        false,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ui::popup::PopupAction;

    /// 메뉴가 어떤 사유로 닫히든 그 surface 메뉴의 데이터가 남지 않는다.
    #[test]
    fn closing_the_menu_drops_its_target_for_every_reason() {
        use crate::adapters::ui::popup::PopupCloseReason;
        for reason in [
            PopupCloseReason::Content,
            PopupCloseReason::OutsideClick,
            PopupCloseReason::Escape,
            PopupCloseReason::TargetGone,
        ] {
            let (mut state, mut session) = crate::state::tests::test_state();
            let engine = session.borrow_mut();
            open_menu(&mut state, &engine.read(), 3);
            assert_eq!(open_targets(&state).collect::<Vec<_>>(), vec![3]);
            state
                .popups
                .close_with(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID, reason);
            let _closed = state.popups.take_closed_queue();
            assert_eq!(open_targets(&state).count(), 0, "{reason:?}");
            assert!(
                state
                    .popups
                    .entries_of(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID)
                    .all(|p| payload_of(&p.payload).is_none()),
                "{reason:?}"
            );
        }
    }

    /// 두 surface의 배너 메뉴는 각자 열리고 각자의 대상을 가진다.
    #[test]
    fn menus_of_two_surfaces_keep_their_own_targets() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        e.live.foreground_names.insert(42, "vim".into());
        open_menu(&mut state, &e.read(), 42);
        open_menu(&mut state, &e.read(), 43);
        let mut targets: Vec<u32> = open_targets(&state).collect();
        targets.sort_unstable();
        assert_eq!(targets, vec![42, 43]);
        assert!(!menu(&state, 42).unknown);
        assert!(menu(&state, 43).unknown);
    }

    /// `surface_id` 메뉴 인스턴스의 데이터.
    fn menu(state: &crate::state::MainViewState, surface_id: u32) -> MenuPayload {
        let scope = tasty_model::popup_kind::PopupScope::Surface(surface_id);
        let instance = state
            .popups
            .instance_for(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID, &scope)
            .expect("open");
        *payload_of(&state.popups.instance(instance).expect("instance").payload).expect("payload")
    }

    /// 메뉴 데이터 `m` 으로 그리기 함수를 부른다. 고른 행과 포인터 자리는 `m`에 남는다.
    fn draw_with(
        ui: &mut egui::Ui,
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        m: &mut MenuPayload,
        focused: bool,
    ) -> PopupAction {
        use crate::adapters::ui::popup::{PopupKeyboard, PopupPayload};
        let mut payload = PopupPayload::MouseCaptureMenu(*m);
        let ctx = ui.ctx().clone();
        let mut keys = PopupKeys::new(&ctx, focused, PopupKeyboard::Keys, &Default::default());
        let action =
            crate::adapters::ui::popup::key_input::body_keys::with_body_keys(&ctx, focused, || {
                draw_menu(ui, &mut payload, &mut keys, |id| engine.foreground_name(id))
                    .finish(|choice| choice.apply(state))
            });
        *m = *payload_of(&payload).expect("payload");
        action
    }

    /// 테두리까지 포함한 바깥 폭. 셸 폭에 바깥으로 그리는 테두리 두 줄을 더한다.
    fn outer(th: &Theme, widest: f32) -> f32 {
        menu_inner_width(th, widest).value() + th.border_width.value() * 2.0
    }

    /// 기본 item_spacing 이 0 이 아닌 Ui 에서도 두 행이 붙어 셸 높이의 행 부분과 같다.
    #[test]
    fn the_two_rows_sit_flush_at_the_menu_item_height() {
        let th = theme::theme();
        let ctx = tasty_egui_theme::new_context();
        let mut rows = None;
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(ui.spacing().item_spacing.y > 0.0);
                    let [a, b] = draw_menu_rows(ui, &th, row_labels("vim"), None);
                    rows = Some((a.rect, b.rect));
                })
            });
        })
        .textures_delta
        .clear();
        let (a, b) = rows.expect("rows drawn");
        assert_eq!(b.top() - a.top(), th.menu_item_height().value());
        assert_eq!(b.bottom() - a.top(), th.menu_item_height().value() * 2.0);
    }

    /// 버튼이 옮겨지면 메뉴가 같은 간격으로 따라가고, 버튼이 그대로거나 그려지지 않으면 자리를 바꾸지 않는다.
    #[test]
    fn the_menu_follows_its_button_when_the_window_is_resized() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let engine = session.borrow_mut();
        open_menu(&mut state, &engine.read(), 3);
        let mut m = menu(&state, 3);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2000.0, 1000.0));
        let opened_at = m.trigger_rect;

        assert_eq!(follow_trigger(&mut m, opened_at, screen), None);
        assert_eq!(follow_trigger(&mut m, egui::Rect::NOTHING, screen), None);
        assert_eq!(m.trigger_rect, egui::Rect::NOTHING);
        assert_eq!(
            follow_trigger(&mut m, opened_at, screen),
            None,
            "the same place again"
        );

        let by = egui::vec2(-150.0, 30.0);
        let before = place(&theme::theme(), opened_at, m.size, screen);
        assert_eq!(
            follow_trigger(&mut m, opened_at.translate(by), screen),
            Some(before + by)
        );
        assert_eq!(m.trigger_rect, opened_at.translate(by));
    }

    #[test]
    fn a_short_row_takes_the_min_width() {
        let th = theme::theme();
        assert_eq!(outer(&th, 0.0), th.banner_more_menu_min_width().value());
    }

    #[test]
    fn a_long_row_stops_at_the_max_width() {
        let th = theme::theme();
        let past_max = th.banner_more_menu_max_width().value() * 2.0;
        assert_eq!(
            outer(&th, past_max),
            th.banner_more_menu_max_width().value()
        );
    }

    #[test]
    fn a_row_between_the_bounds_adds_the_padding_and_border() {
        let th = theme::theme();
        let min = th.banner_more_menu_min_width().value();
        let max = th.banner_more_menu_max_width().value();
        let widest = (min + max) * 0.5;
        let expected =
            widest + th.banner_more_menu_padding().value() * 2.0 + th.border_width.value() * 2.0;
        assert!(expected < max, "the sample row must stay under the cap");
        assert_eq!(outer(&th, widest), expected);
    }

    #[test]
    fn the_shell_keeps_the_width_and_fits_two_rows_and_the_padding() {
        let th = theme::theme();
        let width =
            LogicalPx(th.banner_more_menu_max_width().value() - th.border_width.value() * 2.0);
        let size = menu_size_for(&th, width, th.menu_item_height().value() * 2.0);
        assert_eq!(size.x, width.value());
        assert_eq!(
            size.y,
            th.banner_more_menu_padding().value() * 2.0 + th.menu_item_height().value() * 2.0
        );
    }

    /// `surface_id` 메뉴를 그리고 `row` 행을 실제 포인터 누름·뗌으로 클릭한다. 나온 요청을 돌려준다.
    /// 행은 한 줄 높이로 붙어 있으므로 `row` 번째 행의 가운데를 누른다.
    fn click_menu_row(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        surface_id: u32,
        row: usize,
    ) -> Vec<crate::intent::DispatchedIntent> {
        let th = theme::theme();
        let width = th.banner_more_menu_max_width().value();
        let mut m = MenuPayload {
            surface_id,
            trigger_rect: egui::Rect::NOTHING,
            placed_at: egui::Rect::NOTHING,
            unknown: false,
            size: (
                LogicalPx(width),
                LogicalPx(th.menu_item_height().value() * 2.0),
            ),
            marked: None,
            pointer: None,
        };
        let h = th.menu_item_height().value();
        let at = egui::pos2(width * 0.5, h * (row as f32 + 0.5));
        let ctx = tasty_egui_theme::new_context();
        // 새 Area 는 첫 프레임에 크기만 재고 그리지 않으므로 빈 프레임을 먼저 둔다.
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for events in frames {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                egui::Area::new(egui::Id::unique("mouse_capture_menu_test"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ctx, |ui| {
                        ui.set_width(width);
                        ui.set_max_width(width);
                        let _action = draw_with(ui, state, engine, &mut m, true);
                    });
            })
            .textures_delta
            .clear();
        }
        state.take_pending_intents()
    }

    /// 요청 중 설정 패치를 엔진 설정에 적용한다. 본체는 같은 `apply` 로 새 설정을 만든다.
    fn apply_patches(
        intents: &[crate::intent::DispatchedIntent],
        settings: &mut crate::settings::Settings,
    ) -> usize {
        let mut applied = 0;
        for intent in intents {
            if let crate::intent::Intent::PatchSettings(patch) = &intent.body {
                patch.apply(settings);
                applied += 1;
            }
        }
        applied
    }

    /// 대조군: 이름을 아는 surface 에서는 같은 클릭이 그 이름을 두 목록에 저장한다.
    /// 아래 이름 없음 시험의 클릭이 실제로 행에 닿는다는 근거다.
    #[test]
    fn a_known_foreground_name_is_saved_by_each_menu_row() {
        for (raw, displayed) in [
            ("vimtest", "vimtest"),
            ("opencode.ExE", "opencode"),
            ("tool.exe.exe", "tool.exe"),
        ] {
            let (mut state, mut session) = crate::state::tests::test_state();
            let e = session.borrow_mut();
            e.live.foreground_names.insert(42, raw.into());
            assert_eq!(known_app_name(&e.read(), 42), Some(displayed));
            assert_eq!(e.foreground_name(42), Some(raw));
            for row in 0..2 {
                let intents = click_menu_row(&mut state, &e.read(), 42, row);
                assert_eq!(apply_patches(&intents, &mut e.runtime.settings), 1);
            }
            let general = &e.runtime.settings.general;
            assert!(
                general
                    .mouse_capture_banner_blacklist
                    .iter()
                    .any(|n| n == displayed)
            );
            assert!(
                general
                    .mouse_capture_blacklist
                    .iter()
                    .any(|n| n == displayed)
            );
        }
    }

    /// 메뉴를 실제처럼 연다. `open` 이 이름으로 형태(정상·이름 미상)와 크기를 정한다.
    fn open_menu(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        surface_id: u32,
    ) {
        let ctx = tasty_egui_theme::new_context();
        let trigger = egui::Rect::from_min_size(egui::pos2(600.0, 40.0), egui::vec2(24.0, 24.0));
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            open(
                state,
                engine,
                ctx,
                &BannerScope::Surface(surface_id),
                trigger,
            );
        })
        .textures_delta
        .clear();
        for intent in state.take_pending_intents() {
            if let crate::intent::Intent::Ui(UiIntent::TogglePopup(request)) = &intent.body {
                crate::intent::popup::toggle(state, request, true);
            }
        }
    }

    /// 열린 메뉴(열 때 잰 크기)를 그리고 `events` 프레임을 차례로 보낸다. 나온 요청과 Close 여부를 돌려준다.
    fn run_menu(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        surface_id: u32,
        frames: Vec<Vec<egui::Event>>,
    ) -> (Vec<crate::intent::DispatchedIntent>, bool) {
        let (intents, closed, _) = run_menu_focused(state, engine, surface_id, frames, true);
        (intents, closed)
    }

    /// `run_menu`와 같지만 메뉴 인스턴스의 포커스를 정하고, 닫기 사유가 Escape였는지도 돌려준다.
    fn run_menu_focused(
        state: &mut crate::state::MainViewState,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        surface_id: u32,
        frames: Vec<Vec<egui::Event>>,
        focused: bool,
    ) -> (Vec<crate::intent::DispatchedIntent>, bool, bool) {
        let mut m = menu(state, surface_id);
        let (width, _) = m.size;
        let ctx = tasty_egui_theme::new_context();
        let mut closed = false;
        let mut escaped = false;
        for events in std::iter::once(vec![]).chain(frames) {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                egui::Area::new(egui::Id::unique("mouse_capture_menu_test"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ctx, |ui| {
                        ui.set_width(width.value());
                        ui.set_max_width(width.value());
                        closed |= match draw_with(ui, state, engine, &mut m, focused) {
                            PopupAction::Close => true,
                            PopupAction::CloseBy(reason) => {
                                escaped =
                                    reason == crate::adapters::ui::popup::PopupCloseReason::Escape;
                                true
                            }
                            _ => false,
                        };
                    });
            })
            .textures_delta
            .clear();
        }
        (state.take_pending_intents(), closed, escaped)
    }

    /// 메뉴 높이 전체를 위에서 아래로 4px 간격으로 누르고 떼는 프레임들. 사유 줄·구분선·두 행을 모두 지난다.
    fn sweep_clicks(state: &crate::state::MainViewState, surface_id: u32) -> Vec<Vec<egui::Event>> {
        let (width, height) = menu(state, surface_id).size;
        let x = width.value() * 0.5;
        let mut frames = Vec::new();
        let mut y = 1.0;
        while y < height.value() {
            let at = egui::pos2(x, y);
            frames.push(vec![egui::Event::PointerMoved(at)]);
            frames.push(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }]);
            frames.push(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            y += 4.0;
        }
        frames
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    fn push_banner(state: &mut crate::state::MainViewState, surface_id: u32) {
        state.banners.push(
            crate::adapters::ui::notices::banner::BannerState::persistent(
                crate::adapters::ui::notices::banner::defs::BANNER_MOUSE_CAPTURE,
                BannerScope::Surface(surface_id),
            ),
        );
    }

    fn banner_shown(state: &crate::state::MainViewState, surface_id: u32) -> bool {
        state.banners.shown_banners().any(|b| {
            b.id == crate::adapters::ui::notices::banner::defs::BANNER_MOUSE_CAPTURE
                && b.scope == BannerScope::Surface(surface_id)
        })
    }

    /// 이름이 없거나(원격 mirror·첫 조회 전·조회 실패) 공백뿐이면 이름 미상 형태로 열고 폭은 288 이다.
    /// 이름을 알면 정상 형태다.
    #[test]
    fn open_picks_the_unknown_form_without_a_name_at_the_max_width() {
        let th = theme::theme();
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        e.live.foreground_names.insert(43, "vim".into());
        e.live.foreground_names.insert(44, "  ".into());
        for (sid, unknown) in [(42, true), (43, false), (44, true)] {
            open_menu(&mut state, &e.read(), sid);
            assert_eq!(menu(&state, sid).surface_id, sid);
            assert_eq!(menu(&state, sid).unknown, unknown, "{sid}");
            if unknown {
                let (width, height) = menu(&state, sid).size;
                assert_eq!(
                    width.value() + th.border_width.value() * 2.0,
                    th.banner_more_menu_max_width().value()
                );
                // 사유 줄과 구분선이 두 행 위에 더해진다.
                assert!(
                    height.value()
                        > th.banner_more_menu_padding().value() * 2.0
                            + th.menu_item_height().value() * 2.0
                );
            }
        }
    }

    /// 첫 busy 폴링 전에는 foreground 이름이 없다(`foreground_names` 항목 없음).
    /// 이 상태에서 연 메뉴의 어디를 눌러도 어느 목록에도 항목이 생기지 않고, 메뉴와 배너가 그대로 남는다.
    #[test]
    fn unknown_form_clicks_save_nothing_and_keep_the_menu_and_the_banner() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        assert_eq!(e.foreground_name(42), None);
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        let frames = sweep_clicks(&state, 42);
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, frames);
        assert!(intents.is_empty(), "{} intents", intents.len());
        assert!(!closed, "the menu stays open");
        assert_eq!(open_targets(&state).collect::<Vec<_>>(), vec![42]);
        assert!(banner_shown(&state, 42), "the banner stays");
    }

    /// 대조군: 이름을 알면 같은 훑기가 행을 눌러 설정을 저장하고 메뉴를 닫는다.
    /// 위 시험의 클릭이 행 자리에 닿는다는 근거다.
    #[test]
    fn the_same_sweep_acts_when_the_name_is_known() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        e.live.foreground_names.insert(42, "vimtest".into());
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        let frames = sweep_clicks(&state, 42);
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, frames);
        assert!(!intents.is_empty());
        assert!(closed);
    }

    /// mirror는 서버가 보낸 원격 이름으로 같은 행을 활성화하고 그 이름을 저장한다.
    #[test]
    fn a_mirror_name_from_the_server_enables_the_rows() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let mut e = session.borrow_mut();
        e.set_mirror_surface_foreground(42, Some("vimtest".into()));
        assert_eq!(known_app_name(&e.read(), 42), Some("vimtest"));
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        assert!(!menu(&state, 42).unknown);
        let frames = sweep_clicks(&state, 42);
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, frames);
        assert!(!intents.is_empty());
        assert!(closed);
    }

    /// 열린 동안 이름이 생겨도 형태를 바꾸지 않는다. 같은 메뉴는 계속 비활성이고, 다음 열기에 정상 행이다.
    #[test]
    fn a_name_arriving_while_open_waits_for_the_next_open() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        open_menu(&mut state, &e.read(), 42);
        e.live.foreground_names.insert(42, "vimtest".into());
        let frames = sweep_clicks(&state, 42);
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, frames);
        assert!(intents.is_empty() && !closed);
        assert!(menu(&state, 42).unknown);
        open_menu(&mut state, &e.read(), 42);
        assert_eq!(open_targets(&state).count(), 0);
        open_menu(&mut state, &e.read(), 42);
        assert!(!menu(&state, 42).unknown);
    }

    /// 이름을 아는 메뉴 `m`을 그리고 `events` 프레임을 차례로 보낸다. 프레임마다 본문을 그린 뒤의 고른 행과, 입력에
    /// 남은 키 누름을 돌려준다.
    fn marks(
        m: &mut MenuPayload,
        frames: Vec<Vec<egui::Event>>,
        focused: bool,
    ) -> Vec<(Option<usize>, Vec<egui::Key>)> {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        e.live
            .foreground_names
            .insert(m.surface_id, "vimtest".into());
        let width = m.size.0.value();
        let ctx = tasty_egui_theme::new_context();
        let mut seen = Vec::new();
        for events in frames {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                egui::Area::new(egui::Id::unique("mouse_capture_menu_test"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ctx, |ui| {
                        ui.set_width(width);
                        ui.set_max_width(width);
                        let _action = draw_with(ui, &mut state, &e.read(), m, focused);
                    });
                let left = ctx.input(|i| {
                    i.events
                        .iter()
                        .filter_map(|event| match event {
                            egui::Event::Key { key, .. } => Some(*key),
                            _ => None,
                        })
                        .collect()
                });
                seen.push((m.marked, left));
            })
            .textures_delta
            .clear();
        }
        seen
    }

    /// 포인터가 `pointer`에 있을 때 연, 이름을 아는 메뉴의 데이터.
    fn known_menu(pointer: Option<egui::Pos2>) -> MenuPayload {
        let th = theme::theme();
        MenuPayload {
            surface_id: 42,
            trigger_rect: egui::Rect::NOTHING,
            placed_at: egui::Rect::NOTHING,
            unknown: false,
            size: (
                th.banner_more_menu_max_width(),
                LogicalPx(th.menu_item_height().value() * 2.0),
            ),
            marked: None,
            pointer,
        }
    }

    /// 연 직후 포인터 아래의 행은 고르지 않는다. 실제로 움직인 포인터가 행을 고르고, 행을 벗어나도 고른 행은 남는다.
    /// 멈춘 포인터는 키로 고른 행을 되돌리지 않는다.
    #[test]
    fn only_a_pointer_that_moved_marks_a_row() {
        let h = theme::theme().menu_item_height().value();
        let first = egui::pos2(50.0, h * 0.5);
        let second = egui::pos2(50.0, h * 1.5);
        let to = |pos| vec![egui::Event::PointerMoved(pos)];
        let mut m = known_menu(Some(first));
        let seen = marks(
            &mut m,
            vec![
                vec![],
                to(first),
                vec![],
                to(second),
                key(egui::Key::ArrowDown),
                vec![],
                to(second + egui::vec2(1.0, 0.0)),
                to(egui::pos2(50.0, h * 10.0)),
            ],
            true,
        );
        let rows: Vec<_> = seen.into_iter().map(|(row, _)| row).collect();
        assert_eq!(
            rows,
            [
                None,
                None,
                None,
                Some(1),
                Some(0),
                Some(0),
                Some(1),
                Some(1)
            ]
        );
    }

    /// 고른 행이 없으면 Enter·Space를 소비하지 않는다. ⋯ 버튼이 그 누름으로 메뉴를 닫는다.
    #[test]
    fn enter_and_space_without_a_marked_row_stay_in_the_input() {
        for press in [egui::Key::Enter, egui::Key::Space] {
            let seen = marks(&mut known_menu(None), vec![vec![], key(press)], true);
            assert_eq!(seen[1], (None, vec![press]));
            let seen = marks(
                &mut known_menu(None),
                vec![vec![], key(egui::Key::Tab), key(press)],
                true,
            );
            assert_eq!(seen[1], (Some(0), vec![]));
            assert_eq!(seen[2], (Some(0), vec![]), "the marked row takes {press:?}");
        }
    }

    /// 누르고 있어 되풀이된 Enter·Space는 고른 행을 실행하지 않고, ⋯ 버튼에도 가지 않는다.
    #[test]
    fn a_repeated_enter_runs_nothing() {
        for (repeat, expected) in [(true, None), (false, Some(1))] {
            let ctx = tasty_egui_theme::new_context();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                // egui는 눌린 적 없는 키의 되풀이 표시를 지운다. 되풀이를 그대로 본문에 준다.
                ctx.input_mut(|i| {
                    for event in &mut i.events {
                        if let egui::Event::Key { repeat: r, .. } = event {
                            *r = repeat;
                        }
                    }
                });
                let keyboard = crate::adapters::ui::popup::PopupKeyboard::Keys;
                let mut keys = PopupKeys::new(ctx, true, keyboard, &Default::default());
                let outcome = take_keys(&mut keys, &mut Some(1), false);
                assert_eq!(outcome.run, expected, "repeat={repeat}");
                assert!(ctx.input(|i| i.events.is_empty()), "repeat={repeat}");
            })
            .textures_delta
            .clear();
        }
    }

    /// 키 포커스가 없는 메뉴는 Tab·↓로 행을 고르지 않는다.
    #[test]
    fn an_unfocused_menu_marks_no_row_with_keys() {
        for press in [egui::Key::Tab, egui::Key::ArrowDown] {
            let seen = marks(&mut known_menu(None), vec![vec![], key(press)], false);
            assert_eq!(seen[1], (None, vec![press]));
        }
    }

    /// 이름 미상 형태에서 화살표·Tab·Enter·Space 는 저장도 닫기도 하지 않고, Esc 만 평소처럼 닫는다.
    /// 비활성 행이 포커스를 받지 않는다는 근거는 위젯 시험 `the_disabled_rows_never_take_focus` 다.
    #[test]
    fn unknown_form_keys_save_nothing_and_escape_is_left_to_the_popup_layer() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        let keys = [
            egui::Key::ArrowDown,
            egui::Key::Enter,
            egui::Key::ArrowDown,
            egui::Key::Space,
            egui::Key::ArrowUp,
            egui::Key::Tab,
            egui::Key::Enter,
        ];
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, keys.map(key).to_vec());
        assert!(intents.is_empty() && !closed);
        assert!(banner_shown(&state, 42));
        let (intents, closed) = run_menu(&mut state, &e.read(), 42, vec![key(egui::Key::Escape)]);
        assert!(intents.is_empty());
        // 본문은 Esc 를 읽지 않는다. 닫기는 팝업 층 중앙 단계가 선언대로 정한다(T-4a3-25).
        assert!(!closed);
    }

    /// Given 다른 surface의 메뉴가 포커스를 가졌을 때, When Escape를 누르면, Then 포커스 없는 이 메뉴는 열린 채다.
    #[test]
    fn an_unfocused_menu_ignores_escape() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        let escape = vec![key(egui::Key::Escape)];
        let (_, closed, _) = run_menu_focused(&mut state, &e.read(), 42, escape, false);
        assert!(!closed);
    }

    /// When 포커스를 가진 메뉴에서 Escape를 누르면, Then 본문은 닫지 않는다. 본문은 Esc 를 읽지 않는다. 닫기는 팝업 층 중앙 단계가 선언대로 정한다(T-4a3-25).
    #[test]
    fn the_menu_body_leaves_escape_to_the_popup_layer() {
        let (mut state, mut session) = crate::state::tests::test_state();
        let e = session.borrow_mut();
        push_banner(&mut state, 42);
        open_menu(&mut state, &e.read(), 42);
        let escape = vec![key(egui::Key::Escape)];
        let (_, closed, escaped) = run_menu_focused(&mut state, &e.read(), 42, escape, true);
        assert!(!closed && !escaped);
    }

    /// ja 처럼 고정 문구가 상한 폭을 넘는 행이 있으면 메뉴는 288 에 머물고 셸이 그 행만큼 높아진다.
    /// 그린 두 행의 높이 합이 열 때 잰 셸 높이와 같아야 셸이 행을 자르지 않는다.
    #[test]
    fn a_wrapped_row_keeps_the_max_width_and_the_shell_fits_the_drawn_rows() {
        let th = theme::theme();
        let labels = [
            BannerMoreLabel {
                prefix: "",
                app: "vim",
                suffix: "についてこのお知らせをオフにする",
            },
            BannerMoreLabel {
                prefix: "",
                app: "vim",
                suffix: "についてマウスキャプチャを常に無効にする",
            },
        ];
        let ctx = tasty_egui_theme::new_context();
        let mut measured = None;
        let mut drawn = None;
        for _ in 0..2 {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                let (width, height) = measured_size(ctx, &th, &labels);
                measured = Some((width, height));
                egui::Area::new(egui::Id::unique("menu")).show(ctx, |ui| {
                    ui.set_width(row_width(&th, width));
                    ui.set_max_width(row_width(&th, width));
                    let [a, b] = draw_menu_rows(ui, &th, labels, None);
                    drawn = Some(b.rect.bottom() - a.rect.top());
                });
            })
            .textures_delta
            .clear();
        }
        let (width, height) = measured.expect("measured");
        assert_eq!(
            width.value() + th.border_width.value() * 2.0,
            th.banner_more_menu_max_width().value()
        );
        let pad = th.banner_more_menu_padding().value();
        let rows = height.value() - pad * 2.0;
        assert!(rows > th.menu_item_height().value() * 2.0, "a row wrapped");
        assert_eq!(drawn.expect("drawn"), rows);
    }

    /// 메뉴는 배너가 있는 surface 하나에 작용하므로 그 surface 범위로 연다.
    #[test]
    fn two_activations_in_one_pass_close_the_same_menu() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        for def in crate::adapters::ui::popup::defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let ctx = tasty_egui_theme::new_context();
        let mut engine = session.borrow_mut();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            for _ in 0..2 {
                open(
                    &mut state,
                    &engine.read(),
                    ctx,
                    &BannerScope::Surface(101),
                    egui::Rect::from_min_size(egui::pos2(300.0, 40.0), egui::vec2(24.0, 24.0)),
                );
            }
        })
        .textures_delta
        .clear();
        let intents = state.take_pending_intents();
        assert_eq!(intents.len(), 2);
        for (i, intent) in intents.into_iter().enumerate() {
            crate::intent::popup::handle(&mut state, &mut engine, &intent);
            assert_eq!(open_targets(&state).count(), 1 - i);
        }
    }

    #[test]
    fn the_menu_opens_in_the_banner_surface() {
        let (mut state, mut session) = crate::state::tests::two_pane_fixture();
        let mut engine = session.borrow_mut();
        for def in crate::adapters::ui::popup::defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let ctx = tasty_egui_theme::new_context();
        let trigger = egui::Rect::from_min_size(egui::pos2(300.0, 40.0), egui::vec2(24.0, 24.0));
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            open(
                &mut state,
                &engine.read(),
                ctx,
                &BannerScope::Surface(101),
                trigger,
            );
        })
        .textures_delta
        .clear();
        for intent in state.take_pending_intents() {
            crate::intent::popup::handle(&mut state, &mut engine, &intent);
        }
        assert_eq!(
            state.popups.open_scope(MOUSE_CAPTURE_BANNER_MENU_POPUP_ID),
            Some(&tasty_model::popup_kind::PopupScope::Surface(101))
        );
    }
}
