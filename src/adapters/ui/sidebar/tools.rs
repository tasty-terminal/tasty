//! 바의 Tools 항목 — 도구 메뉴를 드롭다운으로 연다.
//!
//! 메뉴는 연 항목 쪽(정본 `placeDropdown`)에 놓고 room(타이틀바 아래 창) 안에 둔다(`keepInRoom`). 열 때 한 번이 아니라
//! 매 프레임 그 프레임의 항목 자리·메뉴 크기·창 크기로 다시 놓는다([`follow_tools_anchor`]).

use tasty_bay_layout::BaySide;

use crate::state::MainViewState;

/// 도구 메뉴 팝업 id.
pub(crate) const TOOLS_MENU: &str = "tools_menu";

/// 바에서 연 도구 메뉴의 출처. 메뉴가 열린 동안 창 상태에 남는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolsMenuAnchor {
    /// 연 항목이 놓인 바의 변.
    pub(crate) side: BaySide,
    /// 상·하 바에서 열었으면 그 도구 모음의 목록 위치. 사이드바는 `None`이다.
    pub(crate) widget: Option<usize>,
    /// 열 때 그 바의 유효 위젯 목록(종류와 길이). 목록이 바뀌면(위치 키가 다른 위젯 인스턴스를 가리킬 수 있어)
    /// 메뉴를 닫는다.
    pub(crate) list: Vec<crate::adapters::ui::bars::WidgetKey>,
    /// 열기 요청을 보낸 패스 번호. 요청이 Intent로 반영되기 전(그 패스와 다음 패스)에는 메뉴가 아직 닫혀 있어도
    /// 출처를 지운다고 보지 않는다. 메뉴가 열린 것을 본 뒤 `None`이다.
    pub(crate) requested_pass: Option<u64>,
}

/// 항목 `btn_rect`에서 도구 메뉴를 연다. 첫 프레임부터 지금 항목으로 잰 크기의 자리에 연다. `widget`은 상·하 바
/// 도구 모음의 목록 위치(사이드바는 `None`), `list`는 그 바의 지금 유효 위젯 목록이다.
pub(crate) fn open_tools_menu(
    ctx: &egui::Context,
    state: &mut MainViewState,
    btn_rect: egui::Rect,
    side: BaySide,
    widget: Option<usize>,
    list: Vec<crate::adapters::ui::bars::WidgetKey>,
) {
    let payload = crate::adapters::ui::tools_menu::measure_on_open(ctx, state);
    let placed = menu_rect(ctx, state, &payload, btn_rect, side);
    state.tools_menu_anchor = Some(ToolsMenuAnchor {
        side,
        widget,
        list,
        requested_pass: Some(ctx.cumulative_pass_nr()),
    });
    state.dispatch_intent(
        crate::intent::UiIntent::OpenPopup(
            crate::intent::OpenRequest::new(
                TOOLS_MENU,
                crate::model::popup_kind::PopupScope::Window,
            )
            .at(placed.min)
            .focused()
            .with_payload(payload),
        )
        .from_user_menu("tools_button"),
    );
}

/// 이 바(`side`)의 Tools 항목이 연 메뉴가 지금 열려 있는지. 열린 동안 그 항목을 누름 바탕으로 그린다.
pub(crate) fn opened_from(state: &MainViewState, side: BaySide) -> bool {
    state.popups.is_open(TOOLS_MENU)
        && state
            .tools_menu_anchor
            .as_ref()
            .is_some_and(|anchor| anchor.side == side)
}

/// 상·하 바 `side`의 도구 모음이 연 메뉴가 지금 열려 있으면 그 도구 모음의 목록 위치.
pub(crate) fn opened_from_bar(state: &MainViewState, side: BaySide) -> Option<usize> {
    if !state.popups.is_open(TOOLS_MENU) {
        return None;
    }
    state
        .tools_menu_anchor
        .as_ref()
        .filter(|anchor| anchor.side == side)
        .and_then(|anchor| anchor.widget)
}

/// 항목 자리를 모르는 패스: 메뉴의 지금 바깥 사각형을 지금 필요 크기로 room 안에 둔다(창 전체가 아니라 타이틀바
/// 아래).
fn keep_menu_in_room(
    ctx: &egui::Context,
    state: &mut MainViewState,
    payload: crate::adapters::ui::popup::PopupPayload,
) {
    let border = crate::theme::theme().border_width.value();
    let needed = crate::adapters::ui::tools_menu::tools_menu_size(state, &payload)
        + egui::vec2(border, border) * 2.0;
    let crate::adapters::ui::popup::PopupPayload::ToolsMenu { inner_width } = payload else {
        return;
    };
    let room = room(ctx);
    for popup in state.popups.entries_of_mut(TOOLS_MENU) {
        let outer =
            tasty_sidebar::keep_in_room(popup.pos - egui::vec2(border, border), needed, room);
        let inner = outer.shrink(border);
        popup.payload = crate::adapters::ui::popup::PopupPayload::ToolsMenu { inner_width };
        popup.pos = inner.min;
        popup.set_needed_size(inner.size());
    }
}

/// room: 타이틀바 아래 창(egui 논리 좌표).
pub(crate) fn room(ctx: &egui::Context) -> egui::Rect {
    let screen = ctx.screen_rect();
    let top = crate::theme::theme().titlebar_height.value();
    egui::Rect::from_min_max(egui::pos2(screen.left(), screen.top() + top), screen.max)
}

/// 도구 메뉴의 본문 사각형(팝업 `pos`·`size`). 정렬과 room 제한은 테두리를 포함한 바깥 사각형으로 하고, 본문은
/// 그 안쪽이다(렌더러가 본문 바깥에 테두리를 긋는다).
fn menu_rect(
    ctx: &egui::Context,
    state: &MainViewState,
    payload: &crate::adapters::ui::popup::PopupPayload,
    btn_rect: egui::Rect,
    side: BaySide,
) -> egui::Rect {
    let border = crate::theme::theme().border_width.value();
    let needed = crate::adapters::ui::tools_menu::tools_menu_size(state, payload);
    let outer = tasty_sidebar::place_dropdown(
        side,
        btn_rect,
        needed + egui::vec2(border, border) * 2.0,
        room(ctx),
    );
    outer.shrink(border)
}

/// 바에서 연 도구 메뉴를 이번 프레임 항목 자리에 다시 놓는다. 팝업 입력 판정과 그리기보다 먼저 부른다.
///
/// 메뉴를 연 바가 숨거나 꺼졌거나, 사이드바의 변이나 그 바의 유효 위젯 목록이 열 때와 달라졌으면 메뉴를 닫는다.
/// 이번 패스에 항목을 그리지 않았으면(잘려 보이지 않음) 자리는 그대로 두되 지금 크기로 room 안에 둔다. 폭과 높이는
/// 지금 항목(내장·플러그인)에서 다시 잰다. 열기 요청이 Intent로 반영되기 전 패스에는 출처를 지운다고 보지 않는다.
pub(crate) fn follow_tools_anchor(
    ctx: &egui::Context,
    state: &mut MainViewState,
    settings: &crate::settings::Settings,
) {
    if !state.popups.is_open(TOOLS_MENU) {
        // 이번 패스나 앞 패스에 보낸 열기 요청은 아직 Intent로 반영되지 않았을 수 있다. 그동안은 출처를 지킨다.
        let pending = state
            .tools_menu_anchor
            .as_ref()
            .and_then(|anchor| anchor.requested_pass)
            .is_some_and(|pass| ctx.cumulative_pass_nr() <= pass + 1);
        if !pending {
            state.tools_menu_anchor = None;
        }
        return;
    }
    let Some(mut anchor) = state.tools_menu_anchor.clone() else {
        return;
    };
    if anchor.requested_pass.take().is_some() {
        state.tools_menu_anchor = Some(anchor.clone());
    }
    let shown = match anchor.side {
        BaySide::Left | BaySide::Right => {
            crate::adapters::ui::bay::sidebar_side(&state.bay_layout) == Some(anchor.side)
                && crate::adapters::ui::bay::sidebar_shown(&state.bay_layout)
        }
        BaySide::Top | BaySide::Bottom => state.bay_layout.is_shown(anchor.side),
    };
    let holds =
        shown && crate::adapters::ui::bars::widget_list(settings, anchor.side) == anchor.list;
    if !holds {
        // intent-exempt: 연 바가 사라진 메뉴의 수명 정리. 포커스·선택은 바꾸지 않는다.
        state.popups.close(TOOLS_MENU);
        state.tools_menu_anchor = None;
        return;
    }
    let button = match anchor.widget {
        None => tasty_sidebar::SidebarAnchor::Tools.rect(ctx),
        Some(widget) => tasty_sidebar::SidebarAnchor::Tools.bar_rect(
            ctx,
            tasty_sidebar::SidebarScope::MAIN,
            crate::adapters::ui::bars::bar_name(anchor.side),
            widget,
        ),
    };
    let payload = crate::adapters::ui::tools_menu::measure_on_open(ctx, state);
    let Some(button) = button else {
        // 항목이 잘려 이번 패스에 그리지 않았다. 자리는 그대로 두되 지금 크기와 room 안에 둔다.
        keep_menu_in_room(ctx, state, payload);
        return;
    };
    let placed = menu_rect(ctx, state, &payload, button, anchor.side);
    let inner_width = match payload {
        crate::adapters::ui::popup::PopupPayload::ToolsMenu { inner_width } => inner_width,
        _ => return,
    };
    // intent-exempt: 매 프레임 자리·크기를 입력 판정과 그리기 전에 갱신한다. Intent 큐는 한 프레임 지연을 만든다.
    for popup in state.popups.entries_of_mut(TOOLS_MENU) {
        popup.payload = crate::adapters::ui::popup::PopupPayload::ToolsMenu { inner_width };
        popup.pos = placed.min;
        popup.set_needed_size(placed.size());
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;
