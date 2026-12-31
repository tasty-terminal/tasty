use super::*;
use crate::adapters::ui::input::key_level::BindingSite;
use crate::adapters::ui::surface::{child_graph::ChildView, workflow_graph::drawer_tests};
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::RequestContext;
use tasty_core::{DomainEvent as E, SurfaceSpec};
use winit::keyboard::{KeyCode, PhysicalKey};

pub(crate) fn graph_scene(child: bool, focused: bool) -> (RequestContext, EngineSession, u32) {
    let id = 1;
    let surface: Box<dyn tasty_model::Surface> = if child {
        Box::new(tasty_model::ChildGraphSurface {
            id,
            base: None,
            full_tree: None,
        })
    } else {
        Box::new(tasty_model::WorkflowGraphSurface::new(id))
    };
    let model = crate::state::tests::test_model(vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id,
            name: "Graph".into(),
            category: 0,
            index: 0,
            pane: id,
        },
        E::TabCreated {
            id,
            pane: id,
            index: 0,
            name: "Graph".into(),
            surface: SurfaceSpec {
                id,
                kind: surface.kind().into(),
                data: None,
            },
        },
    ]);
    let (mut state, mut session) = crate::state::tests::test_state_from_model(model);
    session.install_surface_object(id, surface);
    let view = drawer_tests::answer_view(focused);
    if child {
        state
            .child_graph_views
            .insert(id, ChildView::with_workflow(view));
    } else {
        *state.workflow_graph_views.get_or_init(id) = view;
    }
    state.normalize_focus(&session.read());
    (state, session, id)
}

#[test]
fn graph_answer_takes_ctrl_w_before_close_active_only_while_typing() {
    for child in [false, true] {
        for focused in [false, true] {
            let (state, session, sid) = graph_scene(child, focused);
            let read = session.read();
            assert!(focused_surface_takes_egui(&state, &read));
            let key = KeyEventValue {
                logical: &Key::Character("w".into()),
                physical: PhysicalKey::Code(KeyCode::KeyW),
                pressed: true,
                mods: ModifiersState::CONTROL,
            };
            let press = settle_key(&state, &read, &key, false, true);
            assert!(press.bindings.host.at(KeyLevel::Tab).has("close_active"));
            let receiver = path_receiver(press.decision).unwrap();
            if focused {
                assert_eq!(receiver, KeyReceiver::EguiSurface(sid));
                assert!(press.bindings.sites.is_empty());
            } else {
                assert!(matches!(receiver, KeyReceiver::Shortcut { .. }));
                assert_eq!(press.bindings.sites, [BindingSite::Level(KeyLevel::Tab)]);
            }
        }
    }
}
