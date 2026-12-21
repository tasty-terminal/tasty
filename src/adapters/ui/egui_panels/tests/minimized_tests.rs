//! 최소화한 surface 의 egui 본문. 실제 빈 자리 surface 로 `draw_egui_panels` 를 돌고 그 프레임이 등록한 본문 영역을 본다.

use crate::core::display_mode::SurfaceDisplayMode;
use tasty_model::PhysicalRect;
use tasty_type_geometry::length::PhysicalPx;

fn frame(
    ctx: &egui::Context,
    state: &mut crate::state::RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    pane: u32,
) {
    let engine = session.borrow_mut();
    let read = engine.read();
    let rects = [(
        pane,
        PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(800.0),
            height: PhysicalPx(600.0),
        },
    )];
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    ctx.run_pass(raw, |ctx| {
        crate::adapters::ui::draw_egui_panels(ctx, state, &read, &rects, 1.0);
    })
    .textures_delta
    .clear();
}

/// 최소화하면 종류별 본문을 그리지 않아 본문 영역이 없다. 일반으로 돌리면 다시 그린다.
#[test]
fn a_minimized_surface_draws_no_body() {
    use tasty_core::DomainEvent as E;
    let id = 700_201;
    let model = crate::state::tests::test_model(vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id,
            name: "Empty".into(),
            category: 0,
            index: 0,
            pane: id,
        },
        E::TabCreated {
            id,
            pane: id,
            index: 0,
            name: "Empty".into(),
            surface: tasty_core::SurfaceSpec {
                id,
                kind: "empty".into(),
                data: None,
            },
        },
    ]);
    let (mut state, mut session) = crate::state::tests::test_state_from_model(model);
    let ctx = tasty_egui_theme::new_context();
    let body_of = |state: &crate::state::RequestContext| {
        state
            .surface_body_areas
            .iter()
            .filter(|(_, port)| port.id == id)
            .count()
    };
    frame(&ctx, &mut state, &mut session, id);
    assert!(body_of(&state) > 0, "일반 surface 는 본문을 그린다");
    session
        .borrow_mut()
        .live
        .display_modes
        .set(id, SurfaceDisplayMode::Minimized);
    frame(&ctx, &mut state, &mut session, id);
    assert_eq!(body_of(&state), 0, "최소화한 surface 는 본문이 없다");
    session
        .borrow_mut()
        .live
        .display_modes
        .set(id, SurfaceDisplayMode::Normal);
    frame(&ctx, &mut state, &mut session, id);
    assert!(body_of(&state) > 0, "일반으로 돌리면 다시 그린다");
}
