//! A displayed session publishes a structural command from its owned window observations.
use super::close_history_tests::{boot, public, request};
use crate::app::engine_registry::EngineRegistry;
use crate::app::journal::window_inputs::JournalWindowInput;

#[test]
fn journal_publishes_an_empty_tab_while_the_window_thread_waits() {
    let (session, mut journal) = boot();
    let view = crate::state::MainViewState::new(
        &session.read(),
        std::sync::Arc::new(std::sync::Mutex::new(
            tasty_presets::PresetStore::load_default(),
        )),
    );
    let old_surface = view.focused_surface_id(&session.core_state).unwrap();
    let pane = session
        .core_state
        .find_pane_for_surface(old_surface)
        .unwrap();
    let before = session.core_state.local_workspaces()[0].all_surface_ids();
    let engine = session.id;
    let window = winit::window::WindowId::from(1);
    let mut registry = EngineRegistry::default();
    assert!(registry.insert_pending(session).is_ok());
    registry.attach_window(window, engine, view.window_focus.clone());

    let inputs = [JournalWindowInput {
        attachment: registry.attached_window(window).unwrap(),
        navigation: view.navigation.clone(),
        geometry: super::split_floor::SplitGeometry {
            terminal_rect: crate::model::PhysicalRect {
                x: crate::model::PhysicalPx(0.),
                y: crate::model::PhysicalPx(0.),
                width: crate::model::PhysicalPx(800.),
                height: crate::model::PhysicalPx(600.),
            },
            tab_bar_height: view.tab_bar_height,
            scale: 1.,
        },
    }];
    let roots = &mut registry.sessions;
    let created = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                journal.poll_sessions(roots, &inputs, None).unwrap();
                let created = public(
                    &mut journal,
                    roots.get_mut(engine).unwrap(),
                    request(
                        "tab.create",
                        serde_json::json!({"pane_id":pane, "type":"empty"}),
                        27,
                    ),
                )["surface_id"]
                    .as_u64()
                    .unwrap() as u32;
                journal.poll_sessions(roots, &inputs, None).unwrap();
                assert!(
                    journal.completion_views[&engine]
                        .selected_surfaces
                        .values()
                        .any(|id| *id == created)
                );
                assert!(journal.split_geometries.contains_key(&engine));
                created
            })
            .join()
            .unwrap()
    });
    // The same window and engine observe a durable reply without having pumped window events.
    let displayed = registry.window_engine(window).unwrap();
    let after = displayed.core.local_workspaces()[0].all_surface_ids();
    assert_eq!(after.len(), before.len() + 1);
    assert!(!before.contains(&created));
    assert!(after.contains(&created));
    assert_eq!(view.focused_surface_id(displayed.core), Some(old_surface));
    let focus = view.window_focus.clone();
    assert_eq!(registry.park(window, view), Some(engine));
    registry.attach_window(window, engine, focus);
    journal
        .poll_sessions(&mut registry.sessions, &inputs, None)
        .unwrap();
    assert!(!journal.completion_views.contains_key(&engine));
    assert!(!journal.split_geometries.contains_key(&engine));
}
