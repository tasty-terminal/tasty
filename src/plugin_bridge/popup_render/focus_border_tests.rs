//! plugin 팝업 셸 테두리의 포커스 쌍. 장면은 제품 패스 순서(누름·키 몫 → surface 스냅샷 → host 팝업 층 → plugin
//! 렌더)로 한 패스씩 그리고(`Scene::pass`), 그 패스 출력의 바깥선 색과 막대 수를 본다.
//!
//! - 좁은 범위 plugin 팝업은 키를 가지면 `popup-border-focused`, 아니면 `popup-border-unfocused`다.
//! - 창 범위로 선언했거나 창 위로 펼친 plugin 팝업은 키와 상관없이 자기 토큰(`border-default`)이다.
//! - host·plugin 셸과 surface가 함께 있으면 안정 패스마다 포커스를 보이는 곳은 하나다.

use super::tests::{instance, layout_with_surface};
use super::*;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::occlusion::PopupKeyOwner;
use crate::adapters::ui::popup::window_input_test_support::{WindowInput, surface_marks};
use crate::adapters::ui::popup::{PopupInstanceId, PopupInstances, PopupState};
use crate::painted_test_support::Painted;
use egui::Modifiers;

const HOST: crate::adapters::ui::popup::PopupId = "plugin_focus_border_test_host";
const PLUGIN: u64 = 1;
const SIZE: Vec2 = Vec2::new(1280.0, 900.0);
/// host 팝업 위에 놓을 plugin z. host z는 프로세스 전역 증가값(`next_popup_z_seq`)이라 같은 프로세스의 다른 시험
/// 수와 순서에 따라 커진다. 시험 프로세스가 닿을 수 없는 값을 쓴다.
const ABOVE_HOST: u64 = 1 << 40;

/// plugin 팝업 1과, 있으면 host 팝업 X가 열린 장면.
struct Scene {
    state: crate::state::RequestContext,
    session: crate::runtime::engine_session::EngineSession,
    mgr: crate::plugin::PluginManager,
    ctx: Context,
    layout: LayoutContext,
    input: WindowInput,
    /// 포커스 surface 범위의 host 팝업(키를 받는 좁은 셸, 바깥 누름에 닫히지 않음).
    x: Option<PopupInstanceId>,
}

/// 장면 조건.
struct Setup {
    decl: PopupScopeDecl,
    /// 포커스 surface의 범위 사각형.
    surface: Rect,
    host: bool,
    plugin_z: u64,
}

impl Scene {
    fn new(setup: Setup) -> Self {
        crate::i18n::init("en");
        let (mut state, session) = crate::state::tests::test_state();
        let sid = state
            .focused_surface_id(&session.core_state)
            .expect("surface");
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let surface_decl = setup.decl == PopupScopeDecl::Surface;
        let mut inst = instance(
            setup.decl,
            surface_decl.then_some(sid),
            PopupAnchor::ScreenCenter,
        );
        inst.contribute.dismiss_on_outside_click = false;
        // 덮는 팝업은 그 범위의 포커스 위치가 되어(`normalize_focus`) 키를 surface로 돌려줄 수 없다. 창 위로 펼치면
        // 선언과 상관없이 덮는다.
        inst.contribute.layout.covers_scope = false;
        inst.z_seq = setup.plugin_z;
        if !surface_decl {
            // 창 범위 선언은 이 창에 결속해야 그려진다.
            state.plugin_window_popups.insert(PLUGIN);
        }
        mgr.insert_popup_instance_for_test(PLUGIN, inst);
        let x = setup.host.then(|| {
            state.popups.register(
                PopupState::new(
                    HOST,
                    "test",
                    Vec2::new(240.0, 160.0),
                    crate::adapters::ui::popup::PopupScope::Window,
                )
                .with_instances(PopupInstances::PerScopeTarget),
            );
            let req = crate::intent::OpenRequest::new(
                HOST,
                crate::adapters::ui::popup::PopupScope::Surface(sid),
            )
            .focused();
            let iid = state.popups.open_request(&req, true).expect("X");
            let p = state.popups.instance_mut(iid).expect("X");
            p.close_on_outside_click = false;
            p.size_user_overridden = true;
            p.set_needed_size(Vec2::new(240.0, 160.0));
            iid
        });
        let mut scene = Self {
            state,
            session,
            mgr,
            ctx: Context::default(),
            layout: layout_with_surface(sid, setup.surface),
            input: WindowInput::default(),
            x,
        };
        scene.settle();
        scene
    }

    /// 제품 순서의 한 패스. 몫은 창처럼 나누고(`take_pass`), surface 스냅샷은 그리기 전에 채운다.
    fn pass(&mut self) -> egui::FullOutput {
        let engine = self.session.borrow_mut();
        let read = engine.read();
        let events = self.input.take_pass(&mut self.state, &self.ctx);
        self.state.refresh_frame_key_focus(&read);
        self.ctx.begin_pass(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            events,
            ..Default::default()
        });
        crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes(
            &mut self.state,
            self.mgr.popup_instances(),
        );
        crate::adapters::ui::popup::frame::draw_popup_layer(
            &self.ctx,
            &mut self.state,
            &read,
            &self.layout,
        );
        draw_plugin_popups(
            &self.ctx,
            &mut self.state,
            &read,
            Some(crate::app::plugin_display::PluginDisplay::new(&self.mgr)),
            Some(&self.layout),
        );
        let out = self.ctx.end_pass();
        self.state.close_input_pass(&self.ctx);
        self.state.press_snapshot = None;
        out
    }

    /// 같은 입력 없이 두 패스를 그리고 둘째 출력을 돌려준다(안정 패스).
    fn settle(&mut self) -> egui::FullOutput {
        drop(self.pass());
        self.pass()
    }

    /// `pos` 누름 패스(전이 패스)와 뗌 패스를 그리고 전이 패스 출력을 돌려준다.
    fn click(&mut self, pos: Pos2) -> egui::FullOutput {
        {
            let engine = self.session.borrow_mut();
            self.input.press(&mut self.state, &engine.read(), pos);
        }
        let pressed = self.pass();
        self.input.queue_mut().push(Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        });
        drop(self.pass());
        pressed
    }

    /// 그 패스에 plugin 팝업 1을 그린 셸 사각형.
    fn plugin_box(&self) -> Rect {
        let [(_, rect)] = self.state.webview_overlay.prev_plugin_rects[..] else {
            panic!(
                "one plugin shell drawn: {:?}",
                self.state.webview_overlay.prev_plugin_rects
            );
        };
        rect
    }

    fn x_box(&self) -> Rect {
        self.state
            .popups
            .instance(self.x.expect("X"))
            .and_then(|p| p.box_rect())
            .expect("X drawn")
    }

    fn marks(&mut self) -> (usize, usize, usize) {
        surface_marks(&mut self.state, &mut self.session)
    }
}

fn surface_setup(surface: Rect) -> Setup {
    Setup {
        decl: PopupScopeDecl::Surface,
        surface,
        host: false,
        plugin_z: 1,
    }
}

/// plugin 셸이 접히지 않는 넓은 surface 범위.
fn wide() -> Rect {
    Rect::from_min_size(Pos2::new(0.0, 0.0), SIZE)
}

/// 선언 크기(400×200)보다 좁아 접히는 surface 범위.
fn narrow() -> Rect {
    Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(300.0, 220.0))
}

/// 그 패스에 `rect`에 그린 바깥 1px 테두리 색. 바깥선은 정확히 한 번 그린다.
fn outline(out: &egui::FullOutput, rect: Rect) -> egui::Color32 {
    let outer: Vec<egui::Color32> = Painted::from_output(out)
        .strokes_on(rect)
        .into_iter()
        .filter(|(kind, _)| *kind == egui::StrokeKind::Outside)
        .map(|(_, color)| color)
        .collect();
    assert_eq!(outer.len(), 1, "one outline on {rect:?}: {outer:?}");
    outer[0]
}

fn key_owner(scene: &Scene) -> Option<PopupKeyOwner> {
    scene.state.popup_key_owner()
}

/// 좁은 범위 plugin 키 주인은 popup-border-focused로 테두리를 칠하고 막대를 그리지 않는다.
#[test]
fn a_surface_plugin_popup_that_owns_the_keys_shows_focus_with_its_border() {
    let mut scene = Scene::new(surface_setup(wide()));
    scene
        .state
        .popups
        .set_focus(Some(PopupNode::Plugin(PLUGIN)));
    let out = scene.settle();
    assert_eq!(key_owner(&scene), Some(PopupKeyOwner::Plugin(PLUGIN)));
    let rect = scene.plugin_box();
    let th = crate::theme::theme();
    let color = outline(&out, rect);
    let bars = crate::adapters::ui::popup::focus_bar_count(&out, &[rect]);
    assert_eq!((color, bars), (th.popup_border_focused().to_egui(), 0));
}

/// 키가 없는 좁은 범위 plugin 셸은 popup-border-unfocused다.
#[test]
fn a_surface_plugin_popup_without_the_keys_shows_the_unfocused_border() {
    let mut scene = Scene::new(surface_setup(wide()));
    scene.state.popups.set_focus(None);
    let out = scene.settle();
    assert_ne!(key_owner(&scene), Some(PopupKeyOwner::Plugin(PLUGIN)));
    let th = crate::theme::theme();
    let color = outline(&out, scene.plugin_box());
    assert_eq!(color, th.popup_border_unfocused().to_egui());
}

/// 창 범위로 선언한 plugin 셸은 키를 가졌을 때도 가지지 않았을 때도 자기 토큰(border-default)이다.
#[test]
fn a_window_plugin_popup_keeps_its_own_border_with_or_without_the_keys() {
    let mut scene = Scene::new(Setup {
        decl: PopupScopeDecl::Window,
        ..surface_setup(wide())
    });
    let th = crate::theme::theme();
    scene
        .state
        .popups
        .set_focus(Some(PopupNode::Plugin(PLUGIN)));
    let out = scene.settle();
    assert_eq!(
        key_owner(&scene),
        Some(PopupKeyOwner::Plugin(PLUGIN)),
        "the window plugin popup owns the keys"
    );
    let owning = outline(&out, scene.plugin_box());
    scene.state.popups.set_focus(None);
    let out = scene.settle();
    assert_ne!(key_owner(&scene), Some(PopupKeyOwner::Plugin(PLUGIN)));
    let idle = outline(&out, scene.plugin_box());
    let record = format!("owning={owning:?} idle={idle:?}");
    assert_eq!(owning, th.border_default().to_egui(), "{record}");
    assert_eq!(idle, th.border_default().to_egui(), "{record}");
}

/// 좁은 범위에 선언했지만 창 위로 펼친 plugin 셸은 키 주인이어도 자기 토큰이고, 펼침 제목줄 아래 선은 border-frame
/// 이다. 판정은 논리 범위가 아니라 배치 범위를 본다.
#[test]
fn an_expanded_plugin_popup_keeps_its_own_border_while_it_owns_the_keys() {
    let mut scene = Scene::new(surface_setup(narrow()));
    scene.state.popups.expand_plugin(PLUGIN);
    scene
        .state
        .popups
        .set_focus(Some(PopupNode::Plugin(PLUGIN)));
    let out = scene.settle();
    assert_eq!(
        scene
            .mgr
            .popup_instances()
            .find(|(id, _)| *id == PLUGIN)
            .map(|(_, i)| i.contribute.scope),
        Some(PopupScopeDecl::Surface),
        "declared on a surface"
    );
    assert!(
        !scene.state.plugin_popup_covers.is_empty(),
        "shown over the window: its cover is registered"
    );
    assert_eq!(key_owner(&scene), Some(PopupKeyOwner::Plugin(PLUGIN)));
    let rect = scene.plugin_box();
    let th = crate::theme::theme();
    let color = outline(&out, rect);
    let bar = display::host_bar_rect(rect);
    let title_edge: Vec<egui::Color32> = Painted::from_output(&out)
        .segments()
        .into_iter()
        .filter(|(a, b, _)| *a == bar.left_bottom() && *b == bar.right_bottom())
        .map(|(_, _, c)| c)
        .collect();
    assert_eq!(
        (color, title_edge),
        (
            th.border_default().to_egui(),
            vec![th.border_frame().to_egui()]
        )
    );
}

/// host X를 연 채로 더 높은 z의 plugin 팝업을 창 위로 펼친다. X 상자 안의 점 A와 팝업 밖의 점 B는 plugin이
/// 대상이고, A를 눌러도 X는 키를 얻지 못하며 surface 표지도 켜지지 않는다. X는 열린 채 popup-border-unfocused다.
#[test]
fn a_plugin_popup_shown_over_the_window_takes_the_points_of_the_host_popup_below() {
    let mut scene = Scene::new(Setup {
        host: true,
        plugin_z: ABOVE_HOST,
        ..surface_setup(narrow())
    });
    let x = scene.x.expect("X");
    let x_box = scene.x_box();
    let x_z = scene.state.popups.instance(x).unwrap().z_seq;
    assert!(x_z < ABOVE_HOST, "the plugin popup is above X");
    let a = Pos2::new(x_box.left() + 4.0, x_box.center().y);
    let b = Pos2::new(SIZE.x - 10.0, SIZE.y - 10.0);
    assert_eq!(
        scene.state.popup_pointer_target(a).map(|o| o.z_seq),
        Some(x_z),
        "before it is shown over the window A reaches X"
    );

    scene.state.popups.expand_plugin(PLUGIN);
    scene
        .state
        .popups
        .set_focus(Some(PopupNode::Plugin(PLUGIN)));
    drop(scene.settle());
    assert!(!scene.state.plugin_popup_covers.is_empty());
    assert_eq!(
        scene.state.popup_pointer_target(a).map(|o| o.z_seq),
        Some(ABOVE_HOST)
    );
    assert_eq!(
        scene.state.popup_pointer_target(b).map(|o| o.z_seq),
        Some(ABOVE_HOST)
    );
    drop(scene.click(a));
    drop(scene.click(b));
    let out = scene.settle();
    assert_eq!(
        scene.state.popups.focus(),
        Some(PopupNode::Plugin(PLUGIN)),
        "presses on A and B stay with the plugin popup"
    );
    assert!(scene.state.popups.instance(x).unwrap().open, "X stays open");
    let th = crate::theme::theme();
    let x_color = outline(&out, scene.x_box());
    let p_color = outline(&out, scene.plugin_box());
    let (listed, edges, beds) = scene.marks();
    let record = format!("x={x_color:?} plugin={p_color:?} marks=({listed},{edges},{beds})");
    assert_eq!(x_color, th.popup_border_unfocused().to_egui(), "{record}");
    assert_eq!(p_color, th.border_default().to_egui(), "{record}");
    assert_eq!((edges, beds), (0, 0), "no surface lit: {record}");
}

/// 한 안정 패스의 관측: X·P 바깥선, 두 셸의 막대 수, surface 표지(켜진 띠, focus 바탕).
#[derive(Debug, PartialEq)]
struct Shown {
    x: egui::Color32,
    p: egui::Color32,
    bars: usize,
    lit: (usize, usize),
}

fn shown(scene: &mut Scene, out: &egui::FullOutput) -> Shown {
    let (x, p) = (scene.x_box(), scene.plugin_box());
    let (_, edges, beds) = scene.marks();
    Shown {
        x: outline(out, x),
        p: outline(out, p),
        bars: crate::adapters::ui::popup::focus_bar_count(out, &[x, p]),
        lit: (edges, beds),
    }
}

/// host X와 plugin P가 같은 surface 범위에 함께 열려 있을 때, 누름으로 키가 X → P → surface → X로 옮겨 가는 동안
/// 안정 패스마다 포커스를 보이는 곳은 정확히 하나다. 누름 패스(전이)는 기록만 한다.
#[test]
fn one_place_shows_focus_as_the_keys_move_between_a_host_popup_a_plugin_popup_and_the_surface() {
    let mut scene = Scene::new(Setup {
        host: true,
        plugin_z: ABOVE_HOST,
        ..surface_setup(wide())
    });
    let th = crate::theme::theme();
    let focused = th.popup_border_focused().to_egui();
    let unfocused = th.popup_border_unfocused().to_egui();
    let out = scene.settle();
    let (x_box, p_box) = (scene.x_box(), scene.plugin_box());
    assert!(
        !x_box.intersects(p_box),
        "X {x_box:?} and P {p_box:?} apart"
    );
    let surface_point = Pos2::new(SIZE.x - 10.0, SIZE.y - 10.0);
    assert!(scene.state.popup_pointer_target(surface_point).is_none());

    let mut rows: Vec<(&str, Shown)> = Vec::new();
    let mut transitions: Vec<String> = Vec::new();
    rows.push(("P1 X owns", shown(&mut scene, &out)));
    for (label, at) in [
        ("P2 P owns", p_box.center()),
        ("P3 surface owns", surface_point),
        ("P4 X owns again", x_box.center()),
    ] {
        let pressed = scene.click(at);
        transitions.push(format!(
            "{label} press pass: node={:?} key_owner={:?} x={:?} p={:?} bars={}",
            scene.state.popups.focus(),
            key_owner(&scene),
            outline(&pressed, x_box),
            outline(&pressed, p_box),
            crate::adapters::ui::popup::focus_bar_count(&pressed, &[x_box, p_box]),
        ));
        let out = scene.settle();
        rows.push((label, shown(&mut scene, &out)));
    }
    // 전이 패스와 안정 패스 관측을 먼저 모아 모든 단언 메시지에 싣는다.
    let record: String = transitions
        .iter()
        .cloned()
        .chain(rows.iter().map(|(label, s)| format!("{label}: {s:?}")))
        .map(|line| format!("\n{line}"))
        .collect();
    let want = [
        (
            "P1 X owns",
            Shown {
                x: focused,
                p: unfocused,
                bars: 0,
                lit: (0, 0),
            },
        ),
        (
            "P2 P owns",
            Shown {
                x: unfocused,
                p: focused,
                bars: 0,
                lit: (0, 0),
            },
        ),
        (
            "P4 X owns again",
            Shown {
                x: focused,
                p: unfocused,
                bars: 0,
                lit: (0, 0),
            },
        ),
    ];
    let wrong: Vec<String> = want
        .iter()
        .filter_map(|(label, w)| {
            let got = &rows.iter().find(|(l, _)| l == label).expect("row").1;
            (got != w).then(|| format!("{label}: {got:?} != {w:?}"))
        })
        .collect();
    let p3 = &rows
        .iter()
        .find(|(l, _)| *l == "P3 surface owns")
        .expect("P3")
        .1;
    assert!(wrong.is_empty(), "{wrong:?}{record}");
    assert_eq!(
        (p3.x, p3.p, p3.bars),
        (unfocused, unfocused, 0),
        "P3: both shells unfocused{record}"
    );
    assert_eq!(
        p3.lit.0 + p3.lit.1,
        1,
        "P3: the surface shows focus in one place{record}"
    );
}

/// 좁은 범위에서 접힌 plugin 팝업도 키를 가지면 프레임 안쪽 선이 popup-border-focused이고 버튼 링 하나, 막대 0이다.
/// 키가 없으면 안쪽 선이 popup-border-unfocused이고 링이 없다.
#[test]
fn a_collapsed_plugin_frame_shows_focus_with_its_inner_line_and_its_ring() {
    let mut scene = Scene::new(surface_setup(narrow()));
    let th = crate::theme::theme();
    let mut seen = Vec::new();
    for (label, node) in [
        ("T7a plugin owns", Some(PopupNode::Plugin(PLUGIN))),
        ("T7b surface owns", None),
    ] {
        scene.state.popups.set_focus(node);
        // 접힌 프레임은 Area 안에 그려 페이드인이 끝난 패스에서 색을 본다.
        for _ in 0..30 {
            drop(scene.pass());
        }
        let out = scene.pass();
        let [frame] = scene.state.plugin_popup_hittest[..] else {
            panic!("{label}: one plugin frame");
        };
        assert!(
            scene.state.webview_overlay.prev_plugin_rects.is_empty(),
            "{label}: the plugin popup is collapsed"
        );
        seen.push((
            label,
            crate::adapters::ui::popup::window_input_test_support::collapsed_marks(
                &out, frame.rect,
            ),
        ));
    }
    assert_eq!(
        seen,
        vec![
            (
                "T7a plugin owns",
                (vec![th.popup_border_focused().to_egui()], 1, 0)
            ),
            (
                "T7b surface owns",
                (vec![th.popup_border_unfocused().to_egui()], 0, 0)
            ),
        ]
    );
}
