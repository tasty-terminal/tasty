//! 메인 창의 host Window 덮개(명령 팔레트) 아래 창 위젯은 egui 포커스를 받지 않는다. 창 하한은 Window 덮개 후보
//! 가운데 맨 위의 덮음 막이 레이어다(`PopupManager::window_cover_floor`). 창처럼 배경 위젯을 그린 뒤 host 팝업
//! 층(`draw_popup_layer`)과 메인 창 패스 끝(`finish_pass_focus`)을 그리고, 키는 창 입력 큐(`WindowInput`)로 넣는다.
//! 패스 시작은 그 패스 후보로 하한을 다시 정한다(`release_closed_focus`).

use super::repro::screen;
use super::{PANE_L, layout, scene};
use crate::adapters::ui::popup::frame::draw_popup_layer;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupInstanceId, PopupScope, defs};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::intent::OpenRequest;
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::RequestContext;
use crate::state::focusing::focus_node::FocusNode;

/// 팔레트 아래 배경 입력칸 id.
const SIDE: &str = "cover_floor_side_field";

fn tab() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Tab,
        physical_key: Some(egui::Key::Tab),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 창처럼 배경 입력칸을 그린 뒤 host 팝업 층을 그리는 패스를 남은 몫이 없을 때까지 돌리고 빈 패스 하나를 더 그린다.
fn drain(
    ctx: &egui::Context,
    state: &mut RequestContext,
    engine: &EngineRead<'_>,
    input: &mut WindowInput,
    side: &mut String,
) {
    loop {
        let more = !input.is_empty();
        let mut held = HeldPastes::default();
        input
            .run_pass(
                state,
                ctx,
                screen(),
                &mut held,
                &mut |_| {},
                |ctx, state| {
                    let take = state.surfaces_take_keys();
                    crate::adapters::ui::popup::key_input::body_keys::with_body_keys(
                        ctx,
                        take,
                        || {
                            ctx.root_ui(|root_ui| {
                                egui::CentralPanel::default().show(root_ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(side).id(egui::Id::unique(SIDE)),
                                    );
                                })
                            });
                        },
                    );
                    draw_popup_layer(ctx, state, engine, &layout());
                    state.popups.finish_pass_focus(ctx, &[]);
                },
            )
            .1
            .textures_delta
            .clear();
        if !more {
            return;
        }
    }
}

/// `drain` 의 한 패스를 돌고, 위젯을 그리는 때(패스 첫머리의 `release_closed_focus` 뒤) egui 가 읽는 창 하한을 돌려준다.
fn floor_in_pass(
    ctx: &egui::Context,
    state: &mut RequestContext,
    engine: &EngineRead<'_>,
    input: &mut WindowInput,
    side: &mut String,
) -> Option<egui::LayerId> {
    let mut floor = None;
    let mut held = HeldPastes::default();
    input
        .run_pass(
            state,
            ctx,
            screen(),
            &mut held,
            &mut |_| {},
            |ctx, state| {
                floor = ctx.memory(|m| m.top_modal_layer());
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.add(egui::TextEdit::singleline(side).id(egui::Id::unique(SIDE)));
                    })
                });
                draw_popup_layer(ctx, state, engine, &layout());
                state.popups.finish_pass_focus(ctx, &[]);
            },
        )
        .1
        .textures_delta
        .clear();
    floor
}

fn open_palette(state: &mut RequestContext) -> PopupInstanceId {
    state
        .popups
        .open_request(
            &OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Window)
                .centered()
                .focused(),
            true,
        )
        .expect("palette opens")
}

/// `iid` 의 덮음 막이 레이어(그리는 자리 `draw.rs` 의 `area_id_of(..).with(COVER_BLOCK)`).
fn cover_block(id: crate::adapters::ui::popup::PopupId, iid: PopupInstanceId) -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        crate::adapters::ui::popup::draw::area_id_of(id, iid)
            .with(crate::adapters::ui::popup::draw::COVER_BLOCK),
    )
}

/// T-TAB-5: Given 메인 창에 명령 팔레트(host Window 덮개)가 열려 포커스 노드다, When Tab 을 거듭 치면, Then 포커스는
/// 덮인 배경 입력칸으로 가지 않는다.
#[test]
fn tab_under_the_command_palette_stays_off_the_window_widgets() {
    let (mut state, mut session) = scene(PANE_L);
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let mut input = WindowInput::default();
    let mut side = String::new();
    let palette = open_palette(&mut state);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    assert_eq!(
        state.focus_node(&read),
        FocusNode::Popup(PopupNode::Host(palette))
    );
    for step in 0..4 {
        assert!(
            input.key(&mut state, &read, false, tab()).is_some(),
            "Tab {step} reaches egui"
        );
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        assert_ne!(
            ctx.memory(|m| m.focused()),
            Some(egui::Id::unique(SIDE)),
            "Tab {step} moved to the covered window widget"
        );
    }
}

/// Window 덮개 정의 `id` 를 연다.
fn open_window(
    state: &mut RequestContext,
    id: crate::adapters::ui::popup::PopupId,
) -> PopupInstanceId {
    state
        .popups
        .open_request(
            &OpenRequest::new(id, PopupScope::Window)
                .centered()
                .focused(),
            true,
        )
        .unwrap_or_else(|| panic!("{id} opens"))
}

/// E1: Given 팔레트(A) 위에 튜토리얼 목록(B)이 그려져 B 가 창 하한이다, When 패스 사이에 B 를 닫고 원격 도구(C)를
/// 함께 열면, Then 다음 패스가 위젯을 그리는 때의 하한은 이번 후보(A, C) 가운데 맨 위인 C 다(아직 그리지 않았어도
/// 후보다). 하한이 비면 그 패스의 Tab 이 덮인 창 위젯으로 갈 수 있다. 대조: C 없이 B 만 닫으면 하한은 A 다.
#[test]
fn a_cover_opened_with_the_close_floors_the_pass_on_the_top_candidate() {
    use crate::adapters::ui::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID;
    use crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID;
    for open_c in [true, false] {
        let (mut state, mut session) = scene(PANE_L);
        for def in defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let mut input = WindowInput::default();
        let mut side = String::new();
        let palette = open_palette(&mut state);
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        let topics = open_window(&mut state, TUTORIAL_TOPICS_POPUP_ID);
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        assert_eq!(
            ctx.memory(|m| m.top_modal_layer()),
            Some(cover_block(TUTORIAL_TOPICS_POPUP_ID, topics)),
            "B 가 하한이다"
        );
        state.popups.close_instance(
            topics,
            crate::adapters::ui::popup::PopupCloseReason::Command,
        );
        let c = open_c.then(|| open_window(&mut state, REMOTE_TOOL_POPUP_ID));
        state.normalize_focus(&read);
        let expected = match c {
            Some(c) => cover_block(REMOTE_TOOL_POPUP_ID, c),
            None => cover_block(COMMAND_PALETTE_POPUP_ID, palette),
        };
        assert_eq!(
            floor_in_pass(&ctx, &mut state, &read, &mut input, &mut side),
            Some(expected),
            "open_c={open_c}: 위젯을 그리는 때의 하한이 이번 후보의 맨 위가 아니다"
        );
    }
}

/// E1: Given 팔레트(A) 하나가 그려져 하한이다, When 패스 사이에 A 를 닫고 원격 도구(C)를 함께 열면, Then 다음 패스가
/// 위젯을 그리는 때의 하한은 이번 후보 C 다(비우지 않는다). 그 패스 끝도 C 를 하한으로 등록한다.
#[test]
fn a_cover_opened_with_the_only_close_floors_its_first_pass() {
    use crate::adapters::ui::popup::kinds::remote_tool::REMOTE_TOOL_POPUP_ID;
    let (mut state, mut session) = scene(PANE_L);
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let mut input = WindowInput::default();
    let mut side = String::new();
    let palette = open_palette(&mut state);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    state.popups.close_instance(
        palette,
        crate::adapters::ui::popup::PopupCloseReason::Command,
    );
    let c = open_window(&mut state, REMOTE_TOOL_POPUP_ID);
    state.normalize_focus(&read);
    assert_eq!(
        floor_in_pass(&ctx, &mut state, &read, &mut input, &mut side),
        Some(cover_block(REMOTE_TOOL_POPUP_ID, c)),
        "위젯을 그리는 때 하한이 이번 후보 C 가 아니다"
    );
    assert_eq!(
        ctx.memory(|m| m.top_modal_layer()),
        Some(cover_block(REMOTE_TOOL_POPUP_ID, c)),
        "패스 끝이 C 를 하한으로 등록했다"
    );
}

/// Given 팔레트(A)가 그려져 있고 지난 패스 끝 하한이 그 패스 순서에 없는 덮개 B 의 막이 레이어다(B 는 열렸지만
/// 아직 그려지지 않았다), When 다음 패스 전에 B 를 닫으면, Then 다음 패스가 위젯을 그리는 때의 하한은 이번 후보 A 다.
/// 포크의 등록(`set_modal_layer`)은 순서 있는 레이어가 이미 등록된 패스에서 순서 없는 B 를 받지 않으므로, 이 시험은
/// 지난 패스 끝 하한을 포크 패치(`sync_top_modal_layer`)로 B 로 둔다.
#[test]
fn a_closed_floor_that_was_never_drawn_gives_way_to_the_live_cover() {
    use crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID;
    let (mut state, mut session) = scene(PANE_L);
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let engine = session.borrow_mut();
    let read = engine.read();
    let ctx = tasty_egui_theme::new_context();
    let mut input = WindowInput::default();
    let mut side = String::new();
    let palette = open_palette(&mut state);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    drain(&ctx, &mut state, &read, &mut input, &mut side);
    let topics = open_window(&mut state, TUTORIAL_TOPICS_POPUP_ID);
    let b = cover_block(TUTORIAL_TOPICS_POPUP_ID, topics);
    ctx.memory_mut(|m| m.sync_top_modal_layer(Some(b)));
    assert!(
        ctx.memory(|m| m.layer_ids().all(|l| l != b)),
        "대조: B 는 지난 패스 순서에 없다"
    );
    state.popups.close_instance(
        topics,
        crate::adapters::ui::popup::PopupCloseReason::Command,
    );
    state.normalize_focus(&read);
    assert_eq!(
        floor_in_pass(&ctx, &mut state, &read, &mut input, &mut side),
        Some(cover_block(COMMAND_PALETTE_POPUP_ID, palette)),
        "닫힌 B 대신 살아 있는 A 가 하한이다"
    );
}

/// 좁은 surface 에서 접힌 뒤 창 위로 펼친 workflow 목록(host Surface 팝업, Window 배치 덮개)을 연다.
fn open_expanded_workflow(
    s: &mut crate::plugin_bridge::popup_render::cover_floor_tests::Scene,
) -> PopupInstanceId {
    use crate::adapters::ui::popup::kinds::workflow_list::WORKFLOW_LIST_POPUP_ID;
    s.surface = Some(egui::Rect::from_min_size(
        egui::pos2(900.0, 0.0),
        egui::vec2(380.0, 300.0),
    ));
    let iid = s
        .state
        .popups
        .open_request(
            &OpenRequest::new(WORKFLOW_LIST_POPUP_ID, PopupScope::Surface(s.sid))
                .centered()
                .focused(),
            true,
        )
        .expect("workflow list opens");
    if let Some(p) = s.state.popups.instance_mut(iid) {
        p.arrange.fit = crate::adapters::ui::popup::PopupFit::Collapse;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(800.0, 800.0));
    }
    s.settle();
    assert!(
        s.state.popups.instance(iid).is_some_and(|p| p.collapsed()),
        "좁아 접힌다"
    );
    s.state.popups.expand(iid);
    s.settle();
    assert!(
        s.state.popups.instance(iid).is_some_and(|p| p.expanded()),
        "펼쳤다"
    );
    iid
}

fn workflow_block(iid: PopupInstanceId) -> egui::LayerId {
    cover_block(
        crate::adapters::ui::popup::kinds::workflow_list::WORKFLOW_LIST_POPUP_ID,
        iid,
    )
}

/// T-PC-13: Given 펼친 host Surface 팝업(workflow 목록)이 창 하한이다, When 그 팝업을 다시 접으면, Then 다음 몫 시작
/// 하한은 없고 첫 Tab 은 창 입력칸으로 간다. 펼친 패스 끝 하한은 그 팝업의 막이다.
#[test]
fn refolding_an_expanded_host_cover_returns_tab_to_the_window() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::Scene;
    let mut s = Scene::new();
    let iid = open_expanded_workflow(&mut s);
    assert_eq!(
        s.pass().end_floor,
        Some(workflow_block(iid)),
        "the expanded floor"
    );
    assert!(s.state.popups.refold(iid), "refolds");
    s.normalize();
    let seen = s.press_tab();
    assert_eq!(seen.start_floor, None, "start floor after the refold");
    assert!(s.on_side(), "first Tab focused {:?}", s.focused());
}

/// T-PC-15: Given 펼친 host Surface 팝업(workflow 목록)이 창 하한이다, When 패스 사이에 그 범위를 숨기면(그 surface 가
/// 이 프레임 배치에 없다), Then 다음 몫의 시작 하한은 없고 첫 Tab 은 창 입력칸으로 간다. 다시 보이면 하한이 돌아온다.
#[test]
fn hiding_an_expanded_host_cover_returns_tab_to_the_window() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::Scene;
    let mut s = Scene::new();
    let iid = open_expanded_workflow(&mut s);
    assert_eq!(
        s.pass().end_floor,
        Some(workflow_block(iid)),
        "the expanded floor"
    );
    let shown = s.surface.take();
    s.normalize();
    let seen = s.press_tab();
    assert_eq!(seen.start_floor, None, "start floor while hidden");
    assert!(s.on_side(), "first Tab focused {:?}", s.focused());
    s.surface = shown;
    s.normalize();
    assert_eq!(
        s.pass().start_floor,
        Some(workflow_block(iid)),
        "the floor returns"
    );
}

/// T-PC-16: Given host 덮개(팔레트)가 창 하한이다, When 무대 화면을 그리면, Then 첫 무대 패스의 시작 하한은 없고 무대
/// 레이어(배경)가 입력을 받는다. 둘째 무대 패스의 Tab 은 무대 입력칸으로 간다.
#[test]
fn the_stage_pass_puts_no_window_floor() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::Scene;
    let mut s = Scene::new();
    let palette = s.open_host(COMMAND_PALETTE_POPUP_ID);
    s.settle();
    assert_eq!(
        s.pass().end_floor,
        Some(cover_block(COMMAND_PALETTE_POPUP_ID, palette)),
        "the palette floor"
    );
    s.stage = true;
    let mut allowed = None;
    let seen = s.pass_with(|ctx, _| {
        allowed = Some(ctx.memory(|m| m.allows_interaction(egui::LayerId::background())));
    });
    assert_eq!(seen.start_floor, None, "first stage pass floor");
    assert_eq!(allowed, Some(true), "the stage layer takes input");
    s.press_tab();
    assert!(s.on_side(), "stage Tab focused {:?}", s.focused());
}

/// T-PC-17: Given 펼친 host 덮개(workflow 목록)가 등록한 자식 Foreground Area(파일 선택기 경로 메뉴와 같은 등록)의 입력칸이
/// egui 포커스다, When 패스 사이에 그 범위를 숨겨 덮개가 후보에서 빠지고 자식도 그리지 않으면, Then 첫 Tab 은 창
/// 입력칸으로 간다.
#[test]
fn hiding_a_cover_whose_child_layer_holds_focus_returns_tab_to_the_window() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::Scene;
    let mut s = Scene::new();
    let iid = open_expanded_workflow(&mut s);
    let child = egui::Id::unique("cover_floor_child_menu");
    let field = egui::Id::unique("cover_floor_child_field");
    let mut text = String::new();
    let mut draw_child = |ctx: &egui::Context, _: &mut RequestContext| {
        crate::adapters::ui::popup::child_popup_ids::report_child_popup_id(
            ctx,
            iid,
            "cover_floor_child",
            Some(child),
        );
        egui::Area::new(child)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(940.0, 40.0))
            .show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(field));
            });
    };
    s.pass_with(&mut draw_child);
    s.ctx.memory_mut(|m| m.request_focus(field));
    s.pass_with(&mut draw_child);
    s.pass_with(&mut draw_child);
    assert_eq!(s.focused(), Some(field), "the child field holds focus");
    s.surface = None;
    s.normalize();
    s.press_tab();
    assert!(s.on_side(), "first Tab focused {:?}", s.focused());
}

/// 좁은 surface 에서 덮지 않고 접힌 채 두 패스 그린 host 팝업 `G`(펼치면 창을 덮는다)를 연다.
fn collapsed_host_cover(
    s: &mut crate::plugin_bridge::popup_render::cover_floor_tests::Scene,
) -> PopupInstanceId {
    use crate::adapters::ui::popup::{PopupFit, PopupState};
    s.surface = Some(egui::Rect::from_min_size(
        egui::pos2(900.0, 0.0),
        egui::vec2(380.0, 300.0),
    ));
    s.state.popups.register(PopupState::new(
        FOLD_HOST,
        "g",
        egui::vec2(200.0, 100.0),
        PopupScope::Window,
    ));
    let iid = s
        .state
        .popups
        .open_request(
            &OpenRequest::new(FOLD_HOST, PopupScope::Surface(s.sid)).focused(),
            true,
        )
        .expect("opens");
    if let Some(p) = s.state.popups.instance_mut(iid) {
        p.close_on_outside_click = false;
        p.arrange.fit = PopupFit::Collapse;
        p.size_user_overridden = true;
        p.set_needed_size(egui::vec2(800.0, 800.0));
    }
    s.pass();
    s.pass();
    let p = s.state.popups.instance(iid).expect("open");
    assert!(
        p.collapsed() && !p.look.covers_scope,
        "drawn collapsed, not covering"
    );
    iid
}

const FOLD_HOST: crate::adapters::ui::popup::PopupId = "cover_floor_fold_host";

fn host_fold_button(iid: PopupInstanceId) -> egui::Id {
    egui::Id::unique("popup.collapse_button").with(iid.0)
}

/// T-PC-19: Given 좁은 surface 에서 덮지 않고 접힌 채 두 패스 그린 host 팝업(펼치면 창을 덮는다), When 펼친 뒤 빈
/// 패스 없이 Tab 을 치고 다음 패스를 그리면, Then Tab 은 그 팝업의 접기 버튼으로 가고, 다음 패스(처음 보인 막이가
/// 본체 위에 선 뒤) 시작이 본체를 막이 위로 옮겨 하한은 막이이고 그 포커스가 남는다. 창 입력칸은 포커스를 얻지 않는다.
#[test]
fn a_tab_right_after_expanding_a_host_cover_keeps_its_focus_on_the_next_pass() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::{Scene, host_area, host_block};
    let mut s = Scene::new();
    let iid = collapsed_host_cover(&mut s);
    s.state.popups.expand(iid);
    assert!(s.feed(tab()), "Tab reaches egui");
    s.pass();
    let first = s.focused();
    let body_over_block = s.ctx.memory(|m| {
        let at = |l: egui::LayerId| m.layer_ids().position(|x| x == l);
        matches!(
            (at(host_block(FOLD_HOST, iid)), at(host_area(FOLD_HOST, iid))),
            (Some(b), Some(a)) if a > b
        )
    });
    let next = s.pass();
    assert_eq!(first, Some(host_fold_button(iid)), "first Tab");
    assert!(
        body_over_block,
        "the first expanded pass keeps the body over its block"
    );
    assert_eq!(s.focused(), first, "the focus stays on the expanded popup");
    assert!(!s.on_side(), "a covered window widget took focus");
    assert_eq!(
        next.start_floor,
        Some(host_block(FOLD_HOST, iid)),
        "the floor of the pass after the expand"
    );
}

/// T-PC-19b: Given 덮지 않고 접힌 채 그린 host 팝업이 등록한 자식 Foreground Area 를 층 순서에 두고, 펼친 패스에
/// 팝업 층보다 먼저 그리는 창 Foreground Area X 를 처음 그렸다(본체·자식 < X < 막이), When 바로
/// 다음 입력 몫에 Tab 을 치면, Then 그 패스 시작이 본체를 막이 바로 위로, 자식을 본체 위로 옮겨 X 는 막이 아래라
/// 입력이 막히고 자식은 입력을 받으며, Tab 은 X 가 아닌 접기 버튼으로 간다. 다음 패스도 X 는 막히고 접기 버튼이
/// 포커스를 지킨다.
#[test]
fn a_window_area_first_drawn_on_the_host_expand_pass_is_blocked_on_the_next_pass() {
    use crate::plugin_bridge::popup_render::cover_floor_tests::{Scene, host_area, host_block};
    let x = egui::Id::unique("host_cover_floor_window_area");
    let x_layer = egui::LayerId::new(egui::Order::Foreground, x);
    let child = egui::Id::unique("host_cover_floor_fold_child");
    let child_layer = egui::LayerId::new(egui::Order::Foreground, child);
    let child_allowed = std::cell::RefCell::new(Vec::<bool>::new());
    let mut s = Scene::new();
    let iid = collapsed_host_cover(&mut s);
    let mut draw_child = |ctx: &egui::Context, _: &mut RequestContext| {
        crate::adapters::ui::popup::child_popup_ids::report_child_popup_id(
            ctx,
            iid,
            "host_cover_floor_fold_child",
            Some(child),
        );
        child_allowed
            .borrow_mut()
            .push(ctx.memory(|m| m.allows_interaction(child_layer)));
        egui::Area::new(child)
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(940.0, 40.0))
            .show(ctx, |ui| {
                ui.label("child");
            });
    };
    s.pass_with(&mut draw_child);
    s.pass_with(&mut draw_child);
    let (body, block) = (host_area(FOLD_HOST, iid), host_block(FOLD_HOST, iid));
    s.state.popups.expand(iid);
    s.window_area = Some(x);
    s.pass_with(&mut draw_child);
    let order: Vec<Option<usize>> = s.ctx.memory(|m| {
        let all: Vec<egui::LayerId> = m.layer_ids().collect();
        [body, child_layer, x_layer, block]
            .iter()
            .map(|l| all.iter().position(|x| x == l))
            .collect()
    });
    assert!(
        matches!(order[..], [Some(a), Some(c), Some(x), Some(b)] if x < b && b < a && a < c),
        "the expanded pass puts the window area below the cover, body and child: {order:?}"
    );
    assert!(s.feed(tab()), "Tab reaches egui");
    child_allowed.borrow_mut().clear();
    let transition = s.pass_with(&mut draw_child);
    let transition_focus = s.focused();
    let next = s.pass_with(&mut draw_child);
    assert_eq!(
        *child_allowed.borrow(),
        vec![true, true],
        "the child takes input on (transition, next)"
    );
    assert_eq!(transition.start_floor, Some(block), "transition floor");
    assert_eq!(
        transition.window_area_allowed,
        Some(false),
        "the window area is blocked on the transition pass"
    );
    assert_eq!(
        transition_focus,
        Some(host_fold_button(iid)),
        "transition Tab"
    );
    assert_ne!(
        transition_focus, transition.window_area_button,
        "the window area took Tab"
    );
    assert_eq!(
        next.window_area_allowed,
        Some(false),
        "the window area is blocked on the next pass"
    );
    assert_eq!(
        s.focused(),
        Some(host_fold_button(iid)),
        "the fold button keeps focus"
    );
    assert!(!s.on_side(), "a covered window widget took focus");
}

#[test]
fn a_focused_partial_cover_keeps_tab_local_only_until_it_closes() {
    use super::{SURFACE_L, WORKSPACE};
    for scope in [
        PopupScope::Surface(SURFACE_L),
        PopupScope::Tab(SURFACE_L),
        PopupScope::Pane(PANE_L),
        PopupScope::Workspace(WORKSPACE),
    ] {
        let (mut state, mut session) = scene(PANE_L);
        for def in defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        let mut input = WindowInput::default();
        let mut side = String::new();
        let owner = state
            .popups
            .open_request(
                &OpenRequest::new(COMMAND_PALETTE_POPUP_ID, scope.clone())
                    .centered()
                    .focused(),
                true,
            )
            .unwrap();
        // Keep the popup body on screen even in the narrow pane. The refold
        // tests above cover the alternative with only a compact button.
        state.popups.instance_mut(owner).unwrap().arrange.fit =
            crate::adapters::ui::popup::PopupFit::Shrink;
        for _ in 0..2 {
            drain(&ctx, &mut state, &read, &mut input, &mut side);
        }
        assert_eq!(
            state.popups.host_key_owner().unwrap().placement_scope(),
            scope
        );
        assert!(!state.popups.instance(owner).unwrap().collapsed());
        for reverse in [false, true, false, true] {
            let mut event = tab();
            if let egui::Event::Key { modifiers, .. } = &mut event {
                modifiers.shift = reverse;
            }
            assert!(input.key(&mut state, &read, false, event).is_some());
            let floor = floor_in_pass(&ctx, &mut state, &read, &mut input, &mut side);
            assert_eq!(
                floor,
                Some(cover_block(COMMAND_PALETTE_POPUP_ID, owner)),
                "{scope:?}"
            );
            drain(&ctx, &mut state, &read, &mut input, &mut side);
            assert_ne!(ctx.memory(|m| m.focused()), Some(egui::Id::unique(SIDE)));
            assert!(ctx.memory(|m| m.top_modal_layer()).is_none());
        }
        state
            .popups
            .close_instance(owner, crate::adapters::ui::popup::PopupCloseReason::Command);
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        assert!(input.key(&mut state, &read, true, tab()).is_some());
        drain(&ctx, &mut state, &read, &mut input, &mut side);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            Some(egui::Id::unique(SIDE)),
            "{scope:?}"
        );
    }
}
