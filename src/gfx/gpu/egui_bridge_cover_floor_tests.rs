//! host·plugin Window 덮개가 섞인 메인 창의 창 하한. 장면(`popup_render::cover_floor_tests::Scene`)을 제품 패스
//! 순서로 그리고, 제품처럼 패스 끝 뒤에 host·plugin 묶음 층 정렬(`enforce_host_plugin_popup_z_order`)을 건다.

use super::{enforce_host_plugin_popup_z_order, host_popup_should_render_on_top};
use crate::adapters::ui::popup::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::tutorial::topic_popup::TUTORIAL_TOPICS_POPUP_ID;
use crate::plugin_bridge::popup_render::cover_floor_tests::{
    ABOVE_HOST, BELOW_HOST, Scene, Seen, host_area, host_block, plugin_block, plugin_shell,
};
use crate::state::focus_node::FocusNode;
use tasty_plugin_manifest::PopupScopeDecl;

const P: u64 = 42;
const Q: u64 = 43;

/// 제품처럼 패스 끝 뒤에 층을 정렬하는 패스 하나. `plugin_top` 은 이 창에 그리는 plugin 인스턴스 z 의 최대다.
fn ordered_pass(s: &mut Scene, plugin_top: u64) -> Seen {
    let on_top = host_popup_should_render_on_top(s.state.popups.max_open_z_seq(), Some(plugin_top));
    s.pass_with(|ctx, state| {
        enforce_host_plugin_popup_z_order(
            ctx,
            &state.popup_layers,
            &state.plugin_popup_layers,
            on_top,
        );
    })
}

fn settle_ordered(s: &mut Scene, plugin_top: u64) -> Seen {
    ordered_pass(s, plugin_top);
    ordered_pass(s, plugin_top);
    s.normalize();
    ordered_pass(s, plugin_top)
}

/// Tab 하나를 넣고 그 몫을 층 정렬 패스로 돈다.
fn ordered_tab(s: &mut Scene, plugin_top: u64) {
    assert!(
        s.feed(crate::plugin_bridge::popup_render::cover_floor_tests::key(
            egui::Key::Tab,
            egui::Modifiers::NONE
        )),
        "Tab reaches egui"
    );
    while !s.input.is_empty() {
        ordered_pass(s, plugin_top);
    }
    ordered_pass(s, plugin_top);
}

/// T-PC-4: Given 팔레트(host Window 덮개, 낮은 z) 위에 plugin Window 덮개(높은 z)가 그려져 층 정렬까지 안정됐다,
/// Then 포커스 노드는 plugin 덮개이고, 창 하한은 그리는 자리와 따로 계산한 plugin 막이다. 그 막이의 Area 가 있고
/// 셸 바깥·막이 안 좌표의 맨 위 레이어가 막이이며, 팔레트 Area 레이어는 입력을 받지 않는다.
#[test]
fn a_plugin_window_cover_over_a_host_cover_floors_the_window_on_its_block() {
    let mut s = Scene::new();
    let palette = s.open_host(COMMAND_PALETTE_POPUP_ID);
    settle_ordered(&mut s, ABOVE_HOST);
    s.add_plugin(P, PopupScopeDecl::Window, true, ABOVE_HOST);
    let seen = settle_ordered(&mut s, ABOVE_HOST);
    {
        let engine = s.session.borrow_mut();
        assert_eq!(
            s.state.focus_node(&engine.read()),
            FocusNode::Popup(PopupNode::Plugin(P)),
            "the plugin cover is the focus node"
        );
    }
    let block = plugin_block(P);
    assert_eq!(seen.start_floor, Some(block), "start floor");
    assert_eq!(seen.end_floor, Some(block), "end floor");
    assert!(
        s.ctx.memory(|m| m.areas().visible_last_frame(&block)),
        "the block Area was shown"
    );
    let corner = egui::pos2(4.0, 4.0);
    let shells = &s.state.webview_overlay.prev_plugin_rects;
    assert!(
        shells.iter().all(|(_, r)| !r.contains(corner)),
        "대조: the point is outside the shell {shells:?}"
    );
    assert_eq!(s.ctx.layer_id_at(corner), Some(block), "hit test");
    assert!(
        !s.ctx
            .memory(|m| m.allows_interaction(host_area(COMMAND_PALETTE_POPUP_ID, palette))),
        "the palette layer takes input under the plugin floor"
    );
}

/// T-PC-4 순회 대조: Given 튜토리얼 목록(버튼 목록 host Window 덮개, 낮은 z) 위에 plugin Window 덮개가 있다, When
/// Tab 을 거듭 치면, Then 목록 버튼도 창 입력칸도 포커스를 얻지 않는다(plugin 셸에는 Tab 받을 위젯이 없다).
#[test]
fn tab_under_a_plugin_cover_over_a_host_button_list_reaches_nothing() {
    let mut s = Scene::new();
    s.open_host(TUTORIAL_TOPICS_POPUP_ID);
    settle_ordered(&mut s, ABOVE_HOST);
    s.add_plugin(P, PopupScopeDecl::Window, true, ABOVE_HOST);
    settle_ordered(&mut s, ABOVE_HOST);
    for step in 0..4 {
        ordered_tab(&mut s, ABOVE_HOST);
        assert_eq!(s.focused(), None, "Tab {step} gave a covered widget focus");
    }
}

/// T-PC-5: Given plugin Window 덮개(낮은 z) 위에 튜토리얼 목록(host Window 덮개, 높은 z)이 있다, Then 창 하한은 host
/// 막이고 Tab 은 목록 버튼으로 가며 창 입력칸으로 가지 않는다. 층 순서는 plugin 묶음이 host 묶음 아래이고, plugin 셸
/// 레이어는 입력을 받지 않는다.
#[test]
fn a_host_window_cover_over_a_plugin_cover_floors_the_window_on_the_host_block() {
    let mut s = Scene::new();
    s.add_plugin(P, PopupScopeDecl::Window, true, BELOW_HOST);
    settle_ordered(&mut s, BELOW_HOST);
    let topics = s.open_host(TUTORIAL_TOPICS_POPUP_ID);
    let seen = settle_ordered(&mut s, BELOW_HOST);
    let block = host_block(TUTORIAL_TOPICS_POPUP_ID, topics);
    assert_eq!(seen.start_floor, Some(block), "start floor");
    assert_eq!(seen.end_floor, Some(block), "end floor");
    let at = |l: egui::LayerId| s.ctx.memory(|m| m.layer_ids().position(|x| x == l));
    let host_bottom = at(block).expect("host block ordered");
    let plugin_top = at(plugin_shell(P)).expect("plugin shell ordered");
    assert!(
        plugin_top < host_bottom,
        "the plugin group is below the host group"
    );
    assert!(
        !s.ctx.memory(|m| m.allows_interaction(plugin_shell(P))),
        "the plugin shell takes input under the host floor"
    );
    for step in 0..3 {
        ordered_tab(&mut s, BELOW_HOST);
        assert!(!s.on_side(), "Tab {step} moved to a covered window widget");
    }
    assert!(s.focused().is_some(), "Tab reached the host cover");
}

/// T-PC-12(z 교차 기록): Given 펼친 plugin 덮개(z 최저), host Window 덮개(그 위), 덮지 않는 plugin(z 최고)이 있다,
/// Then 창 하한은 z 최대 덮개인 host 막이다. 층은 plugin 묶음이 위라(덮지 않는 plugin 의 z) 펼친 plugin 의 셸(접기
/// 버튼)이 입력을 받을 수 있는지 기록한다(알려진 묶음 한계). 창 입력칸은 Tab 을 받지 않는다.
#[test]
fn crossing_z_keeps_the_top_cover_as_the_floor() {
    let mut s = Scene::new();
    s.add_plugin(Q, PopupScopeDecl::Surface, false, BELOW_HOST);
    s.state.popups.expand_plugin(Q);
    settle_ordered(&mut s, BELOW_HOST);
    let topics = s.open_host(TUTORIAL_TOPICS_POPUP_ID);
    settle_ordered(&mut s, BELOW_HOST);
    s.add_plugin(P, PopupScopeDecl::Window, false, ABOVE_HOST);
    let seen = settle_ordered(&mut s, ABOVE_HOST);
    assert_eq!(
        seen.end_floor,
        Some(host_block(TUTORIAL_TOPICS_POPUP_ID, topics)),
        "end floor"
    );
    let fold = s.ctx.memory(|m| m.allows_interaction(plugin_shell(Q)));
    // 기록(알려진 묶음 한계): plugin 묶음이 위라 하한 아래 z 의 펼친 셸(접기 버튼)도 입력을 받는다.
    assert!(
        fold,
        "the expanded plugin shell below the floor z takes input"
    );
    for step in 0..3 {
        ordered_tab(&mut s, ABOVE_HOST);
        assert!(!s.on_side(), "Tab {step} moved to a covered window widget");
    }
}

#[test]
fn hiding_a_scope_excludes_its_host_and_plugin_popups_from_compositing_order() {
    use crate::adapters::ui::popup::PopupScope;
    use crate::app::plugin_display::PluginDisplay;
    use crate::intent::OpenRequest;

    let on_top = |s: &Scene, layout: &crate::adapters::ui::LayoutContext| {
        super::visible_host_on_top(&s.state.popups, Some(PluginDisplay::new(&s.mgr)), layout)
    };
    let mut s = Scene::new();
    let mut layout = s.layout();
    let tab = 23;
    layout.active_tab_ids.push((7, tab));
    s.state
        .popups
        .open_request(
            &OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Tab(tab)).focused(),
            true,
        )
        .expect("host command palette on a tab");
    s.add_plugin(P, PopupScopeDecl::Window, true, 0);
    assert!(on_top(&s, &layout));
    layout.active_tab_ids.retain(|(_, id)| *id != tab);
    assert!(!on_top(&s, &layout));
    layout.active_tab_ids.push((7, tab));
    assert!(on_top(&s, &layout));

    s.add_plugin(Q, PopupScopeDecl::Surface, true, ABOVE_HOST);
    assert!(!on_top(&s, &layout));
    let shown = std::mem::take(&mut layout.surface_rects);
    assert!(on_top(&s, &layout));
    layout.surface_rects = shown;
    assert!(!on_top(&s, &layout));
}
