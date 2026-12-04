//! A layout node owns a list of popup values. A host popup owns the same kind of
//! list for its children. Paint order can change without moving either owner.
//!
//! This module is the only door to those lists. A popup value becomes live here: `PopupLists::insert`
//! issues its close ticket and attaches it in the same step. Moving (`bind`, `refresh`) and removal
//! (`remove`) stay private to this module, and the rest of the popup module reaches them through
//! the `PopupManager` methods below. The source guard `popup_lists_have_one_door` keeps it so.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::{Index, IndexMut};
use std::rc::Rc;
use std::sync::Arc;

use super::close_ticket::PopupLifetimes;
use super::{
    CloseTicket, PopupId, PopupInstanceId, PopupInstances, PopupManager, PopupScope, PopupState,
};
use tasty_model::NodeKey;

type List = HashMap<NodeKey, Entry>;

struct Entry {
    popup: PopupState,
    children: List,
}

/// Shared read-only projection of the layout node for drawing and close records.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(super) struct LayoutOwner {
    pub(super) key: Option<NodeKey>,
    pub(super) scope: PopupScope,
}

impl LayoutOwner {
    pub(super) fn detached(scope: PopupScope) -> Rc<Self> {
        Rc::new(Self { key: None, scope })
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Address {
    // An unresolved scope waits for the normal orphan check. View-local dialogs
    // also use this list when they operate without a main layout tree.
    layout: Rc<LayoutOwner>,
    path: Vec<NodeKey>,
}

#[derive(Default)]
pub(super) struct PopupLists {
    layouts: HashMap<Rc<LayoutOwner>, List>,
    addresses: HashMap<PopupInstanceId, Address>,
    order: Vec<PopupInstanceId>,
    layout: Option<(NodeKey, Arc<tasty_core::TreeIndex>)>,
}

impl PopupLists {
    fn list(&self, address: &Address) -> &List {
        let mut list = &self.layouts[&address.layout];
        for ancestor in &address.path[..address.path.len() - 1] {
            list = &list[ancestor].children;
        }
        list
    }

    fn list_mut(&mut self, address: &Address) -> &mut List {
        let mut list = self.layouts.entry(address.layout.clone()).or_default();
        for ancestor in &address.path[..address.path.len() - 1] {
            list = &mut list
                .get_mut(ancestor)
                .expect("live popup ancestor")
                .children;
        }
        list
    }

    fn remove_entry(&mut self, address: &Address) -> Entry {
        let list = self.list_mut(address);
        let entry = list
            .remove(address.path.last().expect("popup key"))
            .expect("popup in its owner list");
        if list.is_empty() && address.path.len() == 1 {
            self.layouts.remove(&address.layout);
        }
        entry
    }

    fn layout_key(&self, scope: &PopupScope) -> Option<NodeKey> {
        self.layout
            .as_ref()
            .and_then(|(window, index)| super::route::layout_owner_key(*window, index, scope))
    }

    fn layout_owner(&self, scope: &PopupScope) -> Rc<LayoutOwner> {
        let owner = LayoutOwner {
            key: self.layout_key(scope),
            scope: scope.clone(),
        };
        self.layouts
            .get_key_value(&owner)
            .map_or_else(|| Rc::new(owner), |(root, _)| Rc::clone(root))
    }

    fn refresh(&mut self, window: NodeKey, core: &tasty_core::CoreState) {
        let index = core.tree_snapshot();
        if self
            .layout
            .as_ref()
            .is_some_and(|(old_window, old)| *old_window == window && Arc::ptr_eq(old, &index))
        {
            return;
        }
        self.layout = Some((window, index));
        let roots: Vec<_> = self
            .order
            .iter()
            .copied()
            .filter(|id| self.addresses[id].path.len() == 1)
            .collect();
        for id in roots {
            let layout = self.addresses[&id].layout.clone();
            // A live owner keeps its list even when another node now represents the same
            // domain id. Only a vanished owner is resolved again.
            if layout
                .key
                .is_some_and(|key| self.layout_holds(key, &layout.scope))
            {
                continue;
            }
            self.bind(id, None, &layout.scope);
        }
    }

    fn layout_holds(&self, key: NodeKey, scope: &PopupScope) -> bool {
        self.layout.as_ref().is_some_and(|(window, index)| {
            super::route::layout_owner_holds(*window, index, key, scope)
        })
    }

    /// The single place where a popup value becomes live: it receives its close ticket and
    /// joins the owner list of `scope`.
    fn insert(
        &mut self,
        mut popup: PopupState,
        scope: &PopupScope,
        lifetimes: &Rc<RefCell<PopupLifetimes>>,
    ) -> PopupInstanceId {
        debug_assert!(popup.ticket.is_none(), "a popup value becomes live once");
        popup.ticket = Some(CloseTicket::open(lifetimes, popup.instance));
        let id = popup.instance;
        let key = popup.node_key().expect("live popup ticket");
        let address = Address {
            layout: self.layout_owner(scope),
            path: vec![key],
        };
        popup.layout = address.layout.clone();
        self.list_mut(&address).insert(
            key,
            Entry {
                popup,
                children: List::new(),
            },
        );
        self.addresses.insert(id, address);
        self.order.push(id);
        id
    }

    fn bind(&mut self, id: PopupInstanceId, parent: Option<PopupInstanceId>, scope: &PopupScope) {
        let old = &self.addresses[&id];
        let key = *old.path.last().expect("live popup key");
        let dest = if let Some(parent) = parent {
            let mut address = self.addresses[&parent].clone();
            if address.path.contains(&key) {
                return;
            }
            address.path.push(key);
            address
        } else {
            Address {
                layout: self.layout_owner(scope),
                path: vec![key],
            }
        };
        if *old != dest {
            let old = old.clone();
            let mut entry = self.remove_entry(&old);
            self.update_paths(id, &mut entry, &dest);
            self.list_mut(&dest).insert(key, entry);
        }
        let popup = &mut self
            .list_mut(&dest)
            .get_mut(&key)
            .expect("bound popup")
            .popup;
        if let Some(ticket) = &mut popup.ticket {
            ticket.reason = if parent.is_some() {
                super::PopupCloseReason::ParentClosed
            } else {
                super::PopupCloseReason::TargetGone
            };
        }
    }

    fn update_paths(&mut self, id: PopupInstanceId, entry: &mut Entry, dest: &Address) {
        entry.popup.layout = dest.layout.clone();
        self.addresses.insert(id, dest.clone());
        for (&child_key, child) in &mut entry.children {
            let mut path = dest.clone();
            path.path.push(child_key);
            self.update_paths(child.popup.instance, child, &path);
        }
    }

    pub(super) fn contains_ancestor(&self, id: PopupInstanceId, ancestor: PopupInstanceId) -> bool {
        let key = self.addresses[&ancestor]
            .path
            .last()
            .expect("ancestor popup key");
        self.addresses[&id].path.contains(key)
    }

    pub(super) fn parent_key(&self, id: PopupInstanceId) -> Option<NodeKey> {
        self.addresses.get(&id)?.path.iter().rev().nth(1).copied()
    }

    pub(super) fn children_in_order(&self, id: PopupInstanceId) -> Vec<PopupInstanceId> {
        let address = &self.addresses[&id];
        let key = address.path.last().expect("live popup key");
        if self.list(address)[key].children.is_empty() {
            return Vec::new();
        }
        self.order
            .iter()
            .copied()
            .filter(|child| self.parent_key(*child) == Some(*key))
            .collect()
    }

    fn remove(&mut self, id: PopupInstanceId) -> PopupState {
        let index = self.position(id).expect("live popup in paint order");
        self.order.remove(index);
        let address = self.addresses.remove(&id).expect("live popup address");
        let entry = self.remove_entry(&address);
        debug_assert!(entry.children.is_empty());
        entry.popup
    }

    pub(super) fn raise(&mut self, index: usize) {
        let id = self.order.remove(index);
        self.order.push(id);
    }

    pub(super) fn get(&self, id: PopupInstanceId) -> Option<&PopupState> {
        let addr = self.addresses.get(&id)?;
        Some(&self.list(addr)[addr.path.last()?].popup)
    }

    pub(super) fn get_mut(&mut self, id: PopupInstanceId) -> Option<&mut PopupState> {
        let addr = self.addresses.get(&id)?;
        let mut list = self.layouts.get_mut(&addr.layout)?;
        for ancestor in &addr.path[..addr.path.len() - 1] {
            list = &mut list.get_mut(ancestor)?.children;
        }
        Some(&mut list.get_mut(addr.path.last()?)?.popup)
    }

    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &PopupState> + ExactSizeIterator {
        self.order
            .iter()
            .map(|id| self.get(*id).expect("live popup in paint order"))
    }

    pub(super) fn iter_mut(
        &mut self,
    ) -> impl DoubleEndedIterator<Item = &mut PopupState> + ExactSizeIterator {
        fn collect<'a>(
            list: &'a mut List,
            slots: &mut HashMap<PopupInstanceId, &'a mut PopupState>,
        ) {
            for entry in list.values_mut() {
                slots.insert(entry.popup.instance, &mut entry.popup);
                collect(&mut entry.children, slots);
            }
        }
        let mut slots = HashMap::with_capacity(self.order.len());
        for list in self.layouts.values_mut() {
            collect(list, &mut slots);
        }
        self.order
            .iter()
            .map(move |id| slots.remove(id).expect("live popup in paint order"))
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.order.len()
    }

    pub(super) fn position(&self, id: PopupInstanceId) -> Option<usize> {
        self.order.iter().position(|item| *item == id)
    }
}

impl Index<usize> for PopupLists {
    type Output = PopupState;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(self.order[index])
            .expect("live popup in paint order")
    }
}

impl IndexMut<usize> for PopupLists {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        self.get_mut(self.order[index])
            .expect("live popup in paint order")
    }
}

impl PopupManager {
    pub(crate) fn refresh_layout(
        &mut self,
        window: tasty_model::NodeKey,
        core: &tasty_core::CoreState,
    ) {
        self.popups.refresh(window, core);
    }

    pub(crate) fn move_layout_scope(&mut self, id: PopupInstanceId, scope: PopupScope) {
        if self.popups.get(id).is_some() {
            let parent = self
                .popups
                .parent_key(id)
                .and_then(|key| self.lifetimes.borrow().instances.get(&key).copied());
            self.popups.bind(id, parent, &scope);
        }
    }

    /// Attaches a live popup under its host parent, or under the layout node of `scope`.
    pub(super) fn place(
        &mut self,
        id: PopupInstanceId,
        parent: Option<PopupInstanceId>,
        scope: &PopupScope,
    ) {
        self.popups.bind(id, parent, scope);
    }

    /// Detaches a closed popup from its owner list. Its children must already be detached.
    pub(super) fn detach(&mut self, id: PopupInstanceId) -> PopupState {
        self.popups.remove(id)
    }

    /// Opens a test popup value as given, keeping its instance id.
    #[cfg(test)]
    pub(super) fn attach_open(&mut self, popup: PopupState) -> PopupInstanceId {
        let scope = popup.scope().clone();
        self.popups.insert(popup, &scope, &self.lifetimes)
    }

    pub(super) fn slot_for_open(&self, id: PopupId, scope: &PopupScope) -> Option<usize> {
        self.popups.iter().position(|p| {
            p.id == id
                && match p.instances {
                    PopupInstances::Single => true,
                    PopupInstances::PerScopeTarget | PopupInstances::Queue => p.scope() == scope,
                    PopupInstances::Multi => false,
                }
        })
    }

    /// 인스턴스 정책에 따라 열 항목을 골라 맨 앞으로 연다. 선언이 등록되지 않았으면 `None`이다.
    pub(super) fn open_slot(&mut self, id: PopupId, scope: PopupScope) -> Option<&mut PopupState> {
        let existing = self.slot_for_open(id, &scope);
        let iid = if let Some(at) = existing {
            let iid = self.popups[at].instance;
            self.move_layout_scope(iid, scope);
            self.popups.raise(at);
            iid
        } else {
            let mut popup = if let Some(template) = self.registered.remove(id) {
                template
            } else {
                let mut copy = self.topmost_of(id)?.fresh_copy();
                copy.reset_closed();
                copy.request_center = false;
                copy.request_top = false;
                copy
            };
            popup.instance = PopupInstanceId::next();
            popup.open = true;
            self.popups.insert(popup, &scope, &self.lifetimes)
        };
        let popup = self.popups.get_mut(iid)?;
        popup.z_seq = if popup.arrange.takes_focus {
            tasty_host_plugin::next_popup_z_seq()
        } else {
            0
        };
        Some(popup)
    }
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
