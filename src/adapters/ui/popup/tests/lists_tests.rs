//! Compare both live indices against a fresh walk of the owning lists.
#[cfg(feature = "gui")]
#[path = "../ownership_walk.rs"]
mod ownership_walk;

use super::*;
use crate::adapters::ui::popup::{PopupCloseReason, PopupManager, key_input::focus::PopupNode};
use crate::intent::OpenRequest;
use std::collections::HashSet;

fn check_tree(manager: &PopupManager) {
    fn walk(list: &List, address: &mut Address, seen: &mut HashMap<PopupInstanceId, Address>) {
        for (&key, entry) in list {
            address.path.push(key);
            if let Some(host) = entry.host() {
                assert_eq!(host.node_key(), Some(key));
                assert!(Rc::ptr_eq(&host.layout, &address.layout));
                assert!(seen.insert(host.instance, address.clone()).is_none());
            }
            walk(&entry.children, address, seen);
            address.path.pop();
        }
    }
    let lists = &manager.popups;
    let mut seen = HashMap::new();
    for (owner, list) in &lists.layouts {
        assert!(!list.is_empty());
        // A live owner keeps its node; a resolved one takes the current representative.
        assert!(
            owner.key == lists.layout_key(&owner.scope)
                || owner
                    .key
                    .is_some_and(|key| lists.layout_holds(key, &owner.scope))
        );
        walk(
            list,
            &mut Address {
                layout: owner.clone(),
                path: Vec::new(),
            },
            &mut seen,
        );
    }
    assert!(seen == lists.addresses);
    assert_eq!(lists.order.len(), seen.len());
    assert_eq!(
        lists.order.iter().collect::<HashSet<_>>(),
        seen.keys().collect()
    );
    let tickets = manager.lifetimes.borrow();
    assert_eq!(tickets.instances.len(), seen.len());
    for (id, address) in seen {
        assert_eq!(
            tickets.instances.get(address.path.last().unwrap()),
            Some(&id)
        );
    }
}

#[test]
fn mixed_opens_moves_and_closes_keep_each_instance_in_one_owner() {
    let mut manager = PopupManager::new();
    let names = ["first", "second", "third", "fourth", "fifth"];
    for name in names {
        manager.register(PopupState::new(
            name,
            name,
            egui::vec2(64.0, 48.0),
            PopupScope::Window,
        ));
    }
    let mut seed = 0x5c74u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 12) as usize
    };
    for _ in 0..512 {
        let name = names[next() % names.len()];
        let scope = PopupScope::Surface((next() % 3) as u32);
        let parent = manager
            .topmost_of(names[next() % names.len()])
            .map(|p| p.instance);
        match next() % 4 {
            0 => manager.close(name),
            1 => {
                if let Some(id) = parent {
                    manager.move_layout_scope(id, scope);
                }
            }
            2 => {
                let mut request = OpenRequest::new(name, scope);
                request.parent = parent.map(PopupNode::Host);
                manager.open_request(&request, false);
            }
            _ => {
                manager.open(name, scope);
            }
        }
        check_tree(&manager);
        manager.take_closed_queue();
    }
}

#[test]
fn moving_a_subtree_moves_its_scope_and_rejects_a_cycle_without_consuming_the_request() {
    let mut mgr = PopupManager::new();
    for name in ["outer", "inner"] {
        mgr.register(PopupState::new(
            name,
            name,
            egui::vec2(64.0, 48.0),
            PopupScope::Window,
        ));
    }
    let outer = mgr.open("outer", PopupScope::Window).unwrap();
    let mut open = OpenRequest::new("inner", PopupScope::Window);
    open.parent = Some(PopupNode::Host(outer));
    let inner = mgr.open_request(&open, true).unwrap();
    let keys: Vec<_> = mgr.popups.iter().map(PopupState::node_key).collect();
    mgr.move_layout_scope(outer, PopupScope::Pane(20));
    assert_eq!(mgr.instance(inner).unwrap().scope(), &PopupScope::Pane(20));
    let mut cycle = OpenRequest::new("outer", PopupScope::Window)
        .with_payload(crate::adapters::ui::popup::PopupPayload::ExplorerConflict { surface_id: 7 });
    cycle.parent = Some(PopupNode::Host(inner));
    assert_eq!(mgr.open_request(&cycle, true), None);
    assert!(cycle.payload.peek(|p| matches!(
        p,
        crate::adapters::ui::popup::PopupPayload::ExplorerConflict { surface_id: 7 }
    )));
    assert_eq!(
        mgr.popups
            .iter()
            .map(PopupState::node_key)
            .collect::<Vec<_>>(),
        keys
    );
    check_tree(&mgr);
    mgr.close_instance(outer, PopupCloseReason::Command);
    let records = mgr.take_closed_queue();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].reason, PopupCloseReason::Command);
    assert_eq!(records[1].reason, PopupCloseReason::ParentClosed);
    assert!(records.iter().all(|c| c.scope == PopupScope::Pane(20)));
    check_tree(&mgr);
}

#[cfg(feature = "gui")]
#[test]
fn a_layout_scope_can_return_before_its_deferred_close() {
    let (mut state, session) = crate::state::tests::two_pane_fixture();
    let mgr = &mut state.popups;
    let window = state.window_key.get();
    mgr.refresh_layout(window, &session.core_state);
    let scope = PopupScope::Tab(102);
    mgr.register(PopupState::new(
        "hidden_tab",
        "tab",
        egui::vec2(64.0, 48.0),
        scope.clone(),
    ));
    let id = mgr.open("hidden_tab", scope.clone()).unwrap();
    let owner = mgr.instance(id).unwrap().layout.clone();
    assert_eq!(
        owner.key,
        Some(session.core_state.node_of_tab(102).unwrap().key())
    );
    let empty = tasty_core::CoreState::new_base();
    mgr.refresh_layout(window, &empty);
    assert!(mgr.instance(id).unwrap().layout.key.is_none());
    assert!(mgr.take_closed_queue().is_empty());
    check_tree(mgr);
    mgr.refresh_layout(window, &session.core_state);
    assert_eq!(mgr.instance(id).unwrap().layout, owner);
    check_tree(mgr);
    mgr.refresh_layout(window, &empty);
    mgr.close_scope_orphans();
    check_tree(mgr);
    let closed = mgr.take_closed_queue();
    assert_eq!(closed.len(), 1);
    assert_eq!(
        (closed[0].instance, &closed[0].scope, closed[0].reason),
        (id, &scope, PopupCloseReason::TargetGone)
    );
}

#[test]
fn removing_a_remote_row_rebinds_a_shared_pane_id_and_keeps_the_picker_until_the_last_row_goes() {
    let mut core = tasty_core::CoreState::new_base();
    for id in [31, 32] {
        core.push_mirror_workspace(tasty_model::Workspace::new_remote_row(
            id,
            format!("row{id}"),
            crate::model::RemoteBinding {
                profile: "p".into(),
                remote_workspace: id,
            },
        ));
    }
    let window = tasty_model::OwnedNodeKey::allocate();
    let mut mgr = PopupManager::new();
    mgr.refresh_layout(window.get(), &core);
    let scope = PopupScope::Pane(0);
    mgr.register(PopupState::new(
        "picker",
        "picker",
        egui::vec2(64.0, 48.0),
        scope.clone(),
    ));
    let id = mgr.open("picker", scope).unwrap();
    let original_key = mgr.instance(id).unwrap().node_key();
    let first = core.node_of_pane(0).unwrap().key();
    core.remove_mirror_workspace(31).unwrap();
    mgr.refresh_layout(window.get(), &core);
    let second = core.node_of_pane(0).unwrap().key();
    assert_ne!(first, second);
    mgr.close_scope_orphans();
    assert!(mgr.take_closed_queue().is_empty());
    let popup = mgr.instance(id).unwrap();
    assert_eq!(popup.layout.key, Some(second));
    assert_eq!(popup.node_key(), original_key);
    check_tree(&mgr);
    core.remove_mirror_workspace(32).unwrap();
    mgr.refresh_layout(window.get(), &core);
    assert!(mgr.take_closed_queue().is_empty());
    mgr.close_scope_orphans();
    assert_eq!(
        mgr.take_closed_queue()[0].reason,
        PopupCloseReason::TargetGone
    );
    check_tree(&mgr);
}

fn two_rows_sharing_pane_zero() -> tasty_core::CoreState {
    let mut core = tasty_core::CoreState::new_base();
    for id in [31, 32] {
        core.push_mirror_workspace(tasty_model::Workspace::new_remote_row(
            id,
            format!("row{id}"),
            crate::model::RemoteBinding {
                profile: "p".into(),
                remote_workspace: id,
            },
        ));
    }
    core
}

fn open_parent_and_child(
    mgr: &mut PopupManager,
    scope: &PopupScope,
) -> (PopupInstanceId, PopupInstanceId) {
    for name in ["outer", "inner"] {
        mgr.register(PopupState::new(
            name,
            name,
            egui::vec2(64.0, 48.0),
            scope.clone(),
        ));
    }
    let outer = mgr.open("outer", scope.clone()).unwrap();
    let mut open = OpenRequest::new("inner", scope.clone());
    open.parent = Some(PopupNode::Host(outer));
    let inner = mgr.open_request(&open, true).unwrap();
    (outer, inner)
}

/// 화면 순서만 바뀌어 같은 도메인 id의 대표가 다른 노드가 되어도, 소유 노드가 살아 있으면 팝업과 자식은
/// 그 노드의 목록에 남는다. 소유 노드가 실제로 지워질 때만 남은 대표로 옮긴다.
#[test]
fn reordering_rows_keeps_a_live_owner_and_removing_it_moves_to_the_remaining_row() {
    let mut core = two_rows_sharing_pane_zero();
    let window = tasty_model::OwnedNodeKey::allocate();
    let mut mgr = PopupManager::new();
    mgr.refresh_layout(window.get(), &core);
    let scope = PopupScope::Pane(0);
    let (outer, inner) = open_parent_and_child(&mut mgr, &scope);
    let first = core.node_of_pane(0).unwrap().key();
    assert_eq!(mgr.instance(outer).unwrap().layout.key, Some(first));

    assert!(core.apply_workspace_display_order(vec![32, 31]));
    mgr.refresh_layout(window.get(), &core);
    let second = core.node_of_pane(0).unwrap().key();
    assert_ne!(first, second, "the representative pane moved to row 32");
    for id in [outer, inner] {
        assert_eq!(mgr.instance(id).unwrap().layout.key, Some(first));
    }
    assert_eq!(
        mgr.parent_of(mgr.instance(inner).unwrap()),
        Some(PopupNode::Host(outer))
    );
    mgr.close_scope_orphans();
    assert!(mgr.take_closed_queue().is_empty());
    check_tree(&mgr);

    core.remove_mirror_workspace(31).unwrap();
    mgr.refresh_layout(window.get(), &core);
    for id in [outer, inner] {
        assert_eq!(mgr.instance(id).unwrap().layout.key, Some(second));
    }
    mgr.close_scope_orphans();
    assert!(mgr.take_closed_queue().is_empty());
    check_tree(&mgr);
}

/// 범위가 사라지면 레이아웃 노드에 직접 붙은 팝업만 `TargetGone`이고 host 자식은 `ParentClosed`다.
/// 자식이 부모보다 먼저 그리기 순서에 있어도 같고, 닫힘 기록은 부모 다음 자식이다.
#[test]
fn a_vanished_scope_closes_the_direct_popup_first_whatever_the_paint_order() {
    for child_paints_first in [false, true] {
        let core = two_rows_sharing_pane_zero();
        let window = tasty_model::OwnedNodeKey::allocate();
        let mut mgr = PopupManager::new();
        mgr.refresh_layout(window.get(), &core);
        let (outer, inner) = open_parent_and_child(&mut mgr, &PopupScope::Pane(0));
        if child_paints_first {
            let at = mgr.popups.position(outer).unwrap();
            mgr.popups.raise(at);
        }
        let order: Vec<_> = mgr.popups.iter().map(|p| p.instance).collect();
        let expected_order = if child_paints_first {
            vec![inner, outer]
        } else {
            vec![outer, inner]
        };
        assert_eq!(order, expected_order);

        mgr.refresh_layout(window.get(), &tasty_core::CoreState::new_base());
        mgr.close_scope_orphans();
        let closed: Vec<_> = mgr
            .take_closed_queue()
            .into_iter()
            .map(|c| (c.instance, c.reason))
            .collect();
        assert_eq!(
            closed,
            vec![
                (outer, PopupCloseReason::TargetGone),
                (inner, PopupCloseReason::ParentClosed),
            ],
            "child_paints_first={child_paints_first}"
        );
        check_tree(&mgr);
    }
}

/// Popups without keys keep the order they were mounted in, whenever their declarations arrive.
/// A popup that takes keys keeps its own rank.
#[test]
fn quiet_popups_rank_by_mount_order_when_declarations_arrive_out_of_order() {
    use crate::adapters::ui::popup::{PopupEscape, PopupInputPolicy, PopupKeyboard};
    let mut popups = PopupManager::new();
    for id in 1..=3 {
        popups.mount_plugin_for_test(id, crate::model::popup_kind::PopupScope::Window);
    }
    let declared = |keyboard| PopupInputPolicy {
        keyboard,
        escape: PopupEscape::Ignore,
        close_outside: false,
    };
    let rank = |popups: &PopupManager, id| popups.plugin_scope_and_rank(id).unwrap().1;
    let keyed = rank(&popups, 2);
    popups.init_plugin_policy(3, declared(PopupKeyboard::None));
    popups.init_plugin_policy(2, declared(PopupKeyboard::Text));
    popups.init_plugin_policy(1, declared(PopupKeyboard::None));
    assert!(
        rank(&popups, 1) < rank(&popups, 3),
        "mounted first, drawn below"
    );
    assert_eq!(rank(&popups, 2), keyed);
    assert!(rank(&popups, 3) < keyed);
}
