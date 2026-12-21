//! 숨긴 사이드바를 다시 여는 탭. 사이드바마다 하나이고 그 사이드바가 있던 변에 붙으며, 누르면 그 사이드바만 보인다.

use tasty_ui_widgets::{BarReopenEdge, bar_reopen_button, bar_reopen_rect};

use crate::state::MainViewState;

/// 왼쪽(0)·오른쪽(1) 사이드바 탭의 Area id. 왼쪽은 지금 값을 그대로 쓴다(결정 C8).
const REOPEN_AREA_IDS: [&str; 2] = ["sidebar_reopen_tab", "right_sidebar_reopen_tab"];

/// 왼쪽(0)·오른쪽(1) 사이드바 탭이 그려지는 층. 배너 층의 하위 층으로 묶여 탭 바·상태 바 위에 선다
/// (`enforce_foreground_z_order`).
pub(crate) fn reopen_layer_id(slot: usize) -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique(REOPEN_AREA_IDS[slot]),
    )
}

/// 이번 프레임 배치에서 숨은 사이드바마다 탭을 그리고 그린 탭의 층을 돌려준다. 배너 카드와 겹치는 프레임에는 그리지
/// 않고 입력도 받지 않는다.
pub(crate) fn draw_sidebar_reopen_tabs(
    ctx: &egui::Context,
    state: &mut MainViewState,
    scale_factor: f32,
) -> Vec<egui::LayerId> {
    let was_shown = std::mem::take(&mut state.sidebar_reopen_shown);
    state.sidebar_reopen_tip = [None; 2];
    let mut layers = Vec::new();
    for side in super::super::super::chrome::bay::SIDEBAR_SIDES {
        if draw_tab(ctx, state, side, scale_factor) {
            layers.push(reopen_layer_id(
                super::super::super::chrome::bay::sidebar_slot(side),
            ));
        }
    }
    // 탭이 포인터 아래에서 사라지면 포인터가 움직이지 않아도 창이 리사이즈 커서를 다시 판정한다. 직전 탭 사각형 안에
    // 있던 포인터가 이번 탭 사각형 밖이면 요청한다.
    if let Some(pos) = ctx.pointer_latest_pos()
        && was_shown
            .iter()
            .zip(state.sidebar_reopen_shown.iter())
            .any(|(before, now)| {
                before.is_some_and(|r| r.contains(pos)) && !now.is_some_and(|r| r.contains(pos))
            })
    {
        state.recheck_resize_cursor = true;
    }
    layers
}

/// 시험용: 숨은 사이드바의 탭을 모두 그리고 하나라도 그렸으면 참이다.
#[cfg(test)]
pub(crate) fn draw_reopen_tab(
    ctx: &egui::Context,
    state: &mut MainViewState,
    scale_factor: f32,
) -> bool {
    !draw_sidebar_reopen_tabs(ctx, state, scale_factor).is_empty()
}

/// 다시 여는 탭이 붙는 작업 영역의 변. 사이드바가 선 변과 같다. 작업 영역은 비켜서지 않으므로 오른쪽 탭은 맨
/// 오른쪽 pane 탭 줄의 마지막 16px, 곧 탭 줄 오른쪽 끝 빈 칸(`tab-strip-action-slot`)의 끝을 덮는다. 탭이 넘쳐도 스크롤
/// 화살표와 `+`는 그 빈 칸 왼쪽에 서므로, 넘치든 아니든 탭은 빈 칸만 덮고 화살표·`+`·탭은 덮지 않는다(정본 탭 줄
/// 규격과 다시 여는 탭 노트, tasty-page f7c3c790).
fn reopen_edge(side: tasty_bay_layout::BaySide) -> BarReopenEdge {
    match side {
        tasty_bay_layout::BaySide::Right => BarReopenEdge::Right,
        _ => BarReopenEdge::Left,
    }
}

/// 그릴 탭 하나: 그 Area의 id, 붙는 변, 변을 따라 선 자리(없으면 위젯 기본 자리), 툴팁 문구.
struct Tab {
    id: &'static str,
    edge: BarReopenEdge,
    along: Option<f32>,
    label: &'static str,
}

/// 그린 탭의 결과. `shown`은 크기를 잰 뒤 보이게 그린 사각형, `tip`은 보이는 툴팁 사각형이다.
struct Drawn {
    shown: Option<egui::Rect>,
    tip: Option<egui::Rect>,
    clicked: bool,
}

/// 탭 하나를 `area`(타이틀바 아래, Bay가 차지하고 남은 영역)의 변에 그린다. 배너 카드와 겹치면 그리지 않는다(`None`).
fn draw_one(
    ctx: &egui::Context,
    state: &mut MainViewState,
    th: &tasty_type_appearance::theme::Theme,
    area: egui::Rect,
    tab: &Tab,
) -> Option<Drawn> {
    let rect = bar_reopen_rect(th, area, tab.edge, tab.along);
    if state.banners.card_rects().any(|card| card.intersects(rect)) {
        return None;
    }
    let id = egui::Id::unique(tab.id);
    // egui는 처음 만드는 Area를 한 패스 동안 보이지 않게 그리며 크기를 잰다. 그 패스의 탭은 보이지 않으므로 창 입력도
    // 탭으로 보지 않는다.
    let sized = ctx.memory(|memory| memory.area_rect(id).is_some());
    let response = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        // 크기를 재는 패스도 탭 크기로 잡고 입력을 받지 않는다. 지정하지 않으면 그 패스가 기본 크기(600×400)의
        // 클릭 사각형을 등록해 다음 패스의 탭 밖 누름을 가로챈다.
        .default_size(rect.size())
        .interactable(sized)
        // 포인터만 받는다. 지정하지 않으면 Area 자체가 키보드 정지점(`Sense::click()`)을 만든다.
        .sense(egui::Sense::CLICK)
        .show(ctx, |ui| {
            bar_reopen_button(ui, th, rect, tab.edge, tab.label)
        })
        .inner;
    let mut drawn = Drawn {
        shown: None,
        tip: None,
        clicked: response.clicked(),
    };
    if sized {
        drawn.shown = Some(rect);
        // 툴팁은 작업 영역 쪽으로 뜨므로 WebView 위에 설 수 있다. 보이는 툴팁의 사각형도 구멍으로 남긴다.
        let tip = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique(response.id));
        drawn.tip = ctx.memory(|memory| {
            memory
                .areas()
                .is_visible(&tip)
                .then(|| memory.area_rect(tip.id))
                .flatten()
        });
        // 탭은 창 가장자리에 붙어 있다. 탭 위에서는 창 크기 조절보다 탭이 먼저다. 누름의 양보는 창이 egui 전달 전에
        // 탭 사각형과 층으로 판정하고(`pointer_on_reopen_tab`), 여기서는 이번 패스의 포인터로 리사이즈 커서를 거둔다.
        if ctx
            .pointer_latest_pos()
            .is_some_and(|pos| rect.contains(pos))
        {
            state.pending_resize_cursor = None;
        }
    }
    Some(drawn)
}

/// 다시 여는 탭의 기준 영역(egui 논리 좌표).
fn area(ctx: &egui::Context, state: &MainViewState, scale_factor: f32) -> egui::Rect {
    super::super::super::chrome::bay::reopen_area(
        ctx.viewport_rect(),
        &state.bay_layout,
        super::super::super::titlebar::top_inset(scale_factor),
        scale_factor,
    )
}

/// `side` 사이드바가 켜졌고 이번 프레임 배치에서 숨었으면 그 탭을 그린다. 그렸으면 참이다.
fn draw_tab(
    ctx: &egui::Context,
    state: &mut MainViewState,
    side: tasty_bay_layout::BaySide,
    scale_factor: f32,
) -> bool {
    let folded = state.bay_layout.bay(side).is_some_and(|bay| bay.hidden);
    if !folded {
        return false;
    }
    let slot = super::super::super::chrome::bay::sidebar_slot(side);
    let th = crate::theme::theme();
    let area = area(ctx, state, scale_factor);
    // 기록은 접기 버튼 위 끝을 타이틀바 아래 끝에서 잰 값이다. 탭은 작업 영역 변을 따라 서므로 작업 영역 위 끝과
    // 타이틀바 아래 끝의 차이(보이는 상단바의 두께)를 뺀다. 사이드바에 접기 버튼(머리 행 버튼이나 Collapse 항목)이 없으면 기본 자리다.
    let titlebar = super::super::super::titlebar::top_inset(scale_factor)
        .to_logical(scale_factor)
        .value();
    let below = area.top() - ctx.viewport_rect().top() - titlebar;
    let along = state.sidebar_reopen_along[slot]
        .filter(|_| state.sidebar_collapse_source[slot].is_some())
        .map(|along| along - below);
    let tab = Tab {
        id: REOPEN_AREA_IDS[slot],
        edge: reopen_edge(side),
        along,
        label: crate::i18n::t("sidebar.show_button"),
    };
    let Some(drawn) = draw_one(ctx, state, &th, area, &tab) else {
        return false;
    };
    state.sidebar_reopen_shown[slot] = drawn.shown;
    state.sidebar_reopen_tip[slot] = drawn.tip;
    if drawn.clicked {
        // 그 사이드바만 연다. 배치는 다음 프레임 앞에서 다시 계산한다.
        state.sidebar_visible[slot] = true;
        ctx.request_repaint();
    }
    true
}

/// 상단바·하단바 탭의 Area id.
const BAR_REOPEN_IDS: [&str; 2] = ["top_bar_reopen_tab", "bottom_bar_reopen_tab"];

/// 상단바(0)·하단바(1) 탭이 그려지는 층.
pub(crate) fn bar_reopen_layer_id(index: usize) -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique(BAR_REOPEN_IDS[index]),
    )
}

/// 켜졌다가 접힌 상단바·하단바의 탭을 그리고 그린 탭의 층을 돌려준다. 꺼진 바는 배치에 Bay가 없어 탭도 없다.
/// 상단 탭은 작업 영역 위 변 오른쪽 끝, 하단 탭은 아래 변 왼쪽 끝(위젯 기본 자리)이다.
pub(crate) fn draw_bar_reopen_tabs(
    ctx: &egui::Context,
    state: &mut MainViewState,
    scale_factor: f32,
) -> Vec<egui::LayerId> {
    let was_shown = state.bar_reopen_shown;
    state.bar_reopen_shown = [None; 2];
    state.bar_reopen_tips = [None; 2];
    let mut layers = Vec::new();
    let th = crate::theme::theme();
    let area = area(ctx, state, scale_factor);
    for (index, (side, edge, label)) in [
        (
            tasty_bay_layout::BaySide::Top,
            BarReopenEdge::Top,
            "sidebar.show_top_bar_button",
        ),
        (
            tasty_bay_layout::BaySide::Bottom,
            BarReopenEdge::Bottom,
            "sidebar.show_bottom_bar_button",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let folded = state.bay_layout.bay(side).is_some_and(|bay| bay.hidden);
        if !folded {
            continue;
        }
        let tab = Tab {
            id: BAR_REOPEN_IDS[index],
            edge,
            along: None,
            label: crate::i18n::t(label),
        };
        let Some(drawn) = draw_one(ctx, state, &th, area, &tab) else {
            continue;
        };
        layers.push(bar_reopen_layer_id(index));
        state.bar_reopen_shown[index] = drawn.shown;
        state.bar_reopen_tips[index] = drawn.tip;
        if drawn.clicked {
            // 배치는 다음 프레임 앞에서 다시 계산한다.
            match side {
                tasty_bay_layout::BaySide::Top => state.top_bar_visible = true,
                _ => state.bottom_bar_visible = true,
            }
            ctx.request_repaint();
        }
    }
    super::super::super::chrome::status_bar::settle_lead(ctx, state);
    // 탭이 포인터 아래에서 사라지면 포인터가 움직이지 않아도 창이 리사이즈 커서를 다시 판정한다.
    if let Some(pos) = ctx.pointer_latest_pos()
        && was_shown
            .iter()
            .zip(state.bar_reopen_shown.iter())
            .any(|(before, now)| {
                before.is_some_and(|r| r.contains(pos)) && !now.is_some_and(|r| r.contains(pos))
            })
    {
        state.recheck_resize_cursor = true;
    }
    layers
}

/// 이번 패스에 그린 다시 여는 탭의 층 전부(왼쪽 사이드바 탭, 오른쪽 사이드바 탭, 상단바 탭, 하단바 탭 순).
pub(crate) fn draw_reopen_tabs(
    ctx: &egui::Context,
    state: &mut MainViewState,
    scale_factor: f32,
) -> Vec<egui::LayerId> {
    let mut layers = draw_sidebar_reopen_tabs(ctx, state, scale_factor);
    layers.extend(draw_bar_reopen_tabs(ctx, state, scale_factor));
    layers
}

/// 포인터 아래 맨 위 층이 다시 여는 탭(어느 바의 것이든)인지. 직전 패스에 보이게 그린 사각형과 층 순서로 판정한다.
pub(crate) fn pointer_on_any_tab(
    state: &MainViewState,
    ctx: &egui::Context,
    pos: egui::Pos2,
) -> bool {
    let tabs = state
        .sidebar_reopen_shown
        .iter()
        .enumerate()
        .map(|(slot, shown)| (*shown, reopen_layer_id(slot)))
        .chain(
            state
                .bar_reopen_shown
                .iter()
                .enumerate()
                .map(|(index, shown)| (*shown, bar_reopen_layer_id(index))),
        );
    for (shown, layer) in tabs {
        if shown.is_some_and(|rect| rect.contains(pos)) && ctx.layer_id_at(pos) == Some(layer) {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "tests/reopen_tests.rs"]
mod tests;
