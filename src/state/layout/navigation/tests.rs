use super::*;
use crate::model::SplitDirection;
use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec, SurfaceSpec};

fn fixture_events(ids: Vec<u32>, extra: Vec<E>) -> Vec<E> {
    let mut events = vec![E::CategoryCreated {
        id: 0,
        name: "normal".into(),
        index: 0,
    }];
    for (index, id) in ids.into_iter().enumerate() {
        events.push(E::WorkspaceCreated {
            id,
            name: format!("workspace {id}"),
            category: 0,
            index,
            pane: id * 10,
        });
        events.push(tab(id * 100, id * 10, 0, id * 1000));
    }
    events.extend(extra);
    events
}
#[cfg(feature = "gui")]
fn state_fixture(
    ids: Vec<u32>,
    extra: Vec<E>,
) -> (
    crate::state::RequestContext,
    crate::runtime::engine::engine_session::EngineSession,
) {
    crate::state::tests::test_state_from_model(crate::state::tests::test_model(fixture_events(
        ids, extra,
    )))
}
#[cfg(feature = "gui")]
fn fixture(ids: Vec<u32>, extra: Vec<E>) -> crate::runtime::engine::engine_session::EngineSession {
    state_fixture(ids, extra).1
}

/// One owner's tree: a session built from the fixture events, changed afterwards only by
/// incremental projection of further events, as the product changes a committed tree.
pub(super) struct Tree {
    session: crate::runtime::engine::engine_session::EngineSession,
    model: tasty_core::JournalModel,
}

impl Tree {
    pub(super) fn new(ids: Vec<u32>, extra: Vec<E>) -> Self {
        let model = crate::state::tests::test_model(fixture_events(ids, extra));
        let session = crate::state::tests::test_state_from_model(model.clone()).1;
        Self { session, model }
    }

    pub(super) fn apply(&mut self, events: Vec<E>) {
        let revision = self.model.applied.revision.unwrap_or(0);
        let batch = tasty_core::DomainBatch {
            batch_id: self.model.applied.batch.unwrap_or(0) + 1,
            events: events
                .into_iter()
                .enumerate()
                .map(|(index, event)| tasty_core::RecordedEvent {
                    revision: revision + index as u64 + 1,
                    event,
                })
                .collect(),
        };
        let mut retired = Vec::new();
        tasty_core::projection::apply(
            &mut self.session.core_state,
            &self.model,
            &batch,
            &mut retired,
        )
        .expect("incremental projection");
        tasty_core::evolve(&mut self.model, &batch).expect("evolve");
    }

    pub(super) fn core(&self) -> &crate::core::CoreState {
        &self.session.core_state
    }
}
/// A tree holding one prepared workspace as a mirror, so a test keeps its own ids and layout.
pub(super) fn hold(mut workspace: Workspace) -> crate::core::CoreState {
    workspace.mirror = true;
    let mut core = crate::core::CoreState::new_base();
    core.push_mirror_workspace(workspace);
    core
}

/// Set the default-focus hint on the split node `id` of `layout`, as a stored choice would.
fn hint(layout: &crate::model::SurfaceLayout, id: NodeKey, focus_second: bool) {
    layout.for_each_split(&mut |node| {
        if node.id() == id {
            node.hint().write_selection(Some(focus_second));
        }
    });
}

pub(super) fn tab(id: u32, pane: u32, index: usize, surface: u32) -> E {
    E::TabCreated {
        id,
        pane,
        index,
        name: "tab".into(),
        surface: SurfaceSpec {
            id: surface,
            kind: "empty".into(),
            data: None,
        },
    }
}
pub(super) fn split(target: u32, id: u32) -> E {
    E::SurfaceSplit {
        target,
        surface: SurfaceSpec {
            id,
            kind: "empty".into(),
            data: None,
        },
        split: SplitSpec {
            direction: SplitDirection::Horizontal,
            ratio: Ratio::from_f32(0.5),
            placement: Placement::After,
        },
    }
}

/// The hint the owner reports for the split `id` while visiting it in `layout`.
fn split_focus_second(
    owner: &dyn crate::model::StructurePresentation,
    layout: &crate::model::SurfaceLayout,
    id: crate::model::NodeKey,
) -> bool {
    let mut hint = None;
    layout.for_each_split(&mut |node| {
        if node.id() == id {
            hint = Some(owner.split_focus_second(node));
        }
    });
    hint.expect("split node in layout")
}

#[test]
fn two_owners_keep_independent_live_ids_through_reorder_and_creation() {
    let mut tree_a = Tree::new(vec![1, 2, 3], vec![]);
    let mut tree_b = Tree::new(vec![1, 2, 3], vec![]);
    let mut a = NavigationState::default();
    let mut b = NavigationState::default();
    a.reconcile(&tree_a.core().workspaces());
    b.reconcile(&tree_b.core().workspaces());
    b.select_workspace(&tree_b.core().workspaces(), 3);
    let reorder = || {
        vec![
            E::WorkspaceCreated {
                id: 4,
                name: "workspace 4".into(),
                category: 0,
                index: 0,
                pane: 40,
            },
            tab(400, 40, 0, 4000),
            E::WorkspaceMoved {
                id: 1,
                category: 0,
                index: 3,
            },
        ]
    };
    tree_a.apply(reorder());
    tree_b.apply(reorder());
    a.reconcile(&tree_a.core().workspaces());
    b.reconcile(&tree_b.core().workspaces());
    assert_eq!(a.workspace_id(&tree_a.core().workspaces()), Some(1));
    assert_eq!(b.workspace_id(&tree_b.core().workspaces()), Some(3));
    assert_eq!(a.workspace_index(&tree_a.core().workspaces()), 3);
    assert_eq!(b.workspace_index(&tree_b.core().workspaces()), 2);
}

#[test]
fn deleting_an_earlier_tab_preserves_id_and_deleting_selection_uses_next_slot() {
    let extra = vec![
        tab(101, 10, 1, 1001),
        tab(102, 10, 2, 1002),
        tab(103, 10, 3, 1003),
    ];
    let mut tree = Tree::new(vec![1], extra);
    let mut nav = NavigationState::default();
    nav.select_tab(
        &tree.core().workspaces(),
        tree.core().find_pane_by_id(10).unwrap(),
        102,
    );
    nav.reconcile(&tree.core().workspaces());
    tree.apply(vec![E::TabClosed { id: 100 }]);
    nav.reconcile(&tree.core().workspaces());
    let pane = tree.core().find_pane_by_id(10).unwrap();
    assert_eq!(nav.tab_id(pane), Some(102));
    assert_eq!(nav.tab_index(pane), 1);
    tree.apply(vec![E::TabClosed { id: 102 }]);
    nav.reconcile(&tree.core().workspaces());
    assert_eq!(
        nav.tab_id(tree.core().find_pane_by_id(10).unwrap()),
        Some(103)
    );
}

#[test]
fn split_does_not_select_new_surface_and_closed_selection_falls_back() {
    let mut tree = Tree::new(vec![1], vec![]);
    let mut nav = NavigationState::default();
    nav.reconcile(&tree.core().workspaces());
    tree.apply(vec![split(1000, 1001)]);
    nav.reconcile(&tree.core().workspaces());
    let tab = &tree.core().find_pane_by_id(10).unwrap().tabs[0];
    assert_eq!(nav.surface_id(tab), Some(1000));
    assert!(nav.select_surface(&tree.core().workspaces(), tab, 1001));
    tree.apply(vec![E::SurfaceClosed { id: 1001 }]);
    nav.reconcile(&tree.core().workspaces());
    assert_eq!(
        nav.surface_id(&tree.core().find_pane_by_id(10).unwrap().tabs[0]),
        Some(1000)
    );
}

#[test]
fn parked_navigation_reconciles_only_disappeared_selections() {
    let mut tree = Tree::new(vec![1, 2, 3], vec![]);
    let mut nav = NavigationState::default();
    nav.select_workspace(&tree.core().workspaces(), 2);
    nav.reconcile(&tree.core().workspaces());
    for (closed, selected) in [(1, Some(2)), (2, Some(3)), (3, None)] {
        tree.apply(vec![E::WorkspaceClosed { id: closed }]);
        nav.reconcile(&tree.core().workspaces());
        assert_eq!(nav.workspace_id(&tree.core().workspaces()), selected);
    }
}

#[test]
fn pane_focus_is_independent_from_model_and_invalid_ids_are_rejected() {
    let mut ws = Workspace::new_with_terminal_marker(1, "workspace".into(), 10, 100, 1000);
    ws.pane_layout_mut().split_pane_in_place(
        10,
        SplitDirection::Horizontal,
        Pane::new_with_terminal_marker(11, 101, 1001),
    );
    let mut core = hold(ws);
    let mut nav = NavigationState::default();
    let ws = core.workspace_at(0).unwrap();
    assert_eq!(nav.pane_id(ws), Some(10));
    assert!(nav.select_pane(&core.workspaces(), ws, 11));
    assert!(!nav.select_pane(&core.workspaces(), ws, 999));
    assert_eq!(nav.pane_id(ws), Some(11));
    assert!(
        core.mirror_workspace_mut(1)
            .unwrap()
            .pane_layout_mut()
            .close_pane(11)
    );
    assert_eq!(nav.pane_id(core.workspace_at(0).unwrap()), Some(10));
}

#[test]
fn all_tab_removal_positions_preserve_the_legacy_neighbour_policy_by_id() {
    for (selected, removed, expected) in [
        (101, 100, 101),
        (101, 102, 101),
        (101, 101, 102),
        (102, 102, 101),
    ] {
        let extra = vec![tab(101, 10, 1, 1001), tab(102, 10, 2, 1002)];
        let mut tree = Tree::new(vec![1], extra);
        let mut nav = NavigationState::default();
        nav.select_tab(
            &tree.core().workspaces(),
            tree.core().find_pane_by_id(10).unwrap(),
            selected,
        );
        nav.reconcile(&tree.core().workspaces());
        tree.apply(vec![E::TabClosed { id: removed }]);
        nav.reconcile(&tree.core().workspaces());
        assert_eq!(
            nav.tab_id(tree.core().find_pane_by_id(10).unwrap()),
            Some(expected)
        );
    }
}

#[test]
fn moving_a_surface_repairs_the_source_and_replaces_the_selected_destination() {
    let mut tree = Tree::new(vec![1, 2], vec![split(1000, 1001), split(2000, 2001)]);
    let mut nav = NavigationState::default();
    nav.reconcile(&tree.core().workspaces());
    nav.select_surface(
        &tree.core().workspaces(),
        &tree.core().find_pane_by_id(20).unwrap().tabs[0],
        2001,
    );
    tree.apply(vec![
        E::SurfaceMoved {
            id: 1000,
            target: 2001,
            split: SplitSpec {
                direction: SplitDirection::Horizontal,
                ratio: Ratio::from_f32(0.5),
                placement: Placement::After,
            },
        },
        E::SurfaceClosed { id: 2001 },
    ]);
    nav.remap_surface_selection(&tree.core().workspaces(), 2001, 1000);
    nav.reconcile(&tree.core().workspaces());
    assert_eq!(
        nav.surface_id(&tree.core().find_pane_by_id(10).unwrap().tabs[0]),
        Some(1001)
    );
    assert_eq!(
        nav.surface_id(&tree.core().find_pane_by_id(20).unwrap().tabs[0]),
        Some(1000)
    );
}
#[test]
fn snapshot_deleting_multiple_predecessors_uses_the_next_surviving_id() {
    let mut selection = ChildSelection::default();
    selection.select(3, vec![1, 2, 3, 4, 5]);
    assert_eq!(selection.resolve(&[2, 4, 5]), Some(4));
    assert_eq!(selection.resolve(&[1, 2]), Some(2));
    assert_eq!(selection.resolve(&[6, 7]), Some(6));
}

#[test]
fn tab_navigation_reports_no_change_and_missing_targets_without_mutating_structure() {
    let mut ws = Workspace::new_with_terminal_marker(9, "workspace".into(), 1, 10, 100);
    let pane = ws.pane_layout_mut().find_pane_mut(1).unwrap();
    pane.add_terminal_marker_tab(11, 101);
    pane.add_terminal_marker_tab(12, 102);
    let core = hold(ws);
    let workspaces = core.workspaces();
    let pane = core
        .workspace_at(0)
        .unwrap()
        .pane_layout()
        .find_pane(1)
        .unwrap();
    let mut nav = NavigationState::default();
    assert_eq!(
        nav.goto_tab(&workspaces, pane, 0),
        crate::model::TabSwitch::AlreadyActive
    );
    assert_eq!(
        nav.goto_tab(&workspaces, pane, 2),
        crate::model::TabSwitch::Switched
    );
    assert_eq!(
        nav.goto_tab(&workspaces, pane, 2),
        crate::model::TabSwitch::AlreadyActive
    );
    assert_eq!(
        nav.goto_tab(&workspaces, pane, 9),
        crate::model::TabSwitch::OutOfRange { tabs: 3 }
    );
    assert_eq!(nav.tab_id(pane), Some(12));
    assert_eq!(
        pane.tabs.iter().map(|t| t.id).collect::<Vec<_>>(),
        [10, 11, 12]
    );
}

#[test]
fn legacy_split_hints_follow_node_identity_through_extract_and_resplit() {
    let mut workspaces = [Workspace::new_with_terminal_marker(
        1,
        "workspace".into(),
        10,
        100,
        1000,
    )];
    let tab = &mut workspaces[0]
        .pane_layout_mut()
        .find_pane_mut(10)
        .unwrap()
        .tabs[0];
    tab.split_surface_by_id_generic(
        1000,
        SplitDirection::Horizontal,
        crate::model::SurfaceDescriptor::new(1001, "empty"),
    );
    let root = tab.layout().split_node().expect("split").id();
    tab.split_surface_by_id_generic(
        1001,
        SplitDirection::Vertical,
        crate::model::SurfaceDescriptor::new(1002, "empty"),
    );
    let nav = NavigationState::default();
    hint(tab.layout(), root, false);
    let mut before = Vec::new();
    tab.layout().split_node_ids(&mut before);
    let child = *before.iter().find(|id| **id != root).unwrap();
    hint(tab.layout(), child, false);
    let (layout, moved) = tab.take_layout().extract_surface(1001);
    tab.put_layout(layout);
    tab.split_surface_by_id_generic(1000, SplitDirection::Vertical, moved.unwrap());
    let mut after = Vec::new();
    tab.layout().split_node_ids(&mut after);
    assert!(after.contains(&root));
    assert!(!after.contains(&child));
    let replacement = *after.iter().find(|id| **id != root).unwrap();
    assert_ne!(replacement, child);
    assert!(!split_focus_second(&nav, tab.layout(), root));
    assert!(
        split_focus_second(&nav, tab.layout(), replacement),
        "new split retains the legacy true hint"
    );
    let tree = workspaces[0].pane_layout().first_pane().unwrap().tabs[0]
        .layout()
        .to_tree_json_full(&nav);
    assert_eq!(tree["focus_second"], false);
    assert_eq!(tree["first"]["focus_second"], true);
}

#[cfg(feature = "gui")]
#[test]
fn category_user_intents_preserve_dirty_scheduling_and_agent_isolation() {
    use crate::intent::UiIntent;
    let (mut state, mut engine_session) = state_fixture(
        vec![1],
        vec![E::CategoryCreated {
            id: 2,
            name: "work".into(),
            index: 1,
        }],
    );
    let mut engine = engine_session.borrow_mut();
    let category = 2;
    let mut apply = |intent: UiIntent| {
        engine.persistence.dirty.clear();
        crate::intent::popup::handle(&mut state, &mut engine, &intent.from_user_menu("test"));
        assert!(engine.persistence.dirty.is_dirty());
    };
    apply(UiIntent::SetCategoryCollapsed {
        id: category,
        collapsed: true,
    });
    assert!(state.navigation.collapsed_categories.contains(&category));
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::ToggleCategoryCollapsed { id: category }.from_user_menu("test"),
    );
    assert!(!state.navigation.collapsed_categories.contains(&category));
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::ToggleAllCategoriesCollapsed.from_user_menu("test"),
    );
    assert!(
        engine
            .categories()
            .iter()
            .all(|c| state.navigation.collapsed_categories.contains(&c.id))
    );
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::ToggleAllCategoriesCollapsed.from_agent_cli(),
    );
    assert!(
        engine
            .categories()
            .iter()
            .all(|c| state.navigation.collapsed_categories.contains(&c.id))
    );
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::ToggleAllCategoriesCollapsed.from_user_menu("test"),
    );
    assert!(state.navigation.collapsed_categories.is_empty());
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::SetCategoryCollapsed {
            id: 0,
            collapsed: true,
        }
        .from_user_menu("test"),
    );
    assert!(state.navigation.collapsed_categories.contains(&0));
    crate::intent::popup::handle(
        &mut state,
        &mut engine,
        &UiIntent::SetCategoryCollapsed {
            id: u32::MAX,
            collapsed: true,
        }
        .from_user_menu("test"),
    );
    assert!(!state.navigation.collapsed_categories.contains(&u32::MAX));
}

#[test]
fn retired_split_metadata_is_reclaimed_by_the_current_projection() {
    let mut tree = Tree::new(vec![1], vec![split(1000, 1001)]);
    let mut ids = Vec::new();
    tree.core().find_pane_by_id(10).unwrap().tabs[0]
        .layout()
        .split_node_ids(&mut ids);
    assert_eq!(ids.len(), 1);
    let mut nav = NavigationState::default();
    hint(
        tree.core().find_pane_by_id(10).unwrap().tabs[0].layout(),
        ids[0],
        false,
    );
    let hinted = |tree: &Tree| SelectionScratch::load(&tree.core().workspaces()).split_hint_count();
    assert_eq!(hinted(&tree), 1);
    tree.apply(vec![E::SurfaceClosed { id: 1001 }]);
    nav.reconcile(&tree.core().workspaces());
    assert_eq!(hinted(&tree), 0);
}

#[cfg(feature = "gui")]
#[test]
fn removed_category_presentation_is_reclaimed() {
    let (mut state, before) = state_fixture(
        vec![1],
        vec![E::CategoryCreated {
            id: 2,
            name: "services".into(),
            index: 1,
        }],
    );
    state.navigation.collapsed_categories_mut().insert(2);
    state
        .tab_bar_scroll
        .insert(u32::MAX, crate::model::LogicalPx(12.0));
    assert!(before.core_state.categories().iter().any(|c| c.id == 2));
    let after = fixture(vec![1], vec![]);
    state.reconcile_presentation(&after.core_state);
    assert!(!state.navigation.collapsed_categories.contains(&2));
    assert!(!state.tab_bar_scroll.contains_key(&u32::MAX));
}

#[test]
fn closing_multiple_split_leaves_prefers_the_next_survivor_then_previous() {
    for (selected, removed, expected) in [
        (1001, vec![1001, 1002], 1003),
        (1003, vec![1002, 1003], 1001),
        (1002, vec![1000, 1003], 1002),
    ] {
        let mut tree = Tree::new(
            vec![1],
            vec![split(1000, 1001), split(1001, 1002), split(1002, 1003)],
        );
        let mut nav = NavigationState::default();
        let tab = &tree.core().find_pane_by_id(10).unwrap().tabs[0];
        nav.select_surface(&tree.core().workspaces(), tab, selected);
        tree.apply(
            removed
                .into_iter()
                .map(|id| E::SurfaceClosed { id })
                .collect(),
        );
        let tab = &tree.core().find_pane_by_id(10).unwrap().tabs[0];
        assert_eq!(nav.surface_id(tab), Some(expected));
        nav.reconcile(&tree.core().workspaces());
        assert_eq!(nav.surface_id(tab), Some(expected));
    }
}

#[test]
fn closing_a_container_enters_the_first_descendant_even_with_history() {
    for level in 0..3 {
        let mut tree = Tree::new(
            vec![1, 2, 3],
            vec![
                E::PaneSplit {
                    target: 30,
                    pane: 31,
                    split: SplitSpec {
                        direction: SplitDirection::Horizontal,
                        ratio: Ratio::from_f32(0.5),
                        placement: Placement::After,
                    },
                },
                tab(310, 31, 0, 3100),
                tab(311, 31, 1, 3110),
                split(3100, 3101),
                tab(301, 30, 1, 3010),
                split(3000, 3001),
                split(3010, 3011),
            ],
        );
        let mut nav = NavigationState::default();
        let core = tree.core();
        nav.reconcile(&core.workspaces());
        let ws = core.workspace_at(2).unwrap();
        let pane = core.find_pane_by_id(30).unwrap();
        let next = core.find_pane_by_id(31).unwrap();
        nav.select_pane(&core.workspaces(), ws, if level == 0 { 31 } else { 30 });
        nav.select_tab(&core.workspaces(), pane, if level == 2 { 300 } else { 301 });
        nav.select_tab(&core.workspaces(), next, 311);
        for (tab, id) in [
            (&pane.tabs[0], 3001),
            (&pane.tabs[1], 3011),
            (&next.tabs[0], 3101),
        ] {
            nav.select_surface(&core.workspaces(), tab, id);
        }
        nav.select_workspace(&core.workspaces(), if level == 0 { 2 } else { 3 });
        tree.apply(vec![match level {
            0 => E::WorkspaceClosed { id: 2 },
            1 => E::PaneClosed { id: 30 },
            _ => E::TabClosed { id: 300 },
        }]);
        let core = tree.core();
        nav.reconcile(&core.workspaces());
        assert_eq!(nav.workspace_id(&core.workspaces()), Some(3));
        let ws = core.workspaces().iter().find(|ws| ws.id == 3).unwrap();
        let pane = core.find_pane_by_id(nav.pane_id(ws).unwrap()).unwrap();
        assert_eq!(nav.tab_index(pane), 0);
        assert_eq!(
            nav.surface_id(&pane.tabs[0]),
            Some([3000, 3100, 3010][level])
        );
    }
}
