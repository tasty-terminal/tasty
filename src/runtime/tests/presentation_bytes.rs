//! 선택을 담아 내보내는 세 모양(저장 View, 되돌리기 선택, attach 트리)의 바이트를 기점에서 찍은 값으로
//! 고정한다. 명령 열과 선택 조작은 아래 함수가 정한다.

use std::collections::HashMap;

use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec, SurfaceSpec};
use tasty_model::SplitDirection;

use crate::model::{StructurePresentation, StructurePresentationSnapshot};
use crate::runtime::engine::engine_access::ObservedPresentation;
use crate::runtime::journaling::journal_product::EngineBinding;
use crate::runtime::journaling::journal_product::view_record::StoredView;

fn tab(id: u32, pane: u32, index: usize, surface: u32) -> E {
    E::TabCreated {
        id,
        pane,
        index,
        name: format!("tab {id}"),
        surface: SurfaceSpec {
            id: surface,
            kind: "empty".into(),
            data: None,
        },
    }
}

fn split(target: u32, id: u32, direction: SplitDirection) -> E {
    E::SurfaceSplit {
        target,
        surface: SurfaceSpec {
            id,
            kind: "empty".into(),
            data: None,
        },
        split: SplitSpec {
            direction,
            ratio: Ratio::from_f32(0.5),
            placement: Placement::After,
        },
    }
}

fn events() -> Vec<E> {
    let mut events = vec![E::CategoryCreated {
        id: 0,
        name: "normal".into(),
        index: 0,
    }];
    for (index, id) in [1u32, 2, 3].into_iter().enumerate() {
        events.push(E::WorkspaceCreated {
            id,
            name: format!("workspace {id}"),
            category: 0,
            index,
            pane: id * 10,
        });
        events.push(tab(id * 100, id * 10, 0, id * 1000));
    }
    events.extend([
        tab(201, 20, 1, 2010),
        tab(202, 20, 2, 2020),
        split(2010, 2011, SplitDirection::Horizontal),
        split(2011, 2012, SplitDirection::Vertical),
        E::PaneSplit {
            target: 20,
            pane: 21,
            split: SplitSpec {
                direction: SplitDirection::Vertical,
                ratio: Ratio::from_f32(0.25),
                placement: Placement::After,
            },
        },
        tab(210, 21, 0, 2100),
        split(2100, 2101, SplitDirection::Horizontal),
    ]);
    events
}

fn find_tab(core: &crate::core::CoreState, id: u32) -> &crate::model::Tab {
    let pane = core.find_pane_for_tab(id).expect("tab pane");
    core.find_pane_by_id(pane)
        .and_then(|pane| pane.tabs.iter().find(|tab| tab.id == id))
        .expect("tab")
}

fn split_ids(core: &crate::core::CoreState, tab: u32) -> Vec<crate::model::NodeKey> {
    let mut ids = Vec::new();
    find_tab(core, tab).layout().split_node_ids(&mut ids);
    ids
}

fn binding() -> EngineBinding {
    EngineBinding {
        journal_id: "journal-presentation-bytes".into(),
        stream: "engine-1".into(),
        incarnation: 1,
        runtime_epoch: 3,
        published_cut: Some(1),
        revision: Some(20),
    }
}

struct Pinned {
    stored_view: String,
    undo_presentation: String,
    attach_trees: Vec<String>,
    attach_after_live_change: Vec<String>,
}

fn attach_trees(
    core: &crate::core::CoreState,
    presentation: &dyn StructurePresentation,
) -> Vec<String> {
    core.workspaces()
        .iter()
        .map(|ws| ws.to_attach_tree_json(presentation).to_string())
        .collect()
}

fn run() -> Pinned {
    let (mut state, session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events()));
    let core = &session.core_state;
    let navigation = &mut state.navigation;
    navigation.select_workspace(&core.workspaces(), 2);
    let pane = core.find_pane_by_id(20).expect("pane 20");
    navigation.select_tab(&core.workspaces(), pane, 201);
    let tab = find_tab(core, 201);
    navigation.select_surface(&core.workspaces(), tab, 2011);
    let workspace = core.workspaces().iter().find(|ws| ws.id == 2).unwrap();
    navigation.select_pane(&core.workspaces(), workspace, 21);
    let first_split = split_ids(core, 201)[0];
    navigation.apply_snapshot(
        &core.workspaces(),
        &StructurePresentationSnapshot {
            split_hints: HashMap::from([(first_split, false)]),
            ..Default::default()
        },
    );

    let view = StoredView::capture(binding(), core, Some(2), &*navigation);
    let stored_view = String::from_utf8(serde_json::to_vec(&view).expect("view")).unwrap();
    let selection = view.selection();
    let undo = tasty_core::UndoPresentation {
        focused_panes: selection.focused_panes.clone(),
        selected_tabs: selection.active_tabs.clone(),
        selected_surfaces: selection.selected_surfaces.clone(),
    };
    let undo_presentation = serde_json::to_string(&undo).expect("undo presentation");

    let live = attach_trees(core, &*navigation);
    let snapshot =
        StructurePresentationSnapshot::capture(core.workspaces(), core.categories(), &*navigation);
    let titles = HashMap::new();
    let attach = attach_trees(core, &ObservedPresentation::new(&snapshot, &titles));
    assert_eq!(attach, live, "the captured copy serializes like its source");

    let second_tab_split = split_ids(core, 210)[0];
    navigation.apply_snapshot(
        &core.workspaces(),
        &StructurePresentationSnapshot {
            split_hints: HashMap::from([(second_tab_split, false)]),
            ..Default::default()
        },
    );
    assert_ne!(
        attach_trees(core, &*navigation),
        live,
        "the live hint changed after the copy was taken"
    );
    let attach_after_live_change =
        attach_trees(core, &ObservedPresentation::new(&snapshot, &titles));
    Pinned {
        stored_view,
        undo_presentation,
        attach_trees: attach,
        attach_after_live_change,
    }
}

const BASE_STORED_VIEW: &str = r#"{"version":1,"binding":{"journal_id":"journal-presentation-bytes","stream":"engine-1","incarnation":1,"runtime_epoch":3,"published_cut":1,"revision":20},"selection":{"active_workspace":2,"focused_panes":{"1":10,"2":21,"3":30},"active_tabs":{"10":100,"20":201,"21":210,"30":300},"selected_surfaces":{"100":1000,"200":2000,"201":2011,"202":2020,"210":2100,"300":3000},"collapsed_categories":[]},"sequence":0}"#;
const BASE_UNDO_PRESENTATION: &str = r#"{"focused_panes":{"1":10,"2":21,"3":30},"selected_tabs":{"10":100,"20":201,"21":210,"30":300},"selected_surfaces":{"100":1000,"200":2000,"201":2011,"202":2020,"210":2100,"300":3000}}"#;
const BASE_ATTACH_TREES: [&str; 3] = [
    r#"{"focused_pane":10,"id":1,"name":"workspace 1","pane_layout":{"id":10,"tabs":[{"active":true,"focused_surface":1000,"id":100,"layout":{"id":1000,"kind":"empty","type":"Leaf"},"name":"tab 100"}],"type":"Leaf"},"panes":[{"id":10,"tabs":[{"active":true,"focused_surface":1000,"id":100,"layout":{"id":1000,"kind":"empty","type":"Leaf"},"name":"tab 100"}]}]}"#,
    r#"{"focused_pane":21,"id":2,"name":"workspace 2","pane_layout":{"direction":"vertical","first":{"id":20,"tabs":[{"active":false,"focused_surface":2000,"id":200,"layout":{"id":2000,"kind":"empty","type":"Leaf"},"name":"tab 200"},{"active":true,"focused_surface":2011,"id":201,"layout":{"direction":"horizontal","first":{"id":2010,"kind":"empty","type":"Leaf"},"focus_second":false,"ratio":0.5,"second":{"direction":"vertical","first":{"id":2011,"kind":"empty","type":"Leaf"},"focus_second":true,"ratio":0.5,"second":{"id":2012,"kind":"empty","type":"Leaf"},"type":"Split"},"type":"Split"},"name":"tab 201"},{"active":false,"focused_surface":2020,"id":202,"layout":{"id":2020,"kind":"empty","type":"Leaf"},"name":"tab 202"}],"type":"Leaf"},"ratio":0.25,"second":{"id":21,"tabs":[{"active":true,"focused_surface":2100,"id":210,"layout":{"direction":"horizontal","first":{"id":2100,"kind":"empty","type":"Leaf"},"focus_second":true,"ratio":0.5,"second":{"id":2101,"kind":"empty","type":"Leaf"},"type":"Split"},"name":"tab 210"}],"type":"Leaf"},"type":"Split"},"panes":[{"id":20,"tabs":[{"active":false,"focused_surface":2000,"id":200,"layout":{"id":2000,"kind":"empty","type":"Leaf"},"name":"tab 200"},{"active":true,"focused_surface":2011,"id":201,"layout":{"direction":"horizontal","first":{"id":2010,"kind":"empty","type":"Leaf"},"focus_second":false,"ratio":0.5,"second":{"direction":"vertical","first":{"id":2011,"kind":"empty","type":"Leaf"},"focus_second":true,"ratio":0.5,"second":{"id":2012,"kind":"empty","type":"Leaf"},"type":"Split"},"type":"Split"},"name":"tab 201"},{"active":false,"focused_surface":2020,"id":202,"layout":{"id":2020,"kind":"empty","type":"Leaf"},"name":"tab 202"}]},{"id":21,"tabs":[{"active":true,"focused_surface":2100,"id":210,"layout":{"direction":"horizontal","first":{"id":2100,"kind":"empty","type":"Leaf"},"focus_second":true,"ratio":0.5,"second":{"id":2101,"kind":"empty","type":"Leaf"},"type":"Split"},"name":"tab 210"}]}]}"#,
    r#"{"focused_pane":30,"id":3,"name":"workspace 3","pane_layout":{"id":30,"tabs":[{"active":true,"focused_surface":3000,"id":300,"layout":{"id":3000,"kind":"empty","type":"Leaf"},"name":"tab 300"}],"type":"Leaf"},"panes":[{"id":30,"tabs":[{"active":true,"focused_surface":3000,"id":300,"layout":{"id":3000,"kind":"empty","type":"Leaf"},"name":"tab 300"}]}]}"#,
];

#[test]
fn stored_view_undo_presentation_and_attach_tree_bytes_match_the_base() {
    let pinned = run();
    assert_eq!(
        (
            pinned.stored_view.as_str(),
            pinned.undo_presentation.as_str(),
            &pinned.attach_trees,
        ),
        (
            BASE_STORED_VIEW,
            BASE_UNDO_PRESENTATION,
            &BASE_ATTACH_TREES.map(str::to_string).to_vec(),
        )
    );
    assert_eq!(
        pinned.attach_after_live_change, BASE_ATTACH_TREES,
        "attach serialization reads the copy, not the live hint"
    );
}
