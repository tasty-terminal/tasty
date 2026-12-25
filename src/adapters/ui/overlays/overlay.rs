//! 토스트·배너·튜토리얼을 그린다. 단축키 도움말은 팝업 인스턴스다(`modifier_hint_overlay`).
//! 팝업과 같은 LayoutContext를 공유하되 입력 처리는 각 오버레이의 규칙을 따른다.

use crate::state::MainViewState;

/// 더보기 메뉴가 열려 있는 배너의 범위들. 메뉴 인스턴스가 대상 surface를 가진다.
fn mouse_capture_more_menu_open_for(
    state: &MainViewState,
) -> Vec<crate::adapters::ui::notices::banner::BannerScope> {
    crate::adapters::ui::menus::mouse_capture_menu::open_targets(state)
        .map(crate::adapters::ui::notices::banner::BannerScope::Surface)
        .collect()
}

/// 이번 몫의 키를 배너 버튼이 볼지. 배너는 팝업 층보다 나중에 그리므로, 팝업에 묶인 Enter·Space 를 팝업이 쓰지 않았어도
/// 배너 버튼을 누르지 않는다. 배너가 연 더보기 메뉴가 받은 키는 포커스를 가진 그 ⋯ 버튼만 본다(메뉴를 닫는 토글).
fn banners_take_keys(ctx: &egui::Context, state: &MainViewState) -> bool {
    use super::super::popup::{PopupPayload, key_input::focus::PopupNode};
    if state.surfaces_take_keys() {
        return true;
    }
    let Some(PopupNode::Host(owner)) = state.popups.frame_bound_key_owner() else {
        return false;
    };
    let Some(PopupPayload::MouseCaptureMenu(menu)) =
        state.popups.instance(owner).map(|popup| &popup.payload)
    else {
        return false;
    };
    ctx.memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .is_some_and(|focused| focused.rect == menu.trigger_rect)
}

/// 오버레이를 그린다. Foreground 레이어의 상대 순서는 egui_bridge에서도 조정한다.
pub(crate) fn draw_overlays(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    draw_ctx: &crate::adapters::ui::LayoutContext,
    terminal_rect: tasty_model::PhysicalRect,
    scale_factor: f32,
) {
    let reduced_motion = engine.settings.accessibility.reduced_motion;
    state
        .toasts
        .set_lifetime_ms(engine.settings.overlay.toast_duration_ms);
    state.toasts.draw(ctx, draw_ctx, reduced_motion);

    // 타이틀바와 Bay를 제외한 작업 영역을 View 배너와 튜토리얼이 함께 쓴다.
    let th = crate::theme::theme();
    let content_area = crate::adapters::ui::to_egui_rect(terminal_rect, scale_factor);
    // 메뉴가 열려 있는 동안에는 포인터가 떠나도 더보기 버튼을 강조한다.
    let more_menu_open_for = mouse_capture_more_menu_open_for(state);
    let active_workspace = engine
        .core
        .workspace_at(draw_ctx.active_workspace)
        .map(|ws| ws.id);
    let tab_name = |surface: u32| {
        let layout = engine
            .core
            .workspace_at(draw_ctx.active_workspace)?
            .pane_layout();
        let tab = layout
            .all_pane_ids()
            .into_iter()
            .filter_map(|id| layout.find_pane(id))
            .flat_map(|pane| pane.tabs.iter())
            .find(|tab| tab.contains_surface(surface))?;
        Some(engine.tab_display_name(tab, Some(surface)))
    };
    state
        .attach_size_syncs
        .sync_banner(&mut state.banners, active_workspace, tab_name);
    let takes_keys = banners_take_keys(ctx, state);
    let banner_result =
        super::super::popup::key_input::body_keys::with_body_keys(ctx, takes_keys, || {
            state.banners.draw(
                ctx,
                draw_ctx,
                &th,
                Some(content_area),
                reduced_motion,
                &more_menu_open_for,
            )
        });
    for action in banner_result.web_actions.script {
        state.dispatch_intent(
            crate::intent::Intent::Frame(
                crate::app::frame::frame_effect::DrawEffect::Html(action).into(),
            )
            .from_user_menu("html-script-banner"),
        );
    }

    for action in banner_result.web_actions.receive {
        state.dispatch_intent(
            crate::intent::Intent::Frame(
                crate::app::frame::frame_effect::DrawEffect::HtmlReceive(action).into(),
            )
            .from_user_menu("html-receive-banner"),
        );
    }

    state.banner_hovered = banner_result.hovered;
    state.banner_layer = Some(banner_result.layer);
    for popup in state
        .popups
        .entries_of_mut(super::super::menus::mouse_capture_menu::MOUSE_CAPTURE_BANNER_MENU_POPUP_ID)
    {
        if let super::super::popup::PopupPayload::MouseCaptureMenu(menu) = &mut popup.payload {
            let trigger = banner_result
                .more_buttons
                .iter()
                .find(|(scope, _, _)| {
                    *scope == super::super::notices::banner::BannerScope::Surface(menu.surface_id)
                })
                .map_or(egui::Rect::NOTHING, |(_, _, rect)| *rect);
            if let Some(pos) = super::super::menus::mouse_capture_menu::follow_trigger(
                menu,
                trigger,
                ctx.viewport_rect(),
            ) {
                // 팝업은 배너보다 먼저 그리므로 옮긴 자리는 다음 프레임에 보인다.
                popup.pos = pos;
                ctx.request_repaint();
            }
        }
    }
    for (scope, trigger_rect) in banner_result.more_clicked {
        crate::adapters::ui::menus::mouse_capture_menu::open(
            state,
            engine,
            ctx,
            &scope,
            trigger_rect,
        );
    }
    if let Some((workspace_id, clicks)) = banner_result.attach_size_sync {
        use crate::intent::AttachSizeSyncAction;
        let action = if clicks.retry {
            AttachSizeSyncAction::Retry { workspace_id }
        } else {
            AttachSizeSyncAction::Dismiss { workspace_id }
        };
        state.dispatch_intent(
            crate::intent::Intent::AttachSizeSync(action).from_user_menu("attach_size_sync_banner"),
        );
    }

    // 튜토리얼은 말풍선만 마우스를 소비하며 마커 위치는 매 프레임 다시 계산한다.
    crate::adapters::ui::tutorial::draw_tutorial_overlay(
        ctx,
        state,
        engine,
        draw_ctx,
        content_area,
        &th,
    );
}

#[test]
fn view_banner_begins_inside_the_scaled_work_area_below_the_top_bar() {
    use crate::adapters::ui::notices::banner::{BannerKey, BannerScope, BannerState, defs};
    use tasty_model::{PhysicalPx, PhysicalRect};
    let (mut state, mut session) = crate::state::tests::test_state();
    let engine = session.borrow_mut();
    let theme = crate::theme::theme();
    let top = theme.titlebar_height.value() + 48.0;
    let scale = 2.0;
    let work = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(top * scale),
        width: PhysicalPx(1600.0),
        height: PhysicalPx(900.0),
    };
    let id = defs::BANNER_MOUSE_CAPTURE;
    state
        .banners
        .push(BannerState::persistent(id, BannerScope::View));
    let ctx = tasty_egui_theme::new_context();
    let layout = crate::adapters::ui::LayoutContext::window_only();
    for _ in 0..2 {
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            draw_overlays(ctx, &mut state, &engine.read(), &layout, work, scale)
        })
        .textures_delta
        .clear();
    }
    let card = state
        .banners
        .card_rect(&BannerScope::View, &BannerKey::Host(id))
        .unwrap();
    assert_eq!(card.top(), top + theme.spacing_sm.value());
}
