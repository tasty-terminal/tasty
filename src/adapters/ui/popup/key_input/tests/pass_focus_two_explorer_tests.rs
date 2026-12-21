//! 탐색기 두 개가 같은 일반 화면에 있을 때 surface 본문의 키.
//!
//! - 포커스 노드가 A 에서 B 로 옮겨 가도 A 입력칸(찾기·새 항목 이름·주소)은 egui 포커스를 그대로 가진다. 그 뒤 B 몫의
//!   글자는 B 본문만 받고 A 입력칸은 받지 않는다. 노드가 A 로 돌아오면 A 입력칸이 다시 받는다.
//! - 앞뒤 몫: B 로 옮기기 전 A 몫에 실린 글자는 A 가, 옮긴 뒤 B 몫의 글자는 B 가 받는다.
//! - A 찾기 칸 태그로 정착한 붙여넣기는 B 몫에서는 기다리고, 한도 안에 A 로 돌아온 몫에서 한 번 들어간다. 무대를 그리는
//!   패스는 저장된 몫 노드가 A 여도 꺼내지 않는다.
//!
//! 장면은 엔진에 실제 explorer surface 둘(L=A, R=B)을 두고 제품 그리기(`draw_egui_panels`)로 그린다. 패스는 제품
//! 패스와 같은 순서 함수(`WindowInput::run_pass`)로 돌고, 창 키는 창처럼 단계 4 판정과 egui 게이트
//! (`WindowInput::key_events`)를 거친다. 패스마다 프레임 키 포커스를 먼저 채운다(제품의 다시 그리기 첫머리와 같다).

use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use egui::Event;
use winit::keyboard::{Key, KeyCode, ModifiersState, PhysicalKey, SmolStr};

use super::super::repro::screen;
use super::super::{PANE_L, PANE_R, SURFACE_L, SURFACE_R, WORKSPACE, layout, rect};
use crate::adapters::ui::input::key_class::KeyEventValue;
use crate::adapters::ui::input::key_nodes::KeyDecision;
use crate::adapters::ui::input::key_route::KeyReceiver;
use crate::adapters::ui::popup::defs;
use crate::adapters::ui::popup::frame::draw_popup_layer;
use crate::adapters::ui::popup::key_input::window_input_test_support::{PassHook, WindowInput};
use crate::explorer_ui::view::ExplorerView;
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::state::RequestContext;
use crate::state::focusing::focus_node::FocusNode;
use tasty_model::LogicalPx;
use tasty_model::PhysicalRect;

/// L 에 탐색기 A(apple·banana·cherry), R 에 탐색기 B(xray·yak·zebra)가 있는 장면.
struct TwoScene {
    state: RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    ctx: egui::Context,
    input: WindowInput,
    held: HeldPastes,
    _a: tempfile::TempDir,
    _b: tempfile::TempDir,
}

/// 패스 하나에서 본 것.
struct Seen {
    /// 몫 필터를 거쳐 egui 에 넣은 사건.
    events: Vec<Event>,
    /// 그 패스가 무대를 그렸는지.
    stage: bool,
    ime: Option<egui::output::IMEOutput>,
}

fn pane_rects() -> Vec<(u32, PhysicalRect)> {
    vec![
        (
            PANE_L,
            rect(
                LogicalPx(0.0),
                LogicalPx(0.0),
                LogicalPx(450.0),
                LogicalPx(680.0),
            )
            .to_physical(1.0),
        ),
        (
            PANE_R,
            rect(
                LogicalPx(450.0),
                LogicalPx(0.0),
                LogicalPx(450.0),
                LogicalPx(680.0),
            )
            .to_physical(1.0),
        ),
    ]
}

/// 좌우 두 pane 에 explorer surface 를 하나씩 둔 엔진. 포커스는 L 이다.
fn engine_scene(
    a: &std::path::Path,
    b: &std::path::Path,
) -> (
    RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
) {
    use tasty_core::DomainEvent as E;
    let mut events = vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: WORKSPACE,
            name: "workspace".into(),
            category: 0,
            index: 0,
            pane: PANE_L,
        },
        E::PaneSplit {
            target: PANE_L,
            pane: PANE_R,
            split: tasty_core::SplitSpec {
                direction: tasty_model::SplitDirection::Vertical,
                ratio: tasty_core::Ratio::from_f32(0.5),
                placement: tasty_core::Placement::After,
            },
        },
    ];
    for (id, pane) in [(SURFACE_L, PANE_L), (SURFACE_R, PANE_R)] {
        events.push(E::TabCreated {
            id,
            pane,
            index: 0,
            name: "explorer".into(),
            surface: tasty_core::SurfaceSpec {
                id,
                kind: "explorer".into(),
                data: None,
            },
        });
    }
    let (mut state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    for (sid, dir) in [(SURFACE_L, a), (SURFACE_R, b)] {
        session.install_surface_object(
            sid,
            Box::new(tasty_model::ExplorerPanel::new(sid, dir.into())),
        );
    }
    state.navigation.select_pane(
        &session.core_state.workspaces(),
        session.core_state.workspace_at(0).unwrap(),
        PANE_L,
    );
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    (state, session)
}

/// 창의 egui 패스 하나. 다시 그리기 첫머리처럼 프레임 키 포커스를 채우고, 분할 직후·몫 필터 전에 도착한 붙여넣기를
/// 합친다(`GpuState::take_pass_input`). 그리기는 창처럼 surface 본문(창 키 게이트 안) → host 팝업 층이거나 무대다.
/// `now` 는 붙여넣기 판정 시각이다.
fn pass_at(s: &mut TwoScene, now: Instant) -> Seen {
    let engine = s.session.borrow_mut();
    let read = engine.read();
    s.state.refresh_frame_key_focus(&read);
    let focused = s.ctx.memory(|m| m.focused()).map_or(0, |id| id.value());
    let mut stage = None;
    let (events, output) = s.input.run_pass(
        &mut s.state,
        &s.ctx,
        screen(),
        &mut s.held,
        &mut |hook| {
            if let PassHook::Taken(held, events) = hook {
                let pastes = held.frame(events, focused, now);
                events.extend(pastes.into_iter().map(Event::Paste));
            }
        },
        |ctx, state| {
            let take = state.surfaces_take_keys();
            let draws_stage = state.pass_draws_stage();
            stage.get_or_insert(draws_stage);
            if draws_stage {
                crate::adapters::ui::draw_fullscreen_stage(ctx, state, &read);
            } else {
                crate::adapters::ui::popup::key_input::body_keys::with_body_keys(ctx, take, || {
                    crate::adapters::ui::draw_egui_panels(ctx, state, &read, &pane_rects(), 1.0);
                });
                draw_popup_layer(ctx, state, &read, &layout());
            }
        },
    );
    Seen {
        events,
        stage: stage.expect("패스가 그렸다"),
        ime: output.platform_output.ime,
    }
}

fn pass(s: &mut TwoScene) -> Seen {
    pass_at(s, Instant::now())
}

/// 남은 몫을 모두 그리고 빈 패스 하나를 더 그린다.
fn drain(s: &mut TwoScene) {
    while !s.input.is_empty() {
        pass(s);
    }
    pass(s);
}

fn view(s: &TwoScene, sid: u32) -> &ExplorerView {
    s.state.explorer_views.get(sid).expect("탐색기 view")
}

fn view_mut(s: &mut TwoScene, sid: u32) -> &mut ExplorerView {
    s.state.explorer_views.get_mut(sid).expect("탐색기 view")
}

fn shown(s: &TwoScene, sid: u32) -> Vec<String> {
    s.state
        .explorer_views
        .get(sid)
        .map(|v| v.shown_entries().into_iter().map(|e| e.name).collect())
        .unwrap_or_default()
}

/// 두 탐색기의 폴더를 읽어 둔 장면. 엔진 포커스는 A 다.
fn scene() -> TwoScene {
    crate::i18n::init("en");
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    for name in ["apple.txt", "banana.txt", "cherry.txt"] {
        std::fs::write(a.path().join_local(name), b"").unwrap();
    }
    for name in ["xray.txt", "yak.txt", "zebra.txt"] {
        std::fs::write(b.path().join_local(name), b"").unwrap();
    }
    let (state, session) = engine_scene(a.path(), b.path());
    let mut s = TwoScene {
        state,
        session,
        ctx: tasty_egui_theme::new_context(),
        input: WindowInput::default(),
        held: HeldPastes::default(),
        _a: a,
        _b: b,
    };
    // 첫 그리기가 view 를 만들고 폴더 읽기를 요청한다. 읽기는 worker 가 한다.
    pass(&mut s);
    let mut reads = crate::app::files::local_reads::LocalReads::default();
    for _ in 0..4000 {
        reads.drive(|requests| s.state.explorer_views.poll_local_reads(requests));
        if !shown(&s, SURFACE_L).is_empty() && !shown(&s, SURFACE_R).is_empty() {
            break;
        }
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
    pass(&mut s);
    assert_eq!(
        shown(&s, SURFACE_L),
        ["apple.txt", "banana.txt", "cherry.txt"]
    );
    assert_eq!(shown(&s, SURFACE_R), ["xray.txt", "yak.txt", "zebra.txt"]);
    s
}

/// 포커스 칸 이동 단축키(Ctrl+]). 창처럼 winit 값으로 단계 4 가 단축키 경로를 고르는지, 같은 키·수식키가 설정의
/// `focus_pane_next` 에 맞는지 확인한 뒤 그 바인딩의 전이(`move_pane_focus_in`)를 적용하고 정규화한다.
fn focus_pane_next(s: &mut TwoScene) {
    let engine = s.session.borrow_mut();
    let read = engine.read();
    let logical = Key::Character(SmolStr::new("]"));
    let mods = ModifiersState::CONTROL;
    let value = KeyEventValue {
        logical: &logical,
        physical: PhysicalKey::Code(KeyCode::BracketRight),
        pressed: true,
        mods,
    };
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(&s.state, &read);
    let decision = crate::adapters::ui::input::key_nodes::window_key_decision(
        &s.state,
        &read,
        &value,
        false,
        egui_surface,
    );
    assert!(
        matches!(
            decision,
            KeyDecision::Path(routed) if matches!(routed.receiver, KeyReceiver::Shortcut { .. })
        ),
        "Ctrl+] 는 단축키 경로다: {decision:?}"
    );
    assert!(
        tasty_key_match::matches_any_binding(
            &read.settings.keybindings.focus_pane_next,
            &logical,
            mods
        ),
        "Ctrl+] 는 focus_pane_next 바인딩이다"
    );
    let target = s.state.command_target(&read);
    s.state.move_pane_focus_in(&read, &target, true);
    s.state.normalize_focus(&read);
}

/// 지금 포커스 노드.
fn node(s: &TwoScene) -> FocusNode {
    s.state.focus_node(&s.session.read())
}

/// 수식키 없는 글자 하나. 창처럼 끊기 → 단계 4 판정 → egui 게이트를 거친다. 게이트 결과를 돌려준다.
fn type_char(s: &mut TwoScene, c: &str) -> Option<bool> {
    let engine = s.session.borrow_mut();
    let read = engine.read();
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(&s.state, &read);
    assert!(egui_surface, "포커스 탐색기는 egui 로 입력을 받는다");
    s.input.key_events(
        &mut s.state,
        &read,
        egui_surface,
        vec![Event::Text(c.into())],
    )
}

fn focused_id(s: &TwoScene) -> Option<egui::Id> {
    s.ctx.memory(|m| m.focused())
}

/// A 에 찾기 바를 열어 그 입력칸에 egui 포커스를 두고 그 id 를 돌려준다.
fn open_find_on_a(s: &mut TwoScene) -> egui::Id {
    view_mut(s, SURFACE_L).open_find();
    for _ in 0..3 {
        pass(s);
    }
    let field = view(s, SURFACE_L)
        .find_field_id()
        .expect("A 찾기 칸이 그려졌다");
    assert_eq!(
        focused_id(s),
        Some(field),
        "A 찾기 칸이 egui 포커스를 가진다"
    );
    field
}

/// A 찾기 바가 열려 있으면 그 질의.
fn find_query(s: &TwoScene, sid: u32) -> Option<String> {
    view(s, sid).find.as_ref().map(|f| f.query().to_owned())
}

fn selected_text(s: &TwoScene, sid: u32) -> Option<String> {
    view(s, sid).selected_paths_text()
}

/// A 찾기 칸 포커스를 둔 채 노드를 B 로 옮기고, A 입력칸이 그대로인지 확인한다.
fn move_to_b_keeping(s: &mut TwoScene, field: egui::Id) {
    focus_pane_next(s);
    assert_eq!(node(s), FocusNode::Surface(Some(SURFACE_R)));
    pass(s);
    assert_eq!(
        focused_id(s),
        Some(field),
        "노드를 옮겨도 A 입력칸 포커스는 그대로"
    );
}

/// B 몫의 글자 하나를 넣고, 그 글자가 B 몫으로 egui 에 실렸는지 확인한 뒤 남은 몫을 그린다.
fn type_in_b(s: &mut TwoScene, c: &str) {
    assert_eq!(node(s), FocusNode::Surface(Some(SURFACE_R)));
    assert!(
        !view(s, SURFACE_R).text_input_active(),
        "B 는 편집 중이 아니다"
    );
    assert_eq!(
        type_char(s, c),
        Some(false),
        "글자가 egui 로 간다(팝업 결속 없음)"
    );
    drain(s);
}

/// Given A 찾기 칸에 egui 포커스, B 는 읽음·비어 있지 않음·편집 아님·선택 없음. When 노드를 B 로 옮기고 `x`. Then A 찾기
/// 바는 열린 채 질의가 비어 있고 포커스도 그대로이며, B 타입어헤드가 xray.txt 를 고른다.
#[test]
fn a_find_field_left_by_the_focus_node_does_not_take_the_next_surfaces_char() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    assert_eq!(selected_text(&s, SURFACE_R), None);
    move_to_b_keeping(&mut s, field);
    type_in_b(&mut s, "x");
    assert_eq!(
        find_query(&s, SURFACE_L).as_deref(),
        Some(""),
        "A 찾기 칸은 B 몫의 글자를 받지 않는다"
    );
    assert_eq!(focused_id(&s), Some(field), "A 찾기 칸 포커스는 그대로");
    assert!(
        selected_text(&s, SURFACE_R).is_some_and(|p| p.ends_with("xray.txt")),
        "B 타입어헤드가 xray.txt 를 고른다: {:?}",
        selected_text(&s, SURFACE_R)
    );
}

/// 대조: 노드가 A 이면 A 찾기 칸이 글자를 받는다.
#[test]
fn the_focus_nodes_find_field_takes_its_char() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    assert_eq!(type_char(&mut s, "a"), Some(false));
    drain(&mut s);
    assert_eq!(focused_id(&s), Some(field));
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("a"));
}

/// Given 질의가 빈 A 찾기 칸에 egui 포커스. When 노드를 B 로 옮겼다가(글자 없음) A 로 되돌리고 `q`. Then A 찾기 칸이
/// 받는다(포커스를 놓지 않으므로 이어서 친다).
#[test]
fn a_find_field_takes_chars_again_when_the_focus_node_comes_back() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    move_to_b_keeping(&mut s, field);
    focus_pane_next(&mut s);
    assert_eq!(node(&s), FocusNode::Surface(Some(SURFACE_L)));
    pass(&mut s);
    assert_eq!(type_char(&mut s, "q"), Some(false));
    drain(&mut s);
    assert_eq!(focused_id(&s), Some(field));
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("q"));
}

fn feed(s: &mut TwoScene, event: Event) -> Option<bool> {
    let engine = s.session.borrow_mut();
    let read = engine.read();
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(&s.state, &read);
    s.input
        .key_events(&mut s.state, &read, egui_surface, vec![event])
}

#[test]
fn the_other_explorers_arrow_binding_preserves_the_find_caret() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    move_to_b_keeping(&mut s, field);
    assert_eq!(
        feed(
            &mut s,
            egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: Some(egui::Key::ArrowDown),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }
        ),
        None
    );
    drain(&mut s);
    assert_eq!(focused_id(&s), Some(field));
}

#[test]
fn preedit_and_commit_on_the_other_explorer_leave_the_find_buffer_untouched() {
    use egui::ImeEvent;
    let ime = [
        ImeEvent::Preedit {
            text: "ㅎ".into(),
            active_range_chars: None,
        },
        ImeEvent::Commit("하".into()),
    ];
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    move_to_b_keeping(&mut s, field);
    assert_eq!(selected_text(&s, SURFACE_R), None);
    for event in ime.clone() {
        assert_eq!(
            feed(&mut s, Event::Ime(event)),
            Some(false),
            "IME 가 egui 로 실린다"
        );
    }
    drain(&mut s);
    assert_eq!(
        find_query(&s, SURFACE_L).as_deref(),
        Some(""),
        "A 질의는 빈 채"
    );
    assert_eq!(selected_text(&s, SURFACE_R), None, "B 선택도 없다");
    assert!(!view(&s, SURFACE_R).text_input_active());

    let mut s = scene();
    open_find_on_a(&mut s);
    for event in ime {
        assert_eq!(feed(&mut s, Event::Ime(event)), Some(false));
    }
    drain(&mut s);
    assert_eq!(
        find_query(&s, SURFACE_L).as_deref(),
        Some("하"),
        "대조: 노드 A 는 받는다"
    );
}

fn tab(s: &mut TwoScene, shift: bool) {
    let engine = s.session.borrow_mut();
    let read = engine.read();
    for pressed in [true, false] {
        s.input.key(
            &mut s.state,
            &read,
            true,
            Event::Key {
                key: egui::Key::Tab,
                physical_key: Some(egui::Key::Tab),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers {
                    shift,
                    ..Default::default()
                },
            },
        );
    }
    drain(s);
}

#[test]
fn navigation_in_another_explorer_preserves_the_find_caret() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    type_char(&mut s, "a");
    type_char(&mut s, "b");
    drain(&mut s);
    let mut editor = egui::TextEdit::load_state(&s.ctx, field).expect("A find state");
    editor
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(1),
        )));
    egui::TextEdit::store_state(&s.ctx, field, editor);
    move_to_b_keeping(&mut s, field);
    let mut order = Vec::new();
    loop {
        tab(&mut s, false);
        let id = focused_id(&s).expect("B Tab reaches a widget");
        let area = s
            .ctx
            .viewport(|v| v.prev_pass.widgets.get(id).unwrap().layer_id.id);
        assert!(
            s.state
                .surface_body_areas
                .iter()
                .any(|(id, port)| *id == area && port.id == SURFACE_R),
            "Tab left B, {id:?}"
        );
        if order.first() == Some(&id) {
            break;
        }
        assert!(
            !order.contains(&id) && order.len() < 100,
            "B traversal does not cycle"
        );
        order.push(id);
    }
    assert!(order.len() >= 2, "two distinct B widgets, got {order:?}");
    for id in order.iter().rev() {
        tab(&mut s, true);
        assert_eq!(focused_id(&s), Some(*id), "reverse traversal in B");
    }
    type_in_b(&mut s, "y");
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("ab"));
    focus_pane_next(&mut s);
    drain(&mut s);
    assert_eq!(
        focused_id(&s),
        Some(field),
        "returning to A restores its find field"
    );
    type_char(&mut s, "q");
    drain(&mut s);
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("aqb"));
    tab(&mut s, false);
    assert_ne!(focused_id(&s), Some(field), "A navigates its own widgets");
}

#[test]
fn the_first_reverse_tab_after_switching_enters_the_other_explorer() {
    let mut scene = scene();
    let field = open_find_on_a(&mut scene);
    move_to_b_keeping(&mut scene, field);
    tab(&mut scene, true);
    let last = focused_id(&scene).expect("B's last widget");
    let area = scene
        .ctx
        .viewport(|v| v.prev_pass.widgets.get(last).unwrap().layer_id.id);
    assert!(
        scene
            .state
            .surface_body_areas
            .iter()
            .any(|(id, port)| *id == area && port.id == SURFACE_R)
    );
    tab(&mut scene, false);
    let first = focused_id(&scene).expect("B's first widget");
    assert_ne!(first, last);
    tab(&mut scene, true);
    assert_eq!(focused_id(&scene), Some(last));
    focus_pane_next(&mut scene);
    drain(&mut scene);
    assert_eq!(focused_id(&scene), Some(field));
}

#[test]
fn a_foreign_find_caret_is_not_an_ime_anchor() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    assert!(pass(&mut s).ime.is_some());
    move_to_b_keeping(&mut s, field);
    assert!(pass(&mut s).ime.is_none(), "B does not own A's find caret");
    focus_pane_next(&mut s);
    assert!(pass(&mut s).ime.is_some());
}

#[test]
fn the_candidate_cursor_moves_between_the_two_explorer_find_fields() {
    let mut s = scene();
    let left = open_find_on_a(&mut s);
    let caret_a = pass(&mut s).ime.expect("left find caret").cursor_rect;
    move_to_b_keeping(&mut s, left);
    assert!(pass(&mut s).ime.is_none());
    view_mut(&mut s, SURFACE_R).open_find();
    for _ in 0..3 {
        pass(&mut s);
    }
    let right = view(&s, SURFACE_R)
        .find_field_id()
        .expect("right find field");
    assert_eq!(focused_id(&s), Some(right));
    let caret_b = pass(&mut s).ime.expect("right find caret").cursor_rect;
    let panes = pane_rects();
    for ((_, bounds), caret) in panes.iter().zip([caret_a, caret_b]) {
        assert!(
            crate::adapters::ui::to_egui_rect(*bounds, 1.0).contains_rect(caret),
            "caret {caret:?} must be on its focused surface"
        );
    }
    assert!(caret_a.right() < caret_b.left());
}

/// A 에 새 파일 이름 칸을 열어 egui 포커스를 두고 그 id 와 초기 이름을 돌려준다.
fn open_create_on_a(s: &mut TwoScene) -> (egui::Id, String) {
    let dir = view(s, SURFACE_L)
        .shown_dir()
        .expect("A 폴더")
        .to_path_buf();
    view_mut(s, SURFACE_L).start_create(dir, false);
    for _ in 0..3 {
        pass(s);
    }
    let field = create_field_id(s).expect("이름 칸이 열렸다");
    assert_eq!(
        focused_id(s),
        Some(field),
        "A 새 항목 이름 칸이 egui 포커스를 가진다"
    );
    let name = create_buffer(s).expect("이름 칸이 열렸다");
    assert_eq!(name, "untitled.txt");
    (field, name)
}

/// A 새 항목 이름 칸의 고정 id(그리기가 이름 칸 입력에 주는 id 와 같은 값).
fn create_field_id(s: &TwoScene) -> Option<egui::Id> {
    view(s, SURFACE_L)
        .create
        .as_ref()
        .map(|c| egui::Id::unique(("explorer_create_field", &c.dir, c.folder)))
}

fn create_buffer(s: &TwoScene) -> Option<String> {
    view(s, SURFACE_L)
        .create
        .as_ref()
        .map(|c| c.edit.buf.clone())
}

/// Given A 새 파일 이름 칸(초기값 untitled.txt)에 egui 포커스. When 노드를 B 로 옮기고 `x`. Then 이름 칸 내용과 포커스가
/// 그대로다.
#[test]
fn a_create_name_field_left_by_the_focus_node_keeps_its_name() {
    let mut s = scene();
    let (field, name) = open_create_on_a(&mut s);
    move_to_b_keeping(&mut s, field);
    type_in_b(&mut s, "x");
    assert_eq!(create_buffer(&s), Some(name), "A 이름 칸 내용이 그대로다");
    assert_eq!(focused_id(&s), Some(field));
}

/// 대조: 노드가 A 이면 이름 칸이 글자를 받는다(선택된 이름 부분을 바꾼다).
#[test]
fn the_focus_nodes_create_name_field_takes_its_char() {
    let mut s = scene();
    let (field, _) = open_create_on_a(&mut s);
    assert_eq!(type_char(&mut s, "x"), Some(false));
    drain(&mut s);
    assert_eq!(focused_id(&s), Some(field));
    assert_eq!(create_buffer(&s).as_deref(), Some("x.txt"));
}

/// A 주소 칸 편집을 시작해 egui 포커스를 두고 그 id 와 버퍼를 돌려준다. 주소 칸 입력은 고정 id 가 없어, 그리기가
/// 패스마다 그 입력의 egui 포커스로 채우는 편집 표시(`addr_editing`)로 포커스 위젯이 A 주소 칸임을 확인한다.
fn edit_address_on_a(s: &mut TwoScene) -> (egui::Id, String) {
    view_mut(s, SURFACE_L).focus_address = true;
    for _ in 0..3 {
        pass(s);
    }
    let field = focused_id(s).expect("주소 칸이 egui 포커스를 가진다");
    assert!(
        view(s, SURFACE_L).addr_editing,
        "포커스 위젯이 A 주소 칸 입력이다"
    );
    assert!(egui::TextEdit::load_state(&s.ctx, field).is_some());
    (field, view(s, SURFACE_L).addr_buffer.clone())
}

/// Given A 주소 칸 편집 중(egui 포커스). When 노드를 B 로 옮기고 `x`. Then 주소 버퍼와 포커스가 그대로다.
#[test]
fn an_address_field_left_by_the_focus_node_keeps_its_text() {
    let mut s = scene();
    let (field, before) = edit_address_on_a(&mut s);
    move_to_b_keeping(&mut s, field);
    type_in_b(&mut s, "x");
    assert_eq!(
        view(&s, SURFACE_L).addr_buffer,
        before,
        "A 주소 버퍼가 그대로다"
    );
    assert_eq!(focused_id(&s), Some(field));
    assert!(
        view(&s, SURFACE_L).addr_editing,
        "포커스 위젯이 여전히 A 주소 칸 입력이다"
    );
}

/// 대조: 노드가 A 이면 주소 칸이 글자를 받는다.
#[test]
fn the_focus_nodes_address_field_takes_its_char() {
    let mut s = scene();
    let (field, before) = edit_address_on_a(&mut s);
    assert_eq!(type_char(&mut s, "x"), Some(false));
    drain(&mut s);
    assert_eq!(focused_id(&s), Some(field));
    assert_ne!(view(&s, SURFACE_L).addr_buffer, before);
    assert!(view(&s, SURFACE_L).addr_buffer.contains('x'));
}

/// Given A 찾기 칸 포커스. When A 몫에 `a` 를 싣고 그리기 전에 노드를 B 로 옮겨 `x` 를 실으면, Then 노드가 바뀐 자리에서
/// 끊은 몫으로 그려 A 몫 글자는 A 가, B 몫 글자는 B 가 받는다.
#[test]
fn chars_queued_before_and_after_a_focus_move_go_to_their_own_surface() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    assert_eq!(type_char(&mut s, "a"), Some(false));
    focus_pane_next(&mut s);
    assert_eq!(type_char(&mut s, "x"), Some(false));
    assert_eq!(node(&s), FocusNode::Surface(Some(SURFACE_R)));
    assert_eq!(
        s.state.segment_focus,
        Some(FocusNode::Surface(Some(SURFACE_L))),
        "첫 몫은 A 노드에서 실렸다"
    );
    let first = pass(&mut s);
    assert!(
        first
            .events
            .iter()
            .any(|e| matches!(e, Event::Text(t) if t == "a"))
    );
    assert_eq!(
        find_query(&s, SURFACE_L).as_deref(),
        Some("a"),
        "A 몫의 글자는 A 가 받는다"
    );
    let mut later = Vec::new();
    while !s.input.is_empty() {
        later.extend(pass(&mut s).events);
    }
    assert!(
        later
            .iter()
            .any(|e| matches!(e, Event::Text(t) if t == "x")),
        "B 몫의 글자는 뒤 패스로 egui 에 들어갔다"
    );
    assert_eq!(focused_id(&s), Some(field));
    assert_eq!(
        find_query(&s, SURFACE_L).as_deref(),
        Some("a"),
        "B 몫의 글자는 A 가 받지 않는다"
    );
    assert!(selected_text(&s, SURFACE_R).is_some_and(|p| p.ends_with("xray.txt")));
}

fn has_paste(events: &[Event]) -> bool {
    events.iter().any(|e| matches!(e, Event::Paste(_)))
}

/// A 찾기 칸 태그로 붙여넣기를 두고 노드를 B 로 옮긴 장면. 도착 시각을 돌려준다.
fn paste_waiting_for_a(s: &mut TwoScene) -> Instant {
    let field = open_find_on_a(s);
    move_to_b_keeping(s, field);
    let arrived = Instant::now();
    s.held.add(vec![(field.value(), "banana".into())], arrived);
    arrived
}

/// Given A 찾기 칸 태그로 정착한 붙여넣기, 노드는 B, 창 키 게이트는 열림. When B 몫 패스들을 그리면, Then 붙여넣기는
/// 들어가지 않고 기다린다.
#[test]
fn a_settled_find_paste_waits_while_the_focus_node_is_another_surface() {
    let mut s = scene();
    let arrived = paste_waiting_for_a(&mut s);
    for i in 0..4 {
        assert!(s.state.surfaces_take_keys());
        let seen = pass_at(&mut s, arrived + Duration::from_millis(10 * i));
        assert!(!has_paste(&seen.events), "B 몫 패스 {i} 에 붙여넣기가 없다");
    }
    assert!(!s.held.is_empty(), "붙여넣기는 기다린다");
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some(""));
}

/// Given 같은 장면. When 한도 안에 노드를 A 로 되돌린 원시 키 없는 패스를 그리면, Then 그 패스에서 한 번 들어가고 뒤
/// 패스에는 다시 들지 않는다.
#[test]
fn a_waiting_find_paste_goes_in_once_when_the_focus_node_comes_back() {
    let mut s = scene();
    let arrived = paste_waiting_for_a(&mut s);
    for i in 0..4 {
        pass_at(&mut s, arrived + Duration::from_millis(10 * i));
    }
    focus_pane_next(&mut s);
    assert_eq!(node(&s), FocusNode::Surface(Some(SURFACE_L)));
    let back = pass_at(&mut s, arrived + Duration::from_millis(100));
    assert!(back.events.iter().all(|e| matches!(e, Event::Paste(_))));
    assert!(has_paste(&back.events), "돌아온 패스에서 들어간다");
    assert!(s.held.is_empty());
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("banana"));
    let after = pass_at(&mut s, arrived + Duration::from_millis(120));
    assert!(!has_paste(&after.events), "다시 들지 않는다");
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some("banana"));
}

/// Given 같은 장면. When 한도(`PASTE_LIMIT`)가 지난 뒤 노드를 A 로 되돌리면, Then 붙여넣기는 버려진다.
#[test]
fn a_waiting_find_paste_past_its_limit_is_dropped_when_the_focus_node_comes_back() {
    let mut s = scene();
    let arrived = paste_waiting_for_a(&mut s);
    pass_at(&mut s, arrived);
    focus_pane_next(&mut s);
    let late = arrived + crate::file::drag::PASTE_LIMIT + Duration::from_millis(1);
    let back = pass_at(&mut s, late);
    assert!(!has_paste(&back.events));
    assert!(s.held.is_empty(), "한도가 지나 버린다");
    assert_eq!(find_query(&s, SURFACE_L).as_deref(), Some(""));
}

/// Given A 찾기 칸 태그의 붙여넣기, A 몫 글자가 실려 저장된 몫 노드가 A, 창 키 게이트 열림. When 그 몫을 그리기 전에
/// 무대가 열리면, Then 무대 패스는 붙여넣기를 꺼내지 않는다. 무대 패스는 egui 포커스를 지우므로, 무대를 닫고 다시
/// 포커스를 두지 않은 채 A 로 돌아온 패스에서 붙여넣기는 태그가 맞지 않아 버려진다.
#[test]
fn a_stage_pass_keeps_a_find_paste_even_with_a_segment_of_its_surface() {
    let mut s = scene();
    let field = open_find_on_a(&mut s);
    let arrived = Instant::now();
    s.held.add(vec![(field.value(), "banana".into())], arrived);
    assert_eq!(type_char(&mut s, "q"), Some(false));
    assert_eq!(
        s.state.segment_focus,
        Some(FocusNode::Surface(Some(SURFACE_L))),
        "실린 몫은 A 노드다"
    );
    assert!(s.state.open_fullscreen_stage("blank"));
    assert!(s.state.surfaces_take_keys(), "무대 패스 입구의 결속 없음");
    let stage = pass_at(&mut s, arrived);
    assert!(stage.stage);
    assert!(
        !has_paste(&stage.events),
        "무대 패스는 붙여넣기를 꺼내지 않는다"
    );
    assert!(!s.held.is_empty(), "무대 패스 뒤에도 항목이 남는다");
    assert_eq!(focused_id(&s), None, "무대 패스는 egui 포커스를 지운다");
    assert!(s.state.close_fullscreen_stage());
    let back = pass_at(&mut s, arrived + Duration::from_millis(50));
    assert!(!back.stage);
    assert!(
        !has_paste(&back.events),
        "다시 포커스를 두지 않고 돌아온 패스에는 붙여넣기가 없다"
    );
    assert!(s.held.is_empty(), "태그가 맞지 않아 버려진다");
    assert!(
        find_query(&s, SURFACE_L).is_none_or(|q| !q.contains("banana")),
        "A 찾기 칸에 붙여넣기가 들지 않았다"
    );
}

/// surface 본문 문 판정: 몫의 키 노드가 그 surface 이거나 그 surface 의 주소 띠이면 열리고, 그 몫의 키를 안내 안쪽
/// 포커스가 있을 때 분류했으면 닫힌다. 다른 surface·팝업·무대 노드와 키 없는 몫(노드 없음)은 닫힌다.
#[test]
fn a_surface_body_takes_keys_only_from_its_own_node() {
    use crate::state::focusing::focus_node::surface_body_takes_keys as takes;
    let a = SURFACE_L;
    let b = SURFACE_R;
    for notice in [None, Some(false)] {
        assert!(takes(a, Some(FocusNode::Surface(Some(a))), notice));
        assert!(takes(a, Some(FocusNode::HtmlAddress(a)), notice));
        assert!(!takes(a, Some(FocusNode::Surface(Some(b))), notice));
        assert!(!takes(a, Some(FocusNode::HtmlAddress(b)), notice));
        assert!(!takes(a, Some(FocusNode::Surface(None)), notice));
        assert!(!takes(a, Some(FocusNode::Stage), notice));
        assert!(!takes(a, Some(FocusNode::Tutorial), notice));
        assert!(!takes(a, None, notice));
    }
    assert!(!takes(a, Some(FocusNode::Surface(Some(a))), Some(true)));
    assert!(!takes(a, Some(FocusNode::HtmlAddress(a)), Some(true)));
}
