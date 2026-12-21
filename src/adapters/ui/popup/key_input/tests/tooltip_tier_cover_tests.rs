//! Tooltip 단(`egui::Order::Tooltip`)에 그리는 창 요소가 덮는 팝업(scrim과 덮음 막이)이 열린 동안 지금 그려지는지와
//! 포인터를 받는지 고정한다. 시험 하나가 전수표의 한 행이다.
//!
//! - 앵커 hover 툴팁(공용 `Tooltip`을 `Response::hovered`로 띄우는 바·탭·카드·폼·attach 칩, 다시 여는 탭): 앵커가
//!   덮개 아래면 egui hit test가 앵커를 hover로 보지 않는다. 배경 루트 Ui의 앵커, 팝업 층보다 먼저 그린 Foreground
//!   Area의 앵커, 팝업 본문 레이어의 앵커(팝업 자식)로 잰다.
//! - 좌표 툴팁(원격 링크 툴팁, plugin 배너 본문 툴팁): 포인터 대상 층(`MainViewState::pointer_layer`)으로 거른다. 앵커
//!   행마다 같은 좌표의 층 판정이 egui hover와 맞는지 함께 본다.
//! - 토스트, 튜토리얼 말풍선, 파일 놓기 덮개: 행마다 따로 둔다.
//!
//! 덮개가 열렸는지는 같은 패스의 그린 덮개(`PaintedRegions::covers`)와 창 하한 후보(`host_window_covers`)로 본다.
//! 패스는 제품 메인 창 순서(배경 위젯 → 팝업·오버레이 → 패스 끝 등록 → 파일 놓기 덮개 → 층 정렬)로 돈다.

use egui::{Id, LayerId, Order, Pos2, Sense};

use super::repro::screen;
use super::{PANE_L, SURFACE_L, WORKSPACE, layout, point, rect, scene, surface_rect_l, to_egui};
use crate::adapters::ui::layout_context::SurfaceOwner;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::key_input::window_input_test_support::{
    WindowInput, painted_texts,
};
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupId, PopupInstanceId, PopupScope};
use crate::adapters::ui::{LayoutContext, ToastScope};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::intent::OpenRequest;
use crate::plugin_bridge::popup_render::cover_floor_tests::{host_area, host_block};
use crate::state::RequestContext;
use crate::state::focusing::focus_node::FocusNode;
use tasty_model::{LogicalPx, PhysicalPx, PhysicalRect};
use tasty_ui_widgets::TooltipPlacement;

/// 툴팁 지연(`tooltip-delay`)을 넘기는 패스 수. egui 는 시각을 주지 않은 패스마다 1/60초씩 나아간다.
const SETTLE_PASSES: usize = 40;

/// 배경 루트 Ui 에 둔 앵커. 제품의 사이드바·상하 바처럼 Area 가 아니다.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bg {
    /// 왼쪽 pane 의 탭 바.
    TabBarL,
    /// 오른쪽 pane 의 탭 바.
    TabBarR,
    /// 왼쪽 surface 본문.
    BodyL,
    /// 오른쪽 surface 본문.
    BodyR,
    /// 같은 Tab 을 둘로 나눈 장면([`split_layout`])의 왼쪽 Tab 오른쪽 잎 본문. `BG` 에는 없다.
    BodyL2,
    /// workspace 영역 아래 상태바 자리.
    StatusBar,
}

const BG: [Bg; 5] = [
    Bg::TabBarL,
    Bg::TabBarR,
    Bg::BodyL,
    Bg::BodyR,
    Bg::StatusBar,
];

impl Bg {
    fn at(self) -> Pos2 {
        let (x, y) = match self {
            Self::TabBarL => (100.0, 15.0),
            Self::TabBarR => (700.0, 15.0),
            Self::BodyL => (100.0, 500.0),
            Self::BodyR => (800.0, 500.0),
            Self::BodyL2 => (330.0, 500.0),
            Self::StatusBar => (450.0, 690.0),
        };
        point(LogicalPx(x), LogicalPx(y))
    }
}

/// 팝업 층보다 먼저 그리는 Foreground Area 의 앵커(탭 바·다시 여는 탭 자리). 왼쪽 탭 바 위다.
fn fg_anchor() -> Pos2 {
    point(LogicalPx(300.0), LogicalPx(15.0))
}

/// 앵커 사각형. 시험용 크기다.
fn anchor_rect(center: Pos2) -> egui::Rect {
    let (w, h) = (LogicalPx(24.0), LogicalPx(12.0));
    to_egui(rect(
        LogicalPx(center.x) - w * 0.5,
        LogicalPx(center.y) - h * 0.5,
        w,
        h,
    ))
}

/// 왼쪽 Tab 안에 두 번째 잎을 둔 surface. 같은 Tab(`SURFACE_L`)·같은 pane 에 속한다.
const SURFACE_L2: u32 = 102;

/// [`layout`] 의 왼쪽 Tab 본문을 좌우 두 잎(`SURFACE_L`·`SURFACE_L2`)으로 나눈 레이아웃. Tab 본문
/// (`tab_content_rects`)은 그대로 두 잎을 합친 자리다. 범위 사각형(`scope_geometry`)은 이 레이아웃만 읽으므로 엔진
/// 장면은 나누지 않는다.
fn split_layout() -> LayoutContext {
    let mut split = layout();
    let tab = surface_rect_l();
    let mid = tab.center().x;
    let left = egui::Rect::from_min_max(tab.min, egui::pos2(mid, tab.max.y));
    let right = egui::Rect::from_min_max(egui::pos2(mid, tab.min.y), tab.max);
    for (id, r) in &mut split.surface_rects {
        if *id == SURFACE_L {
            *r = left;
        }
    }
    split.surface_rects.push((SURFACE_L2, right));
    split.surface_owners.push(SurfaceOwner {
        surface: SURFACE_L2,
        tab: SURFACE_L,
        pane: PANE_L,
    });
    split
}

/// workspace 영역(상태바를 뺀 창)과 같은 물리 사각형. 배율은 1이다.
fn terminal_rect() -> PhysicalRect {
    PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(900.0),
        height: PhysicalPx(680.0),
    }
}

/// 패스 하나에서 본 값.
#[derive(Default)]
struct Seen {
    bg: Vec<(Bg, bool)>,
    fg: bool,
    /// 팝업 본문 레이어의 앵커 툴팁. 앵커를 두지 않았으면 `None`.
    child: Option<bool>,
    texts: Vec<(String, egui::Rect)>,
    /// 이 패스 출력이 다음 패스를 바로 요청했는지.
    repaint_now: bool,
    /// scrim 색 사각형과 `wanted` 글자가 출력 도형 목록에서 처음 나온 자리(합성 순서).
    scrim_index: Option<usize>,
    shapes: Vec<egui::epaint::ClippedShape>,
}

impl Seen {
    fn bg(&self, anchor: Bg) -> bool {
        self.bg.iter().any(|(a, shown)| *a == anchor && *shown)
    }
}

struct Bench {
    state: RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    ctx: egui::Context,
    input: WindowInput,
    /// 본문 레이어에 앵커를 둘 팝업.
    child_of: Option<(PopupId, PopupInstanceId)>,
    /// 패스가 쓰는 레이아웃.
    layout: fn() -> LayoutContext,
    /// 배경 루트 Ui 에 둘 앵커.
    anchors: Vec<Bg>,
    /// 토스트 수명 설정값(ms). `None` 이면 엔진 설정 그대로다.
    toast_ms: Option<u64>,
}

impl Bench {
    fn new() -> Self {
        crate::i18n::init("en");
        let (state, session) = scene(PANE_L);
        Self {
            state,
            session,
            ctx: tasty_egui_theme::new_context(),
            input: WindowInput::default(),
            child_of: None,
            layout,
            anchors: BG.to_vec(),
            toast_ms: None,
        }
    }

    /// `scope` 에 `id` 를 연다. `user` 면 사용자가 연 것처럼 포커스를 받고, 아니면 passive 다.
    fn open(&mut self, id: PopupId, scope: PopupScope, user: bool) -> PopupInstanceId {
        self.state
            .popups
            .open_request(&OpenRequest::new(id, scope).centered().focused(), user)
            .unwrap_or_else(|| panic!("{id} opens"))
    }

    fn normalize(&mut self) {
        let engine = self.session.borrow_mut();
        self.state.normalize_focus(&engine.read());
    }

    /// 포인터를 `at` 에 두고 제품 순서의 메인 창 패스 하나를 돈다.
    fn pass(&mut self, at: Pos2) -> Seen {
        let layout = self.layout;
        crate::plugin_bridge::window_covers::prepare(
            &mut self.state,
            Some(layout()),
            std::iter::empty(),
        );
        self.input.queue_mut().push(egui::Event::PointerMoved(at));
        let child_of = self.child_of;
        let anchors = self.anchors.clone();
        let engine = self.session.borrow_mut();
        let mut settings = engine.read().settings.clone();
        let mut read = engine.read();
        if let Some(ms) = self.toast_ms {
            settings.overlay.toast_duration_ms = ms;
            read.settings = &settings;
        }
        let mut seen = Seen::default();
        let mut held = HeldPastes::default();
        let (_, output) = self.input.run_pass(
            &mut self.state,
            &self.ctx,
            screen(),
            &mut held,
            &mut |_| {},
            |ctx, state| {
                let th = crate::theme::theme();
                let bars = egui::Ui::new(
                    ctx.clone(),
                    Id::unique("tier_cover_bars"),
                    egui::UiBuilder::new()
                        .layer_id(LayerId::background())
                        .max_rect(screen()),
                );
                for &anchor in &anchors {
                    let resp = bars.interact(
                        anchor_rect(anchor.at()),
                        Id::unique(("tier_cover_bg", anchor as u8)),
                        Sense::click(),
                    );
                    let shown = tasty_ui_widgets::hover_tooltip_toward(
                        &bars,
                        &th,
                        &resp,
                        "bg",
                        TooltipPlacement::Bottom,
                    );
                    seen.bg.push((anchor, shown.is_some()));
                }
                let fg = anchor_rect(fg_anchor());
                egui::Area::new(Id::unique("tier_cover_fg"))
                    .order(Order::Foreground)
                    .fixed_pos(fg.min)
                    .show(ctx, |ui| {
                        let (_, resp) = ui.allocate_exact_size(fg.size(), Sense::click());
                        seen.fg = tasty_ui_widgets::hover_tooltip_toward(
                            ui,
                            &th,
                            &resp,
                            "fg",
                            TooltipPlacement::Bottom,
                        )
                        .is_some();
                    });
                crate::adapters::ui::draw_popups_in_layout(
                    ctx,
                    state,
                    &read,
                    &layout(),
                    terminal_rect(),
                    1.0,
                );
                if let Some((id, iid)) = child_of {
                    seen.child = Some(child_anchor(ctx, state, &th, id, iid));
                }
                state.popups.finish_pass_focus(ctx, &[]);
                crate::adapters::ui::notices::drop_overlay::draw_drop_overlay(
                    ctx,
                    state,
                    &read,
                    terminal_rect(),
                    1.0,
                );
                crate::adapters::ui::popup::order_drawn_popups(ctx, state);
            },
        );
        seen.texts = painted_texts(&output);
        seen.repaint_now = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| v.repaint_delay.is_zero());
        let scrim = egui::Color32::from(crate::theme::theme().scrim());
        seen.scrim_index = output
            .shapes
            .iter()
            .position(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == scrim));
        seen.shapes = output.shapes;
        seen
    }

    /// 포인터를 `at` 에 둔 패스를 툴팁 지연이 지날 때까지 돌고 마지막 패스 값을 돌려준다.
    fn settle(&mut self, at: Pos2) -> Seen {
        for _ in 1..SETTLE_PASSES {
            self.pass(at);
        }
        self.pass(at)
    }

    /// 이번 패스에 그린 덮개 가운데 `at` 을 덮는 것이 있는지(같은 패스 값).
    fn covered(&self, at: Pos2) -> bool {
        self.state
            .popup_paint
            .covers()
            .any(|cover| cover.rect.contains(at))
    }

    /// 창 하한 후보(Window 범위 host 덮개)가 있는지(같은 패스 값).
    fn window_cover_open(&self) -> bool {
        self.state.popups.host_window_covers(None).next().is_some()
    }

    /// 좌표 툴팁이 읽는 포인터 대상 층이 팝업인지(같은 패스 값).
    fn pointer_on_popup(&self, at: Pos2) -> bool {
        self.state.pointer_layer(Some(at), false, false).is_popup()
    }

    /// 배경 앵커마다 포인터를 두고 툴팁이 떴는지와 같은 좌표의 포인터 대상 층을 모은다.
    fn probe_bg(&mut self) -> Vec<(Bg, bool, bool, bool)> {
        self.anchors
            .clone()
            .into_iter()
            .map(|anchor| {
                let seen = self.settle(anchor.at());
                (
                    anchor,
                    seen.bg(anchor),
                    self.covered(anchor.at()),
                    self.pointer_on_popup(anchor.at()),
                )
            })
            .collect()
    }
}

/// 출력 도형 목록에서 글자 `wanted` 를 담은 첫 도형의 자리.
fn text_index(shapes: &[egui::epaint::ClippedShape], wanted: &str) -> Option<usize> {
    fn has(shape: &egui::Shape, wanted: &str) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.text() == wanted,
            egui::Shape::Vec(v) => v.iter().any(|s| has(s, wanted)),
            _ => false,
        }
    }
    shapes.iter().position(|c| has(&c.shape, wanted))
}

/// 팝업 `id`/`iid` 본문 레이어의 가운데에 앵커를 두고 툴팁을 띄운다. `draw_popups_in_layout` 뒤에 부르므로 본문
/// 상자는 이번 패스가 그린 자리다.
fn child_anchor(
    ctx: &egui::Context,
    state: &RequestContext,
    th: &tasty_type_appearance::theme::Theme,
    id: PopupId,
    iid: PopupInstanceId,
) -> bool {
    let Some(body) = state
        .popup_paint
        .host
        .boxes
        .iter()
        .find(|b| matches!(b.owner, Some((PopupNode::Host(owner), _)) if owner == iid))
        .map(|b| b.rect)
    else {
        return false;
    };
    let ui = egui::Ui::new(
        ctx.clone(),
        Id::unique("tier_cover_child"),
        egui::UiBuilder::new()
            .layer_id(host_area(id, iid))
            .max_rect(body),
    );
    let resp = ui.interact(
        anchor_rect(body.center()),
        Id::unique("tier_cover_child_anchor"),
        Sense::click(),
    );
    tasty_ui_widgets::hover_tooltip_toward(&ui, th, &resp, "child", TooltipPlacement::Bottom)
        .is_some()
}

/// 앵커마다 (툴팁이 떴는가, 같은 패스 덮개가 덮는가, 포인터 대상 층이 팝업인가) 가 기대값과 같은지 본다. 덮인 앵커는
/// 툴팁이 뜨지 않고 층 판정도 팝업이다.
fn assert_bg(probed: &[(Bg, bool, bool, bool)], covered: &[Bg]) {
    for &(anchor, shown, under_cover, on_popup) in probed {
        let expect = covered.contains(&anchor);
        assert_eq!(under_cover, expect, "{anchor:?}: 같은 패스 덮개가 덮는가");
        assert_eq!(shown, !expect, "{anchor:?}: 앵커 툴팁이 뜨는가");
        assert_eq!(on_popup, expect, "{anchor:?}: 좌표 툴팁의 층 판정");
    }
}

/// 대조: 덮개가 없으면 모든 앵커의 툴팁이 뜬다.
#[test]
fn without_a_cover_every_anchor_tooltip_opens() {
    let mut b = Bench::new();
    let probed = b.probe_bg();
    assert_bg(&probed, &[]);
    assert!(b.settle(fg_anchor()).fg, "Foreground 앵커");
}

/// 창 하한 덮개(사용자가 연 명령 팔레트): 창의 앵커 툴팁은 어디서도 뜨지 않고, 팝업 본문의 앵커 툴팁은 뜬다.
#[test]
fn a_window_cover_keeps_every_window_anchor_tooltip_closed() {
    let mut b = Bench::new();
    let iid = b.open(COMMAND_PALETTE_POPUP_ID, PopupScope::Window, true);
    b.child_of = Some((COMMAND_PALETTE_POPUP_ID, iid));
    let probed = b.probe_bg();
    assert!(b.window_cover_open(), "창 하한 후보");
    assert_bg(&probed, &BG);
    let fg = b.settle(fg_anchor());
    assert!(!fg.fg, "팝업 층보다 먼저 그린 Foreground 앵커");
    assert_eq!(
        b.ctx.layer_id_at(fg_anchor()),
        Some(host_block(COMMAND_PALETTE_POPUP_ID, iid)),
        "Foreground 앵커 자리의 맨 위 층은 덮음 막이다"
    );
    let body = b
        .state
        .popup_paint
        .host
        .boxes
        .iter()
        .map(|r| r.rect)
        .next()
        .expect("palette box");
    let child = b.settle(body.center());
    assert_eq!(child.child, Some(true), "팝업 본문의 앵커 툴팁");
}

/// 덮개가 열리는 패스: 직전 패스까지 떠 있던 앵커 툴팁은 덮개를 처음 그린 패스에도 그려지고, 그 패스가 다음 패스를
/// 바로 요청하며, 다음 패스에서 닫힌다. egui hit test 는 지난 패스의 위젯 자리를 읽으므로 처음 그린 막이는 그 패스의
/// hover 를 막지 못한다.
#[test]
fn an_anchor_tooltip_closes_one_pass_after_a_cover_is_first_drawn() {
    let at = Bg::BodyL.at();
    for (id, scope) in [
        (COMMAND_PALETTE_POPUP_ID, PopupScope::Window),
        ("port_scanner", PopupScope::Window),
        ("port_scanner", PopupScope::Surface(SURFACE_L)),
    ] {
        for user in [true, false] {
            let mut b = Bench::new();
            assert!(b.settle(at).bg(Bg::BodyL), "대조: 덮개 전에는 뜬다");
            b.open(id, scope.clone(), user);
            let first = b.pass(at);
            let first_covered = b.covered(at);
            let second = b.pass(at);
            assert!(
                first_covered,
                "{id} {scope:?} user={user}: 이 패스가 덮개를 그렸다"
            );
            assert!(
                first.bg(Bg::BodyL),
                "{id} {scope:?} user={user}: 덮개를 처음 그린 패스에는 툴팁이 남는다"
            );
            assert!(
                first.repaint_now,
                "{id} {scope:?} user={user}: 그 패스가 다음 패스를 바로 요청한다"
            );
            assert!(
                !second.bg(Bg::BodyL),
                "{id} {scope:?} user={user}: 다음 패스에서 닫힌다"
            );
        }
    }
}

/// Workspace 범위 scrim: workspace 영역 안 앵커만 덮이고, 영역 밖 상태바 자리의 앵커 툴팁은 뜬다.
#[test]
fn a_workspace_scrim_closes_anchor_tooltips_inside_the_workspace_only() {
    let mut b = Bench::new();
    b.open("port_scanner", PopupScope::Workspace(WORKSPACE), true);
    let probed = b.probe_bg();
    assert!(!b.window_cover_open(), "창 하한 후보가 아니다");
    assert_bg(&probed, &[Bg::TabBarL, Bg::TabBarR, Bg::BodyL, Bg::BodyR]);
}

/// Pane 범위 scrim: 그 pane 의 탭 바와 본문이 덮이고, 이웃 pane 은 덮이지 않는다.
#[test]
fn a_pane_scrim_closes_anchor_tooltips_on_its_tab_bar() {
    let mut b = Bench::new();
    b.open("port_scanner", PopupScope::Pane(PANE_L), true);
    let probed = b.probe_bg();
    assert_bg(&probed, &[Bg::TabBarL, Bg::BodyL]);
}

/// Tab 범위 scrim: 탭 바 아래 본문만 덮이고 그 pane 의 탭 바 앵커 툴팁은 뜬다.
#[test]
fn a_tab_scrim_leaves_the_tab_bar_anchor_tooltips_open() {
    let mut b = Bench::new();
    b.open("port_scanner", PopupScope::Tab(SURFACE_L), true);
    let probed = b.probe_bg();
    assert_bg(&probed, &[Bg::BodyL]);
}

/// Surface 범위 scrim: 한 Tab 을 두 잎으로 나눈 장면에서 그 잎만 덮이고, 같은 Tab 의 이웃 잎과 이웃 pane 의 앵커
/// 툴팁은 뜬다.
#[test]
fn a_surface_scrim_leaves_the_neighbor_leaf_anchor_tooltips_open() {
    let mut b = Bench::new();
    b.layout = split_layout;
    b.anchors.push(Bg::BodyL2);
    b.open("port_scanner", PopupScope::Surface(SURFACE_L), true);
    let probed = b.probe_bg();
    assert!(
        probed.iter().any(|(anchor, ..)| *anchor == Bg::BodyL2),
        "같은 Tab 의 이웃 잎을 쟀다"
    );
    assert_bg(&probed, &[Bg::BodyL]);
}

/// 덮지 않는 팝업(알림 목록): 그린 덮개가 없고, 상자 밖 앵커 툴팁은 뜬다. 상자 위 좌표는 상자가 받는다.
#[test]
fn a_non_covering_popup_leaves_anchor_tooltips_outside_its_box_open() {
    let mut b = Bench::new();
    b.open("notifications", PopupScope::Window, true);
    let probed = b.probe_bg();
    assert_eq!(
        b.state.popup_paint.covers().count(),
        0,
        "덮개 0개(대조: 상자 {}개)",
        b.state.popup_paint.host.boxes.len()
    );
    let boxes: Vec<egui::Rect> = b
        .state
        .popup_paint
        .host
        .boxes
        .iter()
        .map(|o| o.rect)
        .collect();
    assert!(!boxes.is_empty(), "상자를 그렸다");
    for (anchor, shown, under_cover, on_popup) in probed {
        let in_box = boxes.iter().any(|r| r.contains(anchor.at()));
        assert!(!under_cover, "{anchor:?}");
        assert_eq!(shown, !in_box, "{anchor:?}: 앵커 툴팁");
        assert_eq!(on_popup, in_box, "{anchor:?}: 좌표 툴팁의 층 판정");
    }
}

/// 토스트: 창 하한 덮개가 열려 있어도 Tooltip 단에 그려지고, 카드 위 포인터의 맨 위 층은 덮음 막이다(토스트는
/// 포인터를 받지 않는다).
#[test]
fn a_toast_draws_over_a_window_cover_and_leaves_the_pointer_to_it() {
    let mut b = Bench::new();
    let iid = b.open(COMMAND_PALETTE_POPUP_ID, PopupScope::Window, true);
    b.state.toasts.push_info("tier-toast", ToastScope::Window);
    let corner = point(LogicalPx(4.0), LogicalPx(4.0));
    let seen = b.settle(corner);
    assert!(b.window_cover_open(), "창 하한 후보");
    let card = b
        .state
        .toasts
        .card_rects()
        .first()
        .map(|r| to_egui(*r))
        .expect("toast card");
    assert!(
        seen.texts.iter().any(|(t, _)| t == "tier-toast"),
        "토스트 문구를 그렸다"
    );
    let toast_at = text_index(&seen.shapes, "tier-toast").expect("toast text shape");
    let scrim_at = seen.scrim_index.expect("scrim");
    assert!(
        toast_at > scrim_at,
        "토스트를 scrim 뒤에 합성한다(토스트 {toast_at}, scrim {scrim_at})"
    );
    b.settle(card.center());
    assert!(b.covered(card.center()), "카드 자리는 덮개 안이다");
    assert_eq!(
        b.ctx.layer_id_at(card.center()),
        Some(host_block(COMMAND_PALETTE_POPUP_ID, iid)),
        "카드 위 포인터의 맨 위 층"
    );
    assert!(b.pointer_on_popup(card.center()), "포인터 대상 층");
}

/// 토스트 수명: 창 하한 덮개가 열린 동안에도 카드 위 포인터는 카드를 붙잡아 수명이 지나도 남긴다. 대조로 포인터가
/// 카드 밖이면 수명과 소멸 페이드가 지난 뒤 사라진다. 카드 붙잡기는 층과 무관하게 포인터 좌표만 본다(`toast.rs`).
/// 그리기가 실제 시각을 읽으므로 수명을 짧게 두고 그보다 오래 기다린다.
#[test]
fn a_toast_under_the_pointer_outlives_its_lifetime_over_a_window_cover() {
    const LIFETIME_MS: u64 = 300;
    let wait = std::time::Duration::from_millis(
        LIFETIME_MS + tasty_ui_widgets::TOAST_FADE_OUT_MS as u64 + 300,
    );
    let corner = point(LogicalPx(4.0), LogicalPx(4.0));
    let run = |hover: bool| {
        let mut b = Bench::new();
        b.toast_ms = Some(LIFETIME_MS);
        b.open(COMMAND_PALETTE_POPUP_ID, PopupScope::Window, true);
        // 카드 수명은 push 때의 값이고, 그리기는 패스마다 설정값으로 다시 맞춘다. 둘 다 같은 짧은 값으로 둔다.
        b.state.toasts.set_lifetime_ms(LIFETIME_MS);
        b.state.toasts.push_info("tier-toast", ToastScope::Window);
        b.pass(corner);
        b.pass(corner);
        let card = b
            .state
            .toasts
            .card_rects()
            .first()
            .map(|r| to_egui(*r))
            .expect("toast card");
        let at = if hover { card.center() } else { corner };
        b.pass(at);
        b.pass(at);
        assert!(b.window_cover_open(), "hover={hover}: 창 하한 후보");
        assert!(
            b.covered(card.center()),
            "hover={hover}: 카드 자리는 덮개 안이다"
        );
        tasty_utils::time::sleep(wait);
        let seen = b.pass(at);
        (
            b.state.toasts.len(),
            seen.texts.iter().any(|(t, _)| t == "tier-toast"),
        )
    };
    assert_eq!(
        run(true),
        (1, true),
        "카드 위 포인터: 수명이 지나도 남아 그린다"
    );
    assert_eq!(
        run(false),
        (0, false),
        "대조: 카드 밖 포인터는 수명 뒤 사라진다"
    );
}

/// 튜토리얼 말풍선 레이어(`tasty_tutorial` 의 `callout_layer` 와 같은 id).
fn callout_layer() -> LayerId {
    LayerId::new(Order::Tooltip, Id::unique("tutorial_callout"))
}

fn start_tour(b: &mut Bench) {
    let topic = tasty_tutorial::all_topics()
        .iter()
        .position(|topic| topic.id == "explore")
        .expect("explore topic");
    b.state.tutorial.request_start(topic);
    b.state.tutorial.keyboard_focus = true;
}

fn callout_shown(b: &Bench) -> bool {
    b.ctx.memory(|m| m.areas().is_visible(&callout_layer()))
}

/// 튜토리얼 말풍선: 에이전트가 포커스 없이 연(passive) 창 덮개도 정규화가 포커스 노드로 삼으므로 말풍선을 그리지
/// 않는다. 대조로 덮개 전에는 그린다.
#[test]
fn the_tour_callout_steps_back_for_a_passive_window_cover() {
    let mut b = Bench::new();
    start_tour(&mut b);
    let corner = point(LogicalPx(4.0), LogicalPx(4.0));
    b.settle(corner);
    assert!(callout_shown(&b), "대조: 덮개 전에는 말풍선을 그린다");
    let iid = b.open(COMMAND_PALETTE_POPUP_ID, PopupScope::Window, false);
    b.normalize();
    {
        let engine = b.session.borrow_mut();
        assert_eq!(
            b.state.pass_focus_node(&engine.read()),
            FocusNode::Popup(PopupNode::Host(iid)),
            "passive 창 덮개가 포커스 노드다"
        );
    }
    b.settle(corner);
    assert!(b.window_cover_open(), "창 하한 후보");
    assert!(!callout_shown(&b), "말풍선");
    assert!(!b.state.tutorial.keyboard_focus, "튜토리얼 키보드 몫");
}

/// 튜토리얼 말풍선: 포커스 경로 밖(이웃 잎)의 Surface 범위 scrim 은 포커스 노드가 아니므로 말풍선을 그린다.
#[test]
fn the_tour_callout_stays_over_a_neighbor_surface_scrim() {
    let mut b = Bench::new();
    start_tour(&mut b);
    b.open("port_scanner", PopupScope::Surface(super::SURFACE_R), false);
    b.normalize();
    let corner = point(LogicalPx(4.0), LogicalPx(4.0));
    b.settle(corner);
    assert!(b.covered(Bg::BodyR.at()), "이웃 잎을 덮는 scrim");
    assert!(!b.window_cover_open(), "창 하한 후보가 아니다");
    {
        let engine = b.session.borrow_mut();
        assert_eq!(
            b.state.pass_focus_node(&engine.read()),
            FocusNode::Tutorial,
            "포커스 노드"
        );
    }
    assert!(callout_shown(&b), "말풍선");
}

/// 파일 놓기 덮개: 창 하한 덮개가 열려 있어도 작업 영역 전체에 라벨을 그린다. 그 자리의 포인터 대상 층은 팝업이라
/// 놓기는 무시된다(`file_drop::route` 의 `OnPopup`).
#[test]
fn the_drop_overlay_draws_over_a_window_cover_where_a_drop_is_ignored() {
    let mut b = Bench::new();
    b.open(COMMAND_PALETTE_POPUP_ID, PopupScope::Window, true);
    let at = Bg::BodyL.at();
    b.state.drop_hover = Some(crate::state::DropHoverState {
        paths: vec!["/tier-cover/a.txt".into()],
        cursor: Some((at.x, at.y)),
    });
    let seen = b.settle(at);
    assert!(b.window_cover_open(), "창 하한 후보");
    let label = crate::i18n::t("file_drop.hover_label");
    assert!(
        seen.texts.iter().any(|(t, _)| t == label),
        "놓기 라벨을 그렸다: {:?}",
        seen.texts.iter().map(|(t, _)| t).collect::<Vec<_>>()
    );
    assert!(b.pointer_on_popup(at), "놓는 자리의 포인터 대상 층");
}
