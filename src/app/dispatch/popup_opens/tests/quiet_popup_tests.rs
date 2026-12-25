//! `keyboard: none`으로 선언한 plugin 팝업이 같은 선언의 host 팝업과 같은 순서·WebView 규칙을 따르는지 잰다.
//! 열기·그리기·앞으로 올리기는 앱과 같은 함수를 거친다.

use super::*;
use crate::adapters::ui::chrome::sidebar::full::webview_notice_cards;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::{PopupScope, PopupState};
use crate::app::dispatch::plugin_popup_events::drain_plugin_popup_events;

fn decl(fields: serde_json::Value) -> tasty_plugin_protocol::popup_decl::PopupDecl {
    let mut spec = serde_json::json!({
        "scope_kind": "window",
        "size": { "width": 200, "height": 100 },
    });
    spec.as_object_mut()
        .expect("object")
        .extend(fields.as_object().expect("object").clone());
    serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(spec)
        .expect("spec")
        .to_decl()
}

/// 창 가운데에 놓이는 같은 크기의 팝업을 선언하고 사용자 열기로 연다.
fn open(
    mgr: &mut PluginManager,
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    popup: &str,
    keyboard: &str,
) -> u64 {
    let fields = serde_json::json!({ "keyboard": keyboard });
    open_declared(mgr, state, session, popup, fields, None)
}

fn open_declared(
    mgr: &mut PluginManager,
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    popup: &str,
    fields: serde_json::Value,
    target_surface: Option<u32>,
) -> u64 {
    mgr.declare_popup(PLUGIN, popup, decl(fields))
        .expect("declare");
    let before: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    state
        .pending_popup_opens
        .push(crate::state::PendingPopupOpen {
            plugin_id: PLUGIN.into(),
            popup_id: popup.into(),
            context: serde_json::Value::Null,
            target_surface,
        });
    open_pending_popups(Some(mgr), std::iter::once((state, session.borrow_mut())));
    let id = mgr
        .popup_instances()
        .map(|(id, _)| id)
        .find(|id| !before.contains(id))
        .expect("opened");
    // 첫 프레임을 받은 팝업만 구멍을 낸다.
    mgr.insert_popup_mesh_frame_for_test(id, first_frame());
    id
}

fn first_frame() -> tasty_host_plugin::EguiMeshFrame {
    tasty_host_plugin::EguiMeshFrame {
        plugin_id: PLUGIN.into(),
        buffer_id: tasty_plugin_protocol::SharedBufferId(1),
        generation: 1,
        frame_seq: 1,
        full_textures: true,
        byte_len: 0,
        ime_cursor: None,
        banner_body_cut: None,
    }
}

fn top_at_center(state: &MainViewState) -> Option<PopupNode> {
    state
        .popup_pointer_target(Pos2::new(640.0, 400.0))
        .and_then(|o| o.owner)
        .map(|(node, _)| node)
}

/// 그 인스턴스를 눌러 앞으로 올리라는 렌더의 요청을 메인 루프처럼 처리한다.
fn press_raise(state: &mut MainViewState, mgr: &mut PluginManager, id: u64) {
    state.plugin_popup_focus_bumps.push(id);
    drain_plugin_popup_events(std::iter::once(state), Some(mgr));
}

/// Given 키를 받는 plugin 팝업과 host 팝업, When 같은 자리에 `keyboard: none` 팝업을 나중에 열고 누르면, Then 두 번
/// 모두 다른 팝업 아래에 있다. 대조로 키를 받는 plugin 팝업은 누르면 앞으로 온다.
#[test]
fn a_popup_declared_without_keys_stays_below_the_others_when_opened_and_pressed() {
    let (mut mgr, _stub) = manager();
    let (mut state, mut session) = crate::state::tests::test_state();
    let quiet_first = open(&mut mgr, &mut state, &mut session, "first", "none");
    let keyed = open(&mut mgr, &mut state, &mut session, "keyed", "text");
    state.popups.register(PopupState::new(
        "host",
        "host",
        Vec2::new(200.0, 100.0),
        PopupScope::Window,
    ));
    let request = crate::intent::OpenRequest::new("host", PopupScope::Window).focused();
    let host = state.popups.open_request(&request, true).expect("host");
    let quiet = open(&mut mgr, &mut state, &mut session, "quiet", "none");
    let rank = |state: &MainViewState, id| state.popups.plugin_scope_and_rank(id).unwrap().1;
    let host_rank = |state: &MainViewState| {
        state
            .popups
            .input_node(PopupNode::Host(host), &state.popup_paint)
            .unwrap()
            .rank
    };
    drawn(&mut state, &session.borrow_mut().read(), &mgr);
    assert_eq!(
        top_at_center(&state),
        Some(PopupNode::Plugin(keyed)),
        "opened"
    );
    assert!(rank(&state, quiet) < rank(&state, keyed));
    assert!(rank(&state, quiet) < host_rank(&state));
    assert!(
        rank(&state, quiet_first) < rank(&state, quiet),
        "two popups at one point must not both be the top one"
    );

    let order = [quiet_first, quiet].map(|id| rank(&state, id));
    press_raise(&mut state, &mut mgr, quiet_first);
    assert_eq!(
        [quiet_first, quiet].map(|id| rank(&state, id)),
        order,
        "a press does not raise it"
    );
    drawn(&mut state, &session.borrow_mut().read(), &mgr);
    assert_eq!(
        top_at_center(&state),
        Some(PopupNode::Plugin(keyed)),
        "pressed"
    );

    assert!(rank(&state, keyed) < host_rank(&state));
    press_raise(&mut state, &mut mgr, keyed);
    assert!(rank(&state, keyed) > host_rank(&state));
}

/// 그려진 팝업 `id` 하나가 WebView에 구멍으로만, 또는 오버레이 대상으로만 나타나는지 본다. `hole`은 구멍이면 상자
/// 바깥으로 그 구멍에 들어가는 테두리 굵기다.
fn assert_hole_or_target(state: &MainViewState, id: u64, hole: Option<f32>, case: &str) {
    let shown = &state.popup_paint.plugin.boxes;
    assert_eq!(shown.len(), 1, "{case}");
    let owner = shown[0].owner.map(|(node, _)| node);
    assert_eq!(owner, Some(PopupNode::Plugin(id)), "{case}");
    let rect = shown[0].rect;
    let holes: Vec<_> = webview_notice_cards(state, 1.0)
        .iter()
        .map(|r| (r.x.0, r.y.0, r.width.0, r.height.0))
        .collect();
    let expected = hole.map(|border| {
        // 구멍은 egui가 그리는 픽셀 경계에 맞춘 상자에서 시작한다.
        let painted = crate::state::pointer::webview_overlay::painted_box(rect, 1.0).expand(border);
        (
            painted.min.x,
            painted.min.y,
            painted.width(),
            painted.height(),
        )
    });
    let hole = hole.is_some();
    assert_eq!(holes, Vec::from_iter(expected), "holes: {case}");
    let targets = state.webview_overlay.targets.len();
    assert_eq!(targets, usize::from(!hole), "targets: {case}");
    assert_eq!(state.plugin_popup_open, !hole, "cache: {case}");
    assert_eq!(state.has_egui_overlay_open(), !hole, "overlay: {case}");
}

/// Given 그려진 plugin 팝업 하나, When WebView 동기화가 읽는 값을 보면, Then 덮지 않고 바깥 클릭으로 닫히지 않는
/// `keyboard: none` 팝업만 자기 사각형을 구멍으로 내고 오버레이 대상이 아니다. 나머지는 반대다.
#[test]
fn only_a_keyless_popup_that_neither_covers_nor_closes_outside_cuts_a_hole() {
    for keyboard in ["none", "text"] {
        for covers in [false, true] {
            for outside in ["ignore", "unfocus", "close"] {
                let case = format!("{keyboard} covers={covers} outside={outside}");
                let (mut mgr, _stub) = manager();
                let (mut state, mut session) = crate::state::tests::test_state();
                let fields = serde_json::json!({
                    "keyboard": keyboard, "covers_scope": covers, "outside_click": outside,
                });
                let id = open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, None);
                let shown = drawn(&mut state, &session.borrow_mut().read(), &mgr);
                assert_eq!(shown, [id], "{case}");
                let hole = keyboard == "none" && !covers && outside != "close";
                assert_hole_or_target(&state, id, hole.then_some(1.0), &case);

                // 닫은 팝업의 사각형은 다음 그리기 전에도 구멍으로 남지 않는다.
                state.popups.detach_plugin(id);
                assert!(webview_notice_cards(&state, 1.0).is_empty(), "{case}");
            }
        }
    }
}

/// Given 구멍을 내는 선언의 팝업, When 첫 프레임을 받기 전에 그리면, Then 구멍을 내지 않아 페이지가 그대로 보이고, 프레임을
/// 받은 뒤 그리면 구멍을 낸다.
#[test]
fn a_popup_cuts_no_hole_before_its_first_frame() {
    let (mut mgr, _stub) = manager();
    let (mut state, mut session) = crate::state::tests::test_state();
    mgr.declare_popup(
        PLUGIN,
        "viewer",
        decl(serde_json::json!({
            "keyboard": "none", "covers_scope": false, "outside_click": "ignore",
        })),
    )
    .expect("declare");
    state
        .pending_popup_opens
        .push(crate::state::PendingPopupOpen {
            plugin_id: PLUGIN.into(),
            popup_id: "viewer".into(),
            context: serde_json::Value::Null,
            target_surface: None,
        });
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut state, session.borrow_mut())),
    );
    let (id, _) = mgr.popup_instances().next().expect("opened");
    assert_eq!(drawn(&mut state, &session.borrow_mut().read(), &mgr), [id]);
    assert!(webview_notice_cards(&state, 1.0).is_empty());

    mgr.insert_popup_mesh_frame_for_test(id, first_frame());
    assert_eq!(drawn(&mut state, &session.borrow_mut().read(), &mgr), [id]);
    assert_eq!(webview_notice_cards(&state, 1.0).len(), 1);
}

/// Given 선언 크기보다 좁은 surface에 접힌 `keyboard: none` 팝업, When 그리면, Then 펼친 팝업과 같은 선언으로 구멍이나
/// 오버레이 대상이 된다. 창 위로 펼치면 창을 덮으므로 선언과 관계없이 오버레이 대상이다.
#[test]
fn a_collapsed_popup_follows_the_same_rule_and_an_expanded_one_is_a_target() {
    for (covers, outside, hole) in [
        (false, "ignore", true),
        (false, "close", false),
        (true, "ignore", false),
    ] {
        let case = format!("covers={covers} outside={outside}");
        let (mut mgr, _stub) = manager();
        let (mut state, mut session) = crate::state::tests::test_state();
        let surface = state
            .focused_surface_id(&session.borrow_mut().read())
            .expect("surface");
        let fields = serde_json::json!({
            "scope_kind": "surface", "keyboard": "none",
            "covers_scope": covers, "outside_click": outside,
        });
        let target = Some(surface);
        let id = open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, target);
        let narrow = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(150.0, 300.0));
        let layout = crate::adapters::ui::LayoutContext {
            active_workspace: 0,
            active_workspace_id: 0,
            pane_rects: Vec::new(),
            surface_rects: vec![(surface, narrow)],
            active_tab_ids: Vec::new(),
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        };
        let mut draw = |state: &mut MainViewState| {
            drawn_in(state, &session.borrow_mut().read(), &mgr, Some(&layout))
        };
        assert_eq!(draw(&mut state), [id], "{case}");
        let collapsed = state.popup_paint.plugin.boxes[0].rect;
        assert!(collapsed.width() < narrow.width(), "{case}: {collapsed:?}");
        // 접힌 팝업은 테두리를 상자 안쪽에 그리므로 구멍이 상자 그대로다.
        let inside = hole.then_some(0.0);
        assert_hole_or_target(&state, id, inside, &format!("collapsed {case}"));

        state.popups.expand_plugin(id);
        assert_eq!(draw(&mut state), [id], "{case}");
        assert!(state.popup_paint.plugin.boxes[0].rect.width() >= 200.0);
        assert_hole_or_target(&state, id, None, &format!("expanded {case}"));
    }
}

/// 덮지 않는 `keyboard: none` 팝업을 `size` 크기로 폭 `window`인 창 또는 `surface_rect` 범위에 그리고, WebView가 빼는 물리 픽셀마다
/// [왼쪽, 위, 오른쪽, 아래]와 그린 상자를 돌려준다. 페이지는 창보다 사방으로 넓어 구멍을 자르지 않는다.
fn all_hole_edges(
    size: Vec2,
    window: f32,
    surface_rect: Option<Rect>,
    ppp: f32,
) -> (Vec<[f32; 4]>, Rect, MainViewState) {
    let (mut mgr, _stub) = manager();
    let (mut state, mut session) = crate::state::tests::test_state();
    let surface = state
        .focused_surface_id(&session.borrow_mut().read())
        .expect("surface");
    let scope_kind = surface_rect.map_or("window", |_| "surface");
    let fields = serde_json::json!({
        "scope_kind": scope_kind, "keyboard": "none", "covers_scope": false,
        "outside_click": "ignore", "size": { "width": size.x, "height": size.y },
    });
    let target = surface_rect.map(|_| surface);
    let id = open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, target);
    let layout = surface_rect.map(|rect| crate::adapters::ui::LayoutContext {
        active_workspace: 0,
        active_workspace_id: 0,
        pane_rects: Vec::new(),
        surface_rects: vec![(surface, rect)],
        active_tab_ids: Vec::new(),
        workspace_rect: None,
        surface_owners: Vec::new(),
        tab_content_rects: Vec::new(),
    });
    let shown = drawn_on(
        &mut state,
        &session.borrow_mut().read(),
        &mgr,
        layout.as_ref(),
        Vec2::new(window, 800.0),
    );
    assert_eq!(shown, [id]);
    let rect = state.popup_paint.plugin.boxes[0].rect;
    let page = tasty_model::PhysicalRect {
        x: tasty_model::PhysicalPx(-100.0),
        y: tasty_model::PhysicalPx(-100.0),
        width: tasty_model::PhysicalPx(4000.0),
        height: tasty_model::PhysicalPx(4000.0),
    };
    let cards = webview_notice_cards(&state, ppp);
    let holes = crate::state::pointer::webview_edges::notice_clip_holes(page, &cards);
    let edges = holes.iter().map(|hole| {
        let (left, top) = (hole.x + page.x, hole.y + page.y);
        [left.0, top.0, (left + hole.width).0, (top + hole.height).0]
    });
    (edges.collect(), rect, state)
}

/// 접히지 않는 팝업의 구멍 하나([`all_hole_edges`]).
fn hole_edges(
    size: Vec2,
    window: f32,
    surface_rect: Option<Rect>,
    ppp: f32,
) -> ([f32; 4], Rect, MainViewState) {
    let (holes, rect, state) = all_hole_edges(size, window, surface_rect, ppp);
    assert_eq!(rect.size(), size, "not collapsed");
    let [edges] = holes[..] else {
        panic!("one hole: {holes:?}");
    };
    (edges, rect, state)
}

/// 논리 좌표 `v`를 그리는 물리 픽셀 경계.
fn painted_px(v: f32, ppp: f32) -> f32 {
    tasty_model::LogicalPx(v).to_physical(ppp).0.round()
}

/// Given 페이지 위의 `keyboard: none` 팝업, When 배율이 정수이거나 아닐 때 구멍을 내면, Then 구멍은 픽셀에 맞춘 상자와 그
/// 바깥 1 논리 px 테두리가 닿는 픽셀까지다. 테두리 자리는 팝업의 포인터 영역이 아니다.
#[test]
fn the_hole_keeps_the_border_drawn_outside_the_popup_box() {
    let scope = Rect::from_min_size(Pos2::new(100.3, 100.5), Vec2::new(700.0, 500.0));
    for ppp in [1.0_f32, 1.1, 1.2, 1.25, 1.5, 1.75, 2.0] {
        let (edges, rect, state) = hole_edges(Vec2::new(200.0, 100.0), 1280.0, Some(scope), ppp);
        let border = tasty_model::LogicalPx(1.0).to_physical(ppp).0;
        let expected = [
            (painted_px(rect.min.x, ppp) - border).floor(),
            (painted_px(rect.min.y, ppp) - border).floor(),
            (painted_px(rect.max.x, ppp) + border).ceil(),
            (painted_px(rect.max.y, ppp) + border).ceil(),
        ];
        assert_eq!(edges, expected, "ppp {ppp} box {rect:?}");
        assert!(state.popup_owns_point(rect.min + Vec2::splat(0.5)));
        assert!(!state.popup_owns_point(rect.min - Vec2::splat(0.5)));
    }
}

/// Given 창과 폭이 같아 양옆이 소속 범위 끝에 붙은 팝업, When 구멍을 내면, Then 양옆은 범위에서 끝나고, 범위 안쪽인
/// 위아래에는 테두리가 들어간다. 폭 1440, 배율 1.2는 범위 끝의 f32 곱셈 오차가 정수를 넘는 경우다.
#[test]
fn the_hole_of_a_popup_at_the_scope_edge_stays_inside_the_scope() {
    for (window, ppp) in [
        (1280.0_f32, 1.0_f32),
        (1280.0, 1.25),
        (1280.0, 1.5),
        (1280.0, 2.0),
        (1440.0, 1.2),
    ] {
        let (edges, rect, _state) = hole_edges(Vec2::new(window, 100.0), window, None, ppp);
        assert_eq!((rect.min.x, rect.max.x), (0.0, window));
        let border = tasty_model::LogicalPx(1.0).to_physical(ppp).0;
        let expected = [
            0.0,
            (painted_px(rect.min.y, ppp) - border).floor(),
            painted_px(window, ppp),
            (painted_px(rect.max.y, ppp) + border).ceil(),
        ];
        assert_eq!(edges, expected, "ppp {ppp} box {rect:?}");
    }
}

/// Given 아이콘 프레임보다 좁거나 낮은 surface에 접힌 팝업, When 구멍을 내면, Then 구멍은 프레임을 범위로 자른 부분이라 이웃
/// 페이지에 닿지 않는다. 폭이 0인 범위에는 그려지는 것이 없어 구멍도 없다.
#[test]
fn the_hole_of_a_collapsed_popup_larger_than_its_scope_is_cut_at_the_scope() {
    let min = Pos2::new(100.3, 100.5);
    for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
        for size in [[20.0, 300.0], [300.0, 20.0], [20.0, 20.0]] {
            let scope = Rect::from_min_size(min, size.into());
            let (holes, frame, _state) =
                all_hole_edges(Vec2::new(200.0, 100.0), 1280.0, Some(scope), ppp);
            assert!(scope.contains_rect(frame), "{frame:?} in {scope:?}");
            let cut = frame.max.x == scope.max.x || frame.max.y == scope.max.y;
            assert!(cut, "{frame:?} reaches the edge of {scope:?}");
            let expected = [frame.min.x, frame.min.y, frame.max.x, frame.max.y];
            let expected = expected.map(|v| painted_px(v, ppp));
            assert_eq!(holes, [expected], "ppp {ppp} scope {scope:?}");
        }
    }
    let empty = Rect::from_min_size(min, Vec2::new(0.0, 300.0));
    let (_, _, state) = all_hole_edges(Vec2::new(200.0, 100.0), 1280.0, Some(empty), 1.0);
    assert!(webview_notice_cards(&state, 1.0).is_empty(), "empty scope");
}

/// Given 좁은 surface에 접힌 `keyboard: none` 팝업, When 처음부터 프레임마다 출력과 구멍을 함께 보면, Then 팝업이 그려지지
/// 않은 프레임에는 구멍이 없고, 그려진 프레임부터 있다.
#[test]
fn a_collapsed_popup_cuts_its_hole_only_in_frames_that_paint_it() {
    let (mut mgr, _stub) = manager();
    let (mut state, mut session) = crate::state::tests::test_state();
    let surface = state
        .focused_surface_id(&session.borrow_mut().read())
        .expect("surface");
    let fields = serde_json::json!({
        "scope_kind": "surface", "keyboard": "none",
        "covers_scope": false, "outside_click": "ignore",
    });
    let target = Some(surface);
    open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, target);
    let scope = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(150.0, 300.0));
    let layout = crate::adapters::ui::LayoutContext {
        active_workspace: 0,
        active_workspace_id: 0,
        pane_rects: Vec::new(),
        surface_rects: vec![(surface, scope)],
        active_tab_ids: Vec::new(),
        workspace_rect: None,
        surface_owners: Vec::new(),
        tab_content_rects: Vec::new(),
    };
    let ctx = tasty_egui_theme::new_context();
    let seen: Vec<(bool, bool)> = (0..3)
        .map(|_| {
            let output = frame_on(
                &ctx,
                &mut state,
                &session.borrow_mut().read(),
                &mgr,
                Some(&layout),
                Vec2::new(1280.0, 800.0),
            );
            let rect = state.popup_paint.plugin.boxes[0].rect;
            let painted = crate::adapters::ui::popup::display::paints_in(&output, rect);
            (painted, !webview_notice_cards(&state, 1.0).is_empty())
        })
        .collect();
    assert_eq!(seen, [(false, false), (true, true), (true, true)]);
}

/// Given 아이콘 프레임보다 좁은 surface에 접힌 plugin 팝업, When 포인터 대상을 묻고 누르면, Then 범위로 자른 프레임만 팝업의
/// 영역이다. 범위 밖에 걸친 프레임 자리는 이웃의 것이고 눌러도 팝업이 앞으로 오지 않는다.
#[test]
fn a_collapsed_popup_owns_the_pointer_only_inside_its_scope() {
    for keyboard in ["none", "text"] {
        let (mut mgr, _stub) = manager();
        let (mut state, mut session) = crate::state::tests::test_state();
        let surface = state
            .focused_surface_id(&session.borrow_mut().read())
            .expect("surface");
        let fields = serde_json::json!({
            "scope_kind": "surface", "keyboard": keyboard,
            "covers_scope": false, "outside_click": "ignore",
        });
        let target = Some(surface);
        let id = open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, target);
        let scope = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(20.0, 300.0));
        let layout = crate::adapters::ui::LayoutContext {
            active_workspace: 0,
            active_workspace_id: 0,
            pane_rects: Vec::new(),
            surface_rects: vec![(surface, scope)],
            active_tab_ids: Vec::new(),
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        };
        let inside = scope.center();
        let outside = [scope.min.x - 1.0, scope.max.x + 1.0].map(|x| Pos2::new(x, inside.y));
        let mut raised = |at: Pos2| {
            // 앱은 프레임 끝에 누름 기록을 지운다.
            state.press_snapshot = None;
            state.plugin_popup_focus_bumps.clear();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                events: vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            tasty_egui_theme::new_context()
                .run_pass(input, |ctx| {
                    crate::plugin_bridge::popup_render::draw_plugin_popups(
                        ctx,
                        &mut state,
                        &session.borrow_mut().read(),
                        Some(crate::app::plugins::plugin_display::PluginDisplay::new(
                            &mgr,
                        )),
                        Some(&layout),
                    );
                })
                .textures_delta
                .clear();
            let owned = state.popup_owns_point(at);
            (owned, state.plugin_popup_focus_bumps.contains(&id))
        };
        assert_eq!(raised(inside), (true, true), "{keyboard}");
        for at in outside {
            assert_eq!(raised(at), (false, false), "{keyboard} {at:?}");
        }
    }
}

/// Given 선언을 아직 받지 않은 채 장착된 `keyboard: none` 팝업이 키를 받는 팝업보다 나중에 열렸을 때, When 첫 프레임을
/// 그리면, Then 상자와 덮개는 팝업 목록이 가진 순번을 쓰고 그 순번대로 그린다.
#[test]
fn the_first_frame_of_a_popup_mounted_without_its_declaration_uses_the_declared_rank() {
    let (mut mgr, _stub) = manager();
    let (mut state, mut session) = crate::state::tests::test_state();
    let keyed = open(&mut mgr, &mut state, &mut session, "keyed", "text");
    let none = serde_json::json!({ "keyboard": "none" });
    mgr.declare_popup(PLUGIN, "quiet", decl(none))
        .expect("declare");
    let quiet = mgr
        .open_targeted_popup_instance(PLUGIN, "quiet", serde_json::Value::Null)
        .expect("opened");
    let key = mgr.take_popup_node_key(quiet).expect("node key");
    state
        .popups
        .mount_plugin(quiet, key, &PopupScope::Window, None);
    let rank = |state: &MainViewState, id| state.popups.plugin_scope_and_rank(id).unwrap().1;
    let mounted = rank(&state, quiet);
    assert!(mounted > rank(&state, keyed), "mounted in front");

    let _first = frame_on(
        &Context::default(),
        &mut state,
        &session.borrow_mut().read(),
        &mgr,
        None,
        Vec2::new(1280.0, 800.0),
    );
    assert!(rank(&state, quiet) < rank(&state, keyed), "declared rank");
    let expected = [quiet, keyed].map(|id| (PopupNode::Plugin(id), rank(&state, id)));
    let paint = &state.popup_paint.plugin;
    for regions in [&paint.boxes, &paint.covers] {
        let seen: Vec<_> = regions
            .iter()
            .map(|r| (r.owner.expect("owner").0, r.z_seq))
            .collect();
        assert_eq!(seen, expected);
    }
    assert_eq!(top_at_center(&state), Some(PopupNode::Plugin(keyed)));
}

/// Given 열린 팝업, When 같은 id를 다른 `keyboard`로 다시 선언하면, Then 디버그 목록의 순번은 연 때의 선언을 따른다.
#[test]
#[cfg(debug_assertions)]
fn the_debug_rank_follows_the_declaration_the_instance_opened_with() {
    for (opened, redeclared) in [("none", "text"), ("text", "none")] {
        let (mut mgr, _stub) = manager();
        let (mut state, mut session) = crate::state::tests::test_state();
        open(&mut mgr, &mut state, &mut session, "viewer", opened);
        let stamp = |mgr: &PluginManager| {
            let id = serde_json::json!(1);
            crate::adapters::ipc::handler::debugging::popup::handle_list(Some(mgr), id, |_| None)
                .result
                .unwrap()["instances"][0]["z_seq"]
                .as_u64()
                .unwrap()
        };
        let before = stamp(&mgr);
        assert_eq!(before == 0, opened == "none", "{opened}");
        let fields = serde_json::json!({ "keyboard": redeclared });
        mgr.declare_popup(PLUGIN, "viewer", decl(fields))
            .expect("redeclare");
        assert_eq!(stamp(&mgr), before, "{opened} -> {redeclared}");
    }
}

/// Given 폭이 0인 surface에 접힌 plugin 팝업, When 범위의 경계선 위를 누르면, Then 그려지는 것이 없으므로 포인터 대상이
/// 아니고 앞으로 오거나 닫히지도 않는다. 범위를 덮는 선언과 바깥 클릭으로 닫히는 선언에서도 같다.
#[test]
fn a_collapsed_popup_with_nothing_to_show_owns_no_pointer() {
    for covers in [false, true] {
        for outside in ["ignore", "close"] {
            let case = format!("covers={covers} outside={outside}");
            let (mut mgr, _stub) = manager();
            let (mut state, mut session) = crate::state::tests::test_state();
            let surface = state
                .focused_surface_id(&session.borrow_mut().read())
                .expect("surface");
            let fields = serde_json::json!({
                "scope_kind": "surface", "keyboard": "text",
                "covers_scope": covers, "outside_click": outside,
            });
            let target = Some(surface);
            open_declared(&mut mgr, &mut state, &mut session, "viewer", fields, target);
            let scope = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(0.0, 300.0));
            let layout = crate::adapters::ui::LayoutContext {
                active_workspace: 0,
                active_workspace_id: 0,
                pane_rects: Vec::new(),
                surface_rects: vec![(surface, scope)],
                active_tab_ids: Vec::new(),
                workspace_rect: None,
                surface_owners: Vec::new(),
                tab_content_rects: Vec::new(),
            };
            let at = scope.center();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                events: vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            tasty_egui_theme::new_context()
                .run_pass(input, |ctx| {
                    crate::plugin_bridge::popup_render::draw_plugin_popups(
                        ctx,
                        &mut state,
                        &session.borrow_mut().read(),
                        Some(crate::app::plugins::plugin_display::PluginDisplay::new(
                            &mgr,
                        )),
                        Some(&layout),
                    );
                })
                .textures_delta
                .clear();
            assert!(!state.popup_owns_point(at), "{case}");
            assert!(state.plugin_popup_focus_bumps.is_empty(), "{case}");
            assert!(state.plugin_popup_closes.is_empty(), "{case}");
        }
    }
}
