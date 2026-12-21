//! A main window whose surface was resized by a recovery publishes the new default grid in its
//! next frame, and new terminals (a journal terminal creation, a standalone PTY) start at that
//! grid. Cells are 8×16 physical px at scale 1; the window shrinks from 1280×720 to 800×600.
use crate::app::frame::frame_effect::FrameEffect;
use tasty_model::PhysicalPx;

const CW: f32 = 8.0;
const CH: f32 = 16.0;

/// The default grid of the layout's work area in a `width`×`height` window.
fn grid_in(layout: &tasty_bay_layout::BayLayout, width: f32, height: f32) -> (usize, usize) {
    let area = crate::adapters::ui::chrome::bay::work_area(
        PhysicalPx(width),
        PhysicalPx(height),
        layout,
        crate::adapters::ui::titlebar::top_inset(1.0),
        crate::adapters::ui::status_bar_bottom_inset(1.0),
        1.0,
    );
    (
        (area.width.value() / CW).floor() as usize,
        (area.height.value() / CH).floor() as usize,
    )
}

/// One frame's layout and default grid step (`settle_frame_grid`) in a `width`×`height` window,
/// with its geometry effects applied to the engine. Returns the default grids it published.
fn frame(
    state: &mut crate::state::RequestContext,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    size: (f32, f32),
    resized: bool,
) -> Vec<(usize, usize)> {
    let settings = crate::settings::Settings::default();
    state.settle_frame_grid(&settings, resized, |layout| grid_in(layout, size.0, size.1));
    let mut published = Vec::new();
    for intent in state.take_pending_intents() {
        if let crate::intent::Intent::Frame(effect @ FrameEffect::Geometry(geometry)) = &intent.body
        {
            if let crate::app::frame::frame_effect::GeometryEffect::DefaultGrid { cols, rows } =
                geometry
            {
                published.push((*cols, *rows));
            }
            effect.apply(&mut session.borrow_mut(), None, &intent.origin);
        }
    }
    published
}

#[test]
fn a_surface_resized_by_recovery_regrids_new_terminals() {
    let (mut state, mut session) = crate::state::tests::test_state();
    #[cfg(unix)]
    {
        session.runtime.settings.general.shell = "/bin/sh".into();
    }
    // Preparing a creation reads the journal binding's runtime epoch.
    session.journal_binding = Some(crate::runtime::journaling::journal_product::EngineBinding {
        journal_id: "journal".into(),
        stream: "slot".into(),
        incarnation: 1,
        runtime_epoch: 1,
        published_cut: Some(1),
        revision: Some(1),
    });
    let large = (1280.0, 720.0);
    let small = (800.0, 600.0);
    // The window's first size is published like any new size.
    frame(&mut state, &mut session, large, true);
    let old = (session.runtime.default_cols, session.runtime.default_rows);
    assert_eq!(old, grid_in(&state.bay_layout, large.0, large.1));

    // A resize during the recreation interval published the old size. A frame after the surface
    // recovered at the small size has no layout change and no scale change: only the surface's
    // new size is a reason.
    assert!(frame(&mut state, &mut session, small, false).is_empty());
    assert_eq!(
        (session.runtime.default_cols, session.runtime.default_rows),
        old
    );
    let new = grid_in(&state.bay_layout, small.0, small.1);
    assert_ne!(new, old);
    assert_eq!(frame(&mut state, &mut session, small, true), vec![new]);
    assert_eq!(
        (session.runtime.default_cols, session.runtime.default_rows),
        new
    );

    // A terminal created through the journal is launched at the new grid.
    let request = super::Request::base(&session, "terminal", &serde_json::json!({}), None)
        .expect("a terminal creation");
    let shell = request
        .input
        .as_ref()
        .and_then(|input| input.shell.as_ref())
        .expect("a shell recipe");
    assert_eq!((shell.cols, shell.rows), new);

    // So is a standalone PTY.
    use crate::adapters::ipc::handler::terminals::pty;
    let (mut core, _home) = pty::tests::core();
    let mut engine = session.borrow_mut();
    let spawned = pty::handle_spawn(
        &mut core,
        &mut engine,
        &crate::ipc::caller::CallerContext::local(),
        serde_json::json!(1),
        &serde_json::json!({}),
    )
    .result
    .expect("a spawned pty");
    let pty_id = spawned["pty_id"].as_u64().expect("pty id") as u32;
    let dimensions = engine
        .runtime
        .terminals
        .get(pty_id)
        .expect("the pty's terminal")
        .dimensions();
    assert_eq!(dimensions, new);
    let killed = pty::handle_kill(
        &mut engine,
        serde_json::json!(2),
        &serde_json::json!({ "id": pty_id }),
    );
    assert!(killed.error.is_none(), "{:?}", killed.error);
}
