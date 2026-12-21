use crate::core::host_event::PendingHostEvent;
use crate::model::{BinaryTree, Pane, SplitDirection, Workspace};

const WORKSPACE: u32 = 9_000;
const PANE: u32 = 9_001;
const TAB: u32 = 9_002;

/// pane 분할 하나와 그 첫 pane의 tab 안 surface 분할 하나를 가진 mirror workspace.
fn mirror(pane_ratio: f32, surface_ratio: f32) -> Workspace {
    let mut workspace =
        Workspace::new_with_terminal_marker(WORKSPACE, "mirror".into(), PANE, TAB, 9_003);
    workspace.mirror = true;
    let layout = workspace.pane_layout_mut();
    assert!(
        layout
            .split_pane_in_place(
                PANE,
                SplitDirection::Vertical,
                Pane::new_with_terminal_marker(9_004, 9_005, 9_006),
            )
            .is_none()
    );
    *layout.split_parts_mut().unwrap().1 = pane_ratio;
    let tab = &mut layout.find_pane_mut(PANE).unwrap().tabs[0];
    assert!(tab.split_surface_by_id(9_003, SplitDirection::Horizontal, 9_007));
    *tab.layout_opt
        .as_mut()
        .unwrap()
        .split_parts_mut()
        .unwrap()
        .1 = surface_ratio;
    workspace
}

fn session() -> crate::runtime::engine::engine_session::EngineSession {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let events = vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: 1,
            name: "workspace".into(),
            category: 0,
            index: 0,
            pane: 1,
        },
        E::TabCreated {
            id: 1,
            pane: 1,
            index: 0,
            name: "terminal".into(),
            surface: SurfaceSpec {
                id: 1,
                kind: "terminal".into(),
                data: None,
            },
        },
    ];
    crate::state::tests::test_state_from_model(crate::state::tests::test_model(events)).1
}

fn ratio_events(
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) -> Vec<(u32, bool, Vec<bool>, f32)> {
    std::mem::take(&mut engine.runtime.pending_host_events)
        .into_iter()
        .filter_map(|event| match event {
            PendingHostEvent::SplitRatioChanged {
                owner_id,
                in_tab,
                path,
                ratio,
            } => Some((owner_id, in_tab, path, ratio)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_mirror_replacement_queues_no_ratio_change_even_when_the_ratios_differ() {
    let mut session = session();
    let mut engine = session.borrow_mut();
    engine.push_mirror_workspace(mirror(0.5, 0.5));
    ratio_events(&mut engine);

    // pane 분할과 surface 분할의 비율이 모두 바뀐 트리로 교체해도 쌓지 않는다.
    assert!(engine.replace_mirror_workspace(mirror(0.25, 0.75)).is_ok());
    assert_eq!(ratio_events(&mut engine), []);
}
