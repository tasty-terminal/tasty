use super::*;
use crate::app::attach::attach_client::projection::build_mirror_workspace;
use crate::model::Workspace;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use tasty_remote::client_session::MirrorStructureIds;

struct Fixture {
    navigation: crate::state::navigation::SelectionScratch,
    structure_ids: MirrorStructureIds,
    ids: crate::runtime::journaling::id_reservations::ReservedIds,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            navigation: Default::default(),
            structure_ids: Default::default(),
            ids: crate::app::attach::attach_client::tests::test_ids(),
        }
    }
}

impl Fixture {
    fn rebuild(&mut self, tree: Value) -> Workspace {
        let map = (1..=30).map(|id| (id, id + 100)).collect();
        build_mirror_workspace(
            &mut self.structure_ids,
            &mut self.navigation,
            90,
            "mirror",
            &tree,
            &self.ids,
            &map,
            &HashSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            &mut HashMap::new(),
        )
        .expect("mirror fixture")
    }
}

fn tab(id: u32, surface: u32, active: bool) -> Value {
    serde_json::json!({
        "id": id, "name": "leaf", "active": active, "focused_surface": surface,
        "layout": {"type": "Leaf", "id": surface, "kind": "empty"}
    })
}

fn pane(id: u32, tabs: Vec<Value>) -> Value {
    serde_json::json!({"id": id, "tabs": tabs})
}

#[test]
fn removed_local_pane_uses_next_sibling_and_mapping_drops_deleted_ids() {
    let mut f = Fixture::default();
    let before = f.rebuild(serde_json::json!({"focused_pane": 10, "panes": [
        pane(10, vec![tab(100, 1, true)]),
        pane(20, vec![tab(200, 2, true)]),
        pane(30, vec![tab(300, 3, true)])
    ]}));
    assert!(set_focus_to_surface(&mut f.navigation, &before, 102));
    let a_id = f.structure_ids.panes[&10];
    let c_id = f.structure_ids.panes[&30];
    let after = f.rebuild(serde_json::json!({"focused_pane": 10, "panes": [
        pane(10, vec![tab(100, 1, true)]),
        pane(30, vec![tab(300, 3, true)])
    ]}));
    assert_eq!(f.navigation.pane_id(&after), Some(c_id));
    assert_eq!(f.structure_ids.panes[&10], a_id);
    assert_eq!(f.structure_ids.panes.len(), 2);
    assert_eq!(f.structure_ids.remote_tabs.len(), 2);
    assert!(!f.structure_ids.panes.contains_key(&20));
    assert!(!f.structure_ids.remote_tabs.contains_key(&200));
    // Reusing a remote ID after deletion must not reuse stale local identity.
    let replacement = f.rebuild(serde_json::json!({"focused_pane": 20, "panes": [
        pane(20, vec![tab(200, 2, true)])
    ]}));
    assert_eq!(f.structure_ids.panes.len(), 1);
    assert_eq!(f.structure_ids.remote_tabs.len(), 1);
    assert_eq!(
        f.navigation.pane_id(&replacement),
        Some(f.structure_ids.panes[&20])
    );
}

#[test]
fn removed_tab_and_surface_prefer_surviving_neighbours_over_wire_defaults() {
    let mut f = Fixture::default();
    let before = f.rebuild(
        serde_json::json!({"focused_pane": 10, "panes": [pane(10, vec![
            tab(100, 1, true), tab(200, 2, false), tab(300, 3, false)
        ])]}),
    );
    set_focus_to_surface(&mut f.navigation, &before, 102);
    let after = f.rebuild(
        serde_json::json!({"focused_pane": 10, "panes": [pane(10, vec![
            tab(100, 1, true), tab(300, 3, false)
        ])]}),
    );
    let p = after.pane_layout().first_pane().unwrap();
    assert_eq!(
        f.navigation.tab_id(p),
        Some(f.structure_ids.remote_tabs[&300])
    );
    assert_eq!(f.structure_ids.remote_tabs.len(), 2);
    let split_tab = |first, second, focused| {
        serde_json::json!({
            "id": 300, "name": "split", "active": true, "focused_surface": focused,
            "layout": {"type": "Split", "direction": "horizontal", "ratio": 0.5,
                "focus_second": false,
                "first": {"type": "Leaf", "id": first, "kind": "empty"},
                "second": {"type": "Leaf", "id": second, "kind": "empty"}}
        })
    };
    let split = f.rebuild(
        serde_json::json!({"focused_pane": 10, "panes": [pane(10, vec![
            split_tab(3, 4, 4)
        ])]}),
    );
    let t = &split.pane_layout().first_pane().unwrap().tabs[0];
    assert_eq!(
        f.navigation.surface_id(t),
        Some(103),
        "live local leaf wins over wire"
    );
    let deleted = f.rebuild(
        serde_json::json!({"focused_pane": 10, "panes": [pane(10, vec![
            split_tab(4, 5, 5)
        ])]}),
    );
    let t = &deleted.pane_layout().first_pane().unwrap().tabs[0];
    assert_eq!(
        f.navigation.surface_id(t),
        Some(104),
        "the next surviving leaf wins over the wire default"
    );
}

#[test]
fn moving_the_selected_leaf_to_another_tab_keeps_focus_at_the_source() {
    let mut f = Fixture::default();
    let split = |left, right| {
        serde_json::json!({
            "type":"Split", "direction":"horizontal", "ratio":0.5, "focus_second":false,
            "first":{"type":"Leaf","id":left,"kind":"empty"},
            "second":{"type":"Leaf","id":right,"kind":"empty"}
        })
    };
    let mut source = tab(100, 1, true);
    source["layout"] = split(1, 2);
    let before = f.rebuild(
        serde_json::json!({"focused_pane":10,"panes":[pane(10,vec![source,tab(200,3,false)])]}),
    );
    assert!(set_focus_to_surface(&mut f.navigation, &before, 101));
    let mut dest = tab(200, 1, true);
    dest["layout"] = split(3, 1);
    let after = f.rebuild(
        serde_json::json!({"focused_pane":10,"panes":[pane(10,vec![tab(100,2,false),dest])]}),
    );
    let pane = after.pane_layout().first_pane().unwrap();
    assert_eq!(f.navigation.tab_index(pane), 0);
    assert_eq!(f.navigation.surface_id(&pane.tabs[0]), Some(102));
}
