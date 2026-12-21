//! 펼친 plugin 부모 팝업이 연 피커를 Esc 가 아닌 접기 버튼으로 접은 뒤의 키 주인. 접힌 묶음에서 키를 받는 것은 보이는
//! 보기 버튼(plugin 부모)이다. 숨은 피커는 덮는 노드가 아니므로 정규화가 포커스를 그 피커로 되돌리지 않는다.

use super::handle_trigger;
use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::defs;
use crate::adapters::ui::popup::key_input::occlusion::PopupKeyOwner;
use crate::adapters::ui::popup::kinds::file_picker::FILE_PICKER_POPUP_ID;
use crate::plugin_bridge::popup_scope::sync_plugin_popup_scopes;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::RequestContext;
use crate::state::tests::test_state;
use serde_json::json;
use tasty_host_plugin::manager::PopupInstance;
use tasty_ipc::caller::CallerContext;

const PLUGIN: &str = "com.example.picker";
const PARENT: u64 = 7;

/// 좁은 surface 에 결속된 plugin 부모(창 위로 펼침)와 그 부모가 연 피커(함께 펼침).
struct Scene {
    state: RequestContext,
    session: EngineSession,
    mgr: crate::plugin::PluginManager,
    layout: LayoutContext,
    ctx: egui::Context,
}

impl Scene {
    fn new() -> Self {
        let (mut state, mut session) = test_state();
        let sid = state
            .focused_surface_id(&session.borrow_mut().read())
            .expect("surface");
        let mut inst = PopupInstance {
            plugin_id: PLUGIN.into(),
            popup_id: "open".into(),
            contribute: serde_json::from_value(json!({
                "id": "open", "trigger": {"kind": "event", "event_key": "test.open"},
                "scope": "surface"
            }))
            .unwrap(),
            z_seq: 1,
        };
        inst.contribute.size_hint = Some(tasty_plugin_manifest::PopupSizeHint {
            width: 800,
            height: 600,
        });
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        mgr.insert_popup_instance_for_test(PARENT, inst);
        crate::plugin_bridge::popup_scope::mount_opened_popup(
            &mut state,
            &mut mgr,
            PARENT,
            Some(sid),
        );
        for def in defs::all_defs() {
            state.popups.register_def(def, 1.0);
        }
        let narrow = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 120.0));
        let layout = LayoutContext {
            active_workspace: 0,
            active_workspace_id: 0,
            pane_rects: vec![],
            surface_rects: vec![(sid, narrow)],
            active_tab_ids: vec![],
            workspace_rect: None,
            surface_owners: Vec::new(),
            tab_content_rects: Vec::new(),
        };
        let mut scene = Self {
            state,
            session,
            mgr,
            layout,
            ctx: tasty_egui_theme::new_context(),
        };
        scene.state.popups.expand_plugin(PARENT);
        scene.frame();
        {
            let mut engine = scene.session.borrow_mut();
            let caller = CallerContext::Plugin {
                plugin_id: PLUGIN.into(),
            };
            let response = handle_trigger(
                &mut scene.state,
                &mut engine,
                &caller,
                json!(1),
                &json!({"owner_popup_instance": PARENT}),
            );
            assert!(response.result.is_some(), "{response:?}");
            for intent in scene.state.take_pending_intents() {
                crate::intent::popup::handle(&mut scene.state, &mut engine, &intent);
            }
        }
        scene.frame();
        assert!(scene.picker().0, "피커는 부모와 함께 펼친 채 열린다");
        scene
    }

    fn raw(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            events,
            ..Default::default()
        }
    }

    /// 제품 순서의 한 패스: host 팝업 층(실제 정의 본문) 뒤 plugin 팝업 렌더.
    fn frame(&mut self) {
        drop(self.frame_out());
    }

    /// [`Self::frame`]과 같고 그 패스 출력을 돌려준다.
    fn frame_out(&mut self) -> egui::FullOutput {
        let engine = self.session.borrow_mut();
        let (state, mgr, layout) = (&mut self.state, &self.mgr, &self.layout);
        let mut out = self.ctx.run_pass(Self::raw(Vec::new()), |ctx| {
            crate::adapters::ui::popup::frame::draw_popup_layer(ctx, state, &engine.read(), layout);
            sync_plugin_popup_scopes(state, mgr.popup_instances());
            crate::plugin_bridge::popup_render::draw_plugin_popups(
                ctx,
                state,
                &engine.read(),
                Some(crate::app::plugins::plugin_display::PluginDisplay::new(mgr)),
                Some(layout),
            );
        });
        out.textures_delta.clear();
        self.state.close_input_pass(&self.ctx);
        self.state.press_snapshot = None;
        out
    }

    /// `pos` 의 주 버튼 누름 한 패스. 누름을 그리기 전에 적용하고(`frame_press`) host 팝업을 누름과 함께 그린다.
    fn press(&mut self, pos: egui::Pos2) {
        let engine = self.session.borrow_mut();
        let (state, mgr, layout) = (&mut self.state, &self.mgr, &self.layout);
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        self.ctx
            .run_pass(Self::raw(events), |ctx| {
                sync_plugin_popup_scopes(state, mgr.popup_instances());
                crate::plugin_bridge::popup_render::draw_plugin_popups(
                    ctx,
                    state,
                    &engine.read(),
                    Some(crate::app::plugins::plugin_display::PluginDisplay::new(mgr)),
                    Some(layout),
                );
                let press = crate::adapters::ui::popup::frame::frame_press(
                    ctx,
                    state,
                    &engine.read(),
                    Some(layout),
                );
                let mut popups =
                    std::mem::replace(&mut state.popups, crate::adapters::ui::PopupManager::new());
                popups.draw_routed(
                    ctx,
                    &mut |_, _| crate::adapters::ui::PopupAction::None,
                    Some(layout),
                    &crate::adapters::ui::input::edit_key::EditBindings::default(),
                    &[],
                    press.as_ref(),
                );
                state.popups = popups;
            })
            .textures_delta
            .clear();
        self.state.press_snapshot = None;
    }

    /// 피커의 (펼침, 접힘).
    fn picker(&mut self) -> (bool, bool) {
        let p = self.state.popups.get_mut(FILE_PICKER_POPUP_ID).unwrap();
        (p.expanded(), p.collapsed())
    }

    /// 접힌 묶음을 몇 패스 그린 뒤 피커가 열린 채 접혔고 키 주인이 보기 버튼(plugin 부모)인지 본다.
    fn assert_folded_with_the_button_keyed(&mut self, how: &str) {
        for _ in 0..3 {
            self.frame();
        }
        assert!(
            self.state.popups.is_open(FILE_PICKER_POPUP_ID),
            "{how}: 피커는 열린 채다"
        );
        let (expanded, collapsed) = self.picker();
        assert!(!expanded && collapsed, "{how}: 피커는 부모와 함께 접힌다");
        assert_eq!(
            self.state.popup_key_owner(),
            Some(PopupKeyOwner::Plugin(PARENT)),
            "{how}: 접힌 묶음의 키 주인은 보이는 보기 버튼(plugin 부모)이다"
        );
    }
}

/// T-G5-1: Given 펼친 plugin 부모와 그 부모가 연 피커(피커가 포커스 노드), When plugin 부모의 제목줄 접기 버튼이 부르는
/// 접기(`refold_plugin`, popup_render 의 접기 버튼 처리)로 묶음을 접으면, Then 피커는 열린 채 접히고 키 주인은 보이는
/// 보기 버튼인 plugin 부모다.
#[test]
fn folding_the_plugin_parent_hands_the_keys_to_its_view_button() {
    let mut scene = Scene::new();
    scene.state.popups.set_focused(FILE_PICKER_POPUP_ID, true);
    scene.state.popups.refold_plugin(PARENT);
    scene.assert_folded_with_the_button_keyed("plugin 부모 접기");
}

/// T-G5-2: Given 펼친 plugin 부모와 그 부모가 연 피커, When 피커 제목줄의 host 접기 버튼을 누르면(누름 패스가
/// 포커스를 피커에 준다), Then 묶음째 접히고 키 주인은 보이는 보기 버튼인 plugin 부모다.
#[test]
fn the_picker_collapse_button_hands_the_keys_to_the_parent_view_button() {
    let mut scene = Scene::new();
    let button = scene
        .state
        .popups
        .get_mut(FILE_PICKER_POPUP_ID)
        .unwrap()
        .collapse_btn_rect()
        .expect("펼친 피커는 접기 버튼이 있다");
    scene.press(button.center());
    assert!(
        !scene.state.popups.plugin_is_expanded(PARENT),
        "피커 접기 버튼은 plugin 부모도 접는다"
    );
    scene.assert_folded_with_the_button_keyed("피커 접기 버튼");
}

/// P5: 펼친 plugin 부모와 함께 창 위에 펼친 host 피커가 자기 자식을 열면, 덮는 맨 위 노드인 그 자식이 키를 갖고
/// 피커는 열린 채 키 없이 창 배치다. 그 안정 패스에도 피커는 셸 자기 토큰(Panel border-frame)이다. 키 소유로 고르는
/// 쌍이었다면 popup-border-unfocused였다. 피커가 맨 위 덮개일 때는 plugin 부모에 포커스를 줘도 정규화가 피커로 되돌려
/// (키 주인 Host) plugin 부모가 키를 가진 안정 패스는 피커가 보이는 동안 없다.
#[test]
fn a_picker_shown_over_the_window_without_the_keys_keeps_its_own_border() {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    use crate::adapters::ui::popup::{PopupScope, PopupState};
    use crate::intent::OpenRequest;
    const CHILD: crate::adapters::ui::popup::PopupId = "fold_focus_test_picker_child";
    let mut scene = Scene::new();
    scene
        .state
        .popups
        .set_focus(Some(PopupNode::Plugin(PARENT)));
    scene.frame();
    assert_eq!(
        scene.state.popup_key_owner(),
        Some(PopupKeyOwner::Host),
        "normalization hands the keys back to the picker on top"
    );
    let picker = scene
        .state
        .popups
        .get_mut(FILE_PICKER_POPUP_ID)
        .unwrap()
        .instance;
    scene.state.popups.register(PopupState::new(
        CHILD,
        "test",
        egui::vec2(120.0, 80.0),
        PopupScope::Window,
    ));
    let sid = scene
        .state
        .focused_surface_id(&scene.session.borrow_mut().read())
        .expect("surface");
    let mut request = OpenRequest::new(CHILD, PopupScope::Surface(sid)).focused();
    request.parent = Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Host(picker));
    let child = scene
        .state
        .popups
        .open_request(&request, true)
        .expect("picker child");
    scene.frame();
    let out = scene.frame_out();
    assert_eq!(
        scene.state.popups.focused_dismissal_target().map(|t| t.1),
        Some(child),
        "the picker child on top holds the keys"
    );
    let p = scene.state.popups.instance(picker).unwrap();
    assert!(
        p.open && p.expanded(),
        "the picker is shown over the window"
    );
    assert_eq!(p.placement_scope(), PopupScope::Window);
    assert_eq!(
        scene.state.popups.parent_of(p),
        Some(crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(PARENT))
    );
    let frame = p.box_rect().expect("the picker box is drawn");
    let outer: Vec<egui::Color32> = crate::painted_test_support::Painted::from_output(&out)
        .strokes_on(frame)
        .into_iter()
        .filter(|(kind, _)| *kind == egui::StrokeKind::Outside)
        .map(|(_, color)| color)
        .collect();
    let th = crate::theme::theme();
    assert_eq!(
        outer,
        vec![th.border_frame().to_egui()],
        "the picker keeps its own border without the keys"
    );
    assert_ne!(
        th.border_frame().to_egui(),
        th.popup_border_unfocused().to_egui()
    );
}
