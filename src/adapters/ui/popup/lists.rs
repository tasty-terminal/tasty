//! A layout node owns a list of popup values. A host popup owns the same kind of
//! list for its children. Paint order can change without moving either owner.
//!
//! This module is the only door to those lists. A popup value becomes live here: `PopupLists::insert`
//! issues its close ticket and attaches it in the same step. Moving (`bind`, `refresh`) and removal
//! (`remove`) stay private to this module, and the rest of the popup module reaches them through
//! the `PopupManager` methods below. The source guard `popup_lists_have_one_door` keeps it so.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ops::{Index, IndexMut};
use std::rc::Rc;
use std::sync::Arc;

use super::close_ticket::PopupLifetimes;
use super::key_input::focus::PopupNode;
use super::{
    CloseTicket, PopupId, PopupInstanceId, PopupInstances, PopupManager, PopupScope, PopupState,
};
use tasty_model::{NodeKey, OwnedNodeKey};

type List = HashMap<NodeKey, Entry>;

/// Ranks of popups that take focus start above this value. A plugin popup declared without keys is
/// ranked at or below it, so it stays under every other popup; host popups declared without keys
/// share rank 0 below those.
const QUIET_RANK_MAX: u64 = 1 << 32;

struct Entry {
    content: Content,
    children: List,
}

enum Content {
    Host(Box<PopupState>),
    Plugin(PluginPopup),
}

struct PluginPopup {
    id: u64,
    key: OwnedNodeKey,
    rank: u64,
    /// The rank this popup takes if it is declared without keys. It is taken at mount, so the
    /// order the declarations arrive in does not matter.
    quiet_rank: u64,
    expanded: bool,
    scope_visible: bool,
    placed_in: Option<u64>,
    policy: Option<PopupInputPolicy>,
}

#[derive(Clone, Copy)]
pub(crate) struct PopupInputPolicy {
    pub(crate) keyboard: super::PopupKeyboard,
    pub(crate) escape: super::PopupEscape,
    pub(crate) close_outside: bool,
}

impl PopupInputPolicy {
    /// Same rule as a host popup's `Arrange::takes_focus`: a popup declared without keys never
    /// becomes the focus node.
    pub(crate) fn takes_focus(self) -> bool {
        self.keyboard != super::PopupKeyboard::None
    }
}

impl From<&super::PopupDecl> for PopupInputPolicy {
    fn from(decl: &super::PopupDecl) -> Self {
        Self {
            keyboard: decl.keyboard,
            escape: decl.escape,
            close_outside: decl.closes_on_outside_click(),
        }
    }
}

impl Default for PopupInputPolicy {
    fn default() -> Self {
        Self {
            keyboard: super::PopupKeyboard::Text,
            escape: super::PopupEscape::Close,
            close_outside: false,
        }
    }
}

pub(crate) struct PopupInput {
    pub(crate) scope: PopupScope,
    pub(crate) rank: u64,
    pub(crate) expanded: bool,
    pub(crate) covers: bool,
    pub(crate) placed: bool,
    pub(crate) takes_focus: bool,
    pub(crate) policy: PopupInputPolicy,
}

impl PopupInput {
    pub(super) fn host(p: &PopupState) -> Self {
        Self {
            scope: p.scope().clone(),
            rank: p.z_seq,
            expanded: p.expanded(),
            covers: p.covers(),
            placed: p.visible_for_input(),
            takes_focus: p.arrange.takes_focus,
            policy: PopupInputPolicy {
                keyboard: p.keyboard(),
                escape: p.escape_decl(),
                close_outside: p.close_on_outside_click,
            },
        }
    }

    pub(crate) fn placement_scope(&self) -> PopupScope {
        if self.expanded {
            PopupScope::Window
        } else {
            self.scope.clone()
        }
    }
}

impl Entry {
    fn input(
        &self,
        scope: &PopupScope,
        pass: u64,
        paint: &super::key_input::occlusion::PopupPaint,
    ) -> PopupInput {
        match &self.content {
            Content::Host(p) => PopupInput::host(p),
            Content::Plugin(p) => {
                let owner = Some((PopupNode::Plugin(p.id), p.key.get()));
                let policy = p.policy.unwrap_or_default();
                PopupInput {
                    scope: scope.clone(),
                    rank: p.rank,
                    expanded: p.expanded,
                    covers: p.expanded
                        || paint.plugin.covers.iter().any(|cover| cover.owner == owner),
                    placed: p.scope_visible && p.placed_in == Some(pass),
                    takes_focus: policy.takes_focus(),
                    policy,
                }
            }
        }
    }

    fn host(&self) -> Option<&PopupState> {
        match &self.content {
            Content::Host(popup) => Some(popup),
            Content::Plugin(_) => None,
        }
    }

    fn host_mut(&mut self) -> Option<&mut PopupState> {
        match &mut self.content {
            Content::Host(popup) => Some(popup),
            Content::Plugin(_) => None,
        }
    }

    fn node(&self) -> PopupNode {
        match &self.content {
            Content::Host(popup) => PopupNode::Host(popup.instance),
            Content::Plugin(p) => PopupNode::Plugin(p.id),
        }
    }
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

impl Address {
    fn entry_mut<'a>(
        &self,
        layouts: &'a mut HashMap<Rc<LayoutOwner>, List>,
    ) -> Option<&'a mut Entry> {
        let (key, ancestors) = self.path.split_last()?;
        let mut list = layouts.get_mut(&self.layout)?;
        for ancestor in ancestors {
            list = &mut list.get_mut(ancestor)?.children;
        }
        list.get_mut(key)
    }
}

#[derive(Default)]
pub(super) struct PopupLists {
    layouts: HashMap<Rc<LayoutOwner>, List>,
    addresses: HashMap<PopupInstanceId, Address>,
    plugins: BTreeMap<u64, Address>,
    parent_closed_plugins: Vec<u64>,
    /// 프레임 밖에서 팝업이 빠져 창을 다시 그려야 한다.
    stale_frame: bool,
    order: Vec<PopupInstanceId>,
    last_rank: u64,
    last_quiet_rank: u64,
    placement_pass: u64,
    layout: Option<(NodeKey, Arc<tasty_core::TreeIndex>)>,
}

impl PopupLists {
    fn next_rank(&mut self) -> u64 {
        self.last_rank += 1;
        QUIET_RANK_MAX + self.last_rank
    }

    /// Plugin popups need distinct ranks even among themselves: equal ranks do not occlude each
    /// other, so one press would reach both.
    fn next_quiet_rank(&mut self) -> u64 {
        self.last_quiet_rank += 1;
        self.last_quiet_rank.min(QUIET_RANK_MAX)
    }

    pub(super) fn rank_host(&mut self, id: PopupInstanceId) {
        let rank = if self.get(id).is_some_and(|p| p.arrange.takes_focus) {
            self.next_rank()
        } else {
            0
        };
        let popup = self.get_mut(id).expect("live host popup");
        popup.z_seq = rank;
        #[cfg(debug_assertions)]
        {
            popup.debug_z_seq = if rank == 0 {
                0
            } else {
                tasty_host_plugin::next_popup_z_seq()
            };
        }
    }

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
        self.layout.as_ref().and_then(|(window, index)| {
            super::key_input::route::layout_owner_key(*window, index, scope)
        })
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

    fn refresh(&mut self, window: NodeKey, index: Arc<tasty_core::TreeIndex>) {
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
        let plugins: Vec<_> = self
            .plugins
            .iter()
            .filter(|(_, addr)| addr.path.len() == 1)
            .map(|(&id, _)| id)
            .collect();
        for id in plugins {
            let old = self.plugins[&id].clone();
            if old
                .layout
                .key
                .is_some_and(|key| self.layout_holds(key, &old.layout.scope))
            {
                continue;
            }
            let layout = self.layout_owner(&old.layout.scope);
            if layout != old.layout {
                let dest = Address {
                    layout,
                    path: old.path.clone(),
                };
                self.relocate(&old, &dest);
            }
        }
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
            super::key_input::route::layout_owner_holds(*window, index, key, scope)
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
                content: Content::Host(Box::new(popup)),
                children: List::new(),
            },
        );
        self.addresses.insert(id, address);
        self.order.push(id);
        id
    }

    fn bind(&mut self, id: PopupInstanceId, parent: Option<PopupNode>, scope: &PopupScope) {
        let old = &self.addresses[&id];
        let key = *old.path.last().expect("live popup key");
        let dest = if let Some(parent) = parent {
            let mut address = self.address(parent).expect("live popup parent").clone();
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
            self.relocate(&old, &dest);
        }
        let popup = self
            .list_mut(&dest)
            .get_mut(&key)
            .and_then(Entry::host_mut)
            .expect("bound host popup");
        if let Some(ticket) = &mut popup.ticket {
            ticket.reason = if parent.is_some() {
                super::PopupCloseReason::ParentClosed
            } else {
                super::PopupCloseReason::TargetGone
            };
        }
    }

    fn relocate(&mut self, old: &Address, dest: &Address) {
        let mut entry = self.remove_entry(old);
        self.update_paths(&mut entry, dest);
        self.list_mut(dest)
            .insert(*dest.path.last().expect("popup key"), entry);
    }

    fn update_paths(&mut self, entry: &mut Entry, dest: &Address) {
        match &mut entry.content {
            Content::Host(popup) => {
                popup.layout = dest.layout.clone();
                self.addresses.insert(popup.instance, dest.clone());
            }
            Content::Plugin(p) => {
                debug_assert_eq!(dest.path.last(), Some(&p.key.get()));
                self.plugins.insert(p.id, dest.clone());
            }
        }
        for (&child_key, child) in &mut entry.children {
            let mut path = dest.clone();
            path.path.push(child_key);
            self.update_paths(child, &path);
        }
    }

    fn address(&self, node: PopupNode) -> Option<&Address> {
        match node {
            PopupNode::Host(id) => self.addresses.get(&id),
            PopupNode::Plugin(id) => self.plugins.get(&id),
        }
    }

    fn insert_plugin(
        &mut self,
        id: u64,
        key: OwnedNodeKey,
        scope: &PopupScope,
        parent: Option<PopupNode>,
    ) {
        let node = key.get();
        let address = match parent {
            Some(parent) => {
                let mut address = self.address(parent).expect("live popup parent").clone();
                address.path.push(node);
                address
            }
            None => Address {
                layout: self.layout_owner(scope),
                path: vec![node],
            },
        };
        let rank = self.next_rank();
        let quiet_rank = self.next_quiet_rank();
        let previous = self.list_mut(&address).insert(
            node,
            Entry {
                content: Content::Plugin(PluginPopup {
                    id,
                    key,
                    rank,
                    quiet_rank,
                    expanded: false,
                    scope_visible: true,
                    placed_in: None,
                    policy: None,
                }),
                children: List::new(),
            },
        );
        debug_assert!(previous.is_none());
        let previous = self.plugins.insert(id, address);
        debug_assert!(previous.is_none());
    }

    fn remove_plugin(&mut self, id: u64) {
        let Some(address) = self.plugins.remove(&id) else {
            return;
        };
        self.stale_frame = true;
        let entry = self.remove_entry(&address);
        // A child whose layout vanished keeps its payload until the host orphan pass.
        // It may also outlive a failed open. Move those children back to the same layout.
        for (key, mut child) in entry.children {
            let dest = Address {
                layout: address.layout.clone(),
                path: vec![key],
            };
            self.update_paths(&mut child, &dest);
            if let Some(ticket) = child.host_mut().and_then(|p| p.ticket.as_mut()) {
                ticket.reason = super::PopupCloseReason::TargetGone;
            }
            self.list_mut(&dest).insert(key, child);
        }
    }

    pub(super) fn parent_node(&self, id: PopupInstanceId) -> Option<PopupNode> {
        let address = self.addresses.get(&id)?;
        let mut ancestors = address.path.iter().rev().skip(1);
        let parent = ancestors.next()?;
        let mut list = self.layouts.get(&address.layout)?;
        for ancestor in ancestors.rev() {
            list = &list.get(ancestor)?.children;
        }
        Some(list.get(parent)?.node())
    }

    pub(super) fn contains_ancestor(&self, node: PopupNode, ancestor: PopupInstanceId) -> bool {
        let key = self.addresses[&ancestor]
            .path
            .last()
            .expect("ancestor popup key");
        self.address(node)
            .is_some_and(|address| address.path.contains(key))
    }

    fn children_in_order(&self, parent: PopupNode) -> Vec<PopupNode> {
        let Some(address) = self.address(parent) else {
            return Vec::new();
        };
        let key = address.path.last().expect("live popup key");
        let children = &self.list(address)[key].children;
        if children.is_empty() {
            return Vec::new();
        }
        self.order
            .iter()
            .copied()
            .map(PopupNode::Host)
            .chain(self.plugins.keys().copied().map(PopupNode::Plugin))
            .filter(|&node| {
                self.address(node)
                    .and_then(|addr| addr.path.iter().rev().nth(1))
                    == Some(key)
            })
            .collect()
    }

    fn remove(&mut self, id: PopupInstanceId) -> PopupState {
        let index = self.position(id).expect("live popup in paint order");
        self.order.remove(index);
        let address = self.addresses.remove(&id).expect("live popup address");
        let entry = self.remove_entry(&address);
        debug_assert!(entry.children.is_empty());
        match entry.content {
            Content::Host(popup) => *popup,
            Content::Plugin(_) => unreachable!("host paint order"),
        }
    }

    pub(super) fn raise(&mut self, index: usize) {
        let id = self.order.remove(index);
        self.order.push(id);
    }

    pub(super) fn get(&self, id: PopupInstanceId) -> Option<&PopupState> {
        let addr = self.addresses.get(&id)?;
        self.list(addr)[addr.path.last()?].host()
    }

    pub(super) fn get_mut(&mut self, id: PopupInstanceId) -> Option<&mut PopupState> {
        self.addresses
            .get(&id)?
            .entry_mut(&mut self.layouts)?
            .host_mut()
    }

    fn plugin(&self, id: u64) -> Option<(&PopupScope, &PluginPopup)> {
        let addr = self.plugins.get(&id)?;
        let entry = self.list(addr).get(addr.path.last()?)?;
        match &entry.content {
            Content::Plugin(p) => Some((&addr.layout.scope, p)),
            Content::Host(_) => None,
        }
    }

    fn plugin_mut(&mut self, id: u64) -> Option<&mut PluginPopup> {
        let entry = self.plugins.get(&id)?.entry_mut(&mut self.layouts)?;
        match &mut entry.content {
            Content::Plugin(p) => Some(p),
            Content::Host(_) => None,
        }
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
                if let Content::Host(popup) = &mut entry.content {
                    slots.insert(popup.instance, popup);
                }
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

/// The position of one popup when an input event entered the tree. Keeping
/// the address does not keep the popup alive.
#[derive(Clone)]
pub(crate) struct PopupInputAddress {
    address: Address,
    node: PopupNode,
}

impl PopupInputAddress {
    pub(crate) fn key(&self) -> NodeKey {
        *self.address.path.last().expect("live popup has a key")
    }

    pub(crate) fn node(&self) -> PopupNode {
        self.node
    }

    pub(crate) fn layout(&self) -> Option<NodeKey> {
        self.address.layout.key
    }

    pub(crate) fn scope(&self) -> &PopupScope {
        &self.address.layout.scope
    }
}

impl PopupManager {
    /// Freeze only the branch that contains this actual host or plugin
    /// instance. Each prefix denotes one popup on the path to the layout.
    pub(crate) fn input_branch(&self, node: PopupNode) -> Vec<PopupInputAddress> {
        let Some(address) = self.popups.address(node) else {
            return Vec::new();
        };
        let mut list = &self.popups.layouts[&address.layout];
        let mut branch = Vec::with_capacity(address.path.len());
        for (depth, key) in address.path.iter().enumerate() {
            let entry = &list[key];
            branch.push(PopupInputAddress {
                address: Address {
                    layout: address.layout.clone(),
                    path: address.path[..=depth].to_vec(),
                },
                node: entry.node(),
            });
            list = &entry.children;
        }
        branch.reverse();
        branch
    }

    pub(crate) fn input_address_is_live(&self, address: &PopupInputAddress) -> bool {
        self.popups.address(address.node) == Some(&address.address)
    }

    pub(crate) fn open_input_child(
        &mut self,
        owner: NodeKey,
        parent: Option<PopupNode>,
        scope: PopupScope,
        request: &crate::intent::OpenRequest,
        by_user: bool,
    ) -> Option<PopupInstanceId> {
        if let Some(existing) = self.instance_for(request.id, &scope) {
            return self
                .input_child(owner, parent, PopupNode::Host(existing))
                .map(|_| existing);
        }
        let mut request = request.clone();
        request.scope = scope.clone();
        request.focus = false;
        request.parent = parent;
        // intent-exempt: the input context opens only a child of its re-entered owner.
        let child = self.open_request(&request, by_user)?;
        if parent.is_none() {
            let old = self.popups.addresses[&child].clone();
            if old.layout.key != Some(owner) {
                let dest = Address {
                    layout: Rc::new(LayoutOwner {
                        key: Some(owner),
                        scope,
                    }),
                    path: old.path.clone(),
                };
                self.popups.relocate(&old, &dest);
            }
        }
        Some(child)
    }

    /// Only this layout node's direct children are candidates when a key bubbles to it.
    pub(crate) fn input_layout_children(
        &self,
        owner: NodeKey,
        scope: &PopupScope,
    ) -> impl Iterator<Item = PopupNode> + '_ {
        let attached = self.popups.layouts.get(&LayoutOwner {
            key: Some(owner),
            scope: scope.clone(),
        });
        // A standalone View and newly constructed test or restored Views can receive input
        // before the layout has been published. Only then is the unresolved scope its source.
        let waiting = self
            .popups
            .layout
            .is_none()
            .then(|| {
                self.popups.layouts.get(&LayoutOwner {
                    key: None,
                    scope: scope.clone(),
                })
            })
            .flatten();
        attached
            .into_iter()
            .chain(waiting)
            .flat_map(|list| list.values().map(Entry::node))
    }

    /// Resolve a direct child without walking another owner or looking it up by declaration.
    pub(crate) fn input_child(
        &self,
        owner: NodeKey,
        parent: Option<PopupNode>,
        child: PopupNode,
    ) -> Option<NodeKey> {
        let address = self.popups.address(child)?;
        let (&key, ancestors) = address.path.split_last()?;
        let actual_owner = ancestors.last().copied().or(address.layout.key);
        if actual_owner != Some(owner) {
            return None;
        }
        if let Some(parent) = parent {
            let address = self.popups.address(parent)?;
            if address.path.last() != Some(&owner) {
                return None;
            }
        }
        Some(key)
    }
}

impl PopupManager {
    pub(crate) fn refresh_layout(
        &mut self,
        window: tasty_model::NodeKey,
        core: &tasty_core::CoreState,
    ) {
        self.refresh_layout_snapshot(window, core.tree_snapshot());
    }

    pub(crate) fn refresh_layout_snapshot(
        &mut self,
        window: NodeKey,
        index: Arc<tasty_core::TreeIndex>,
    ) {
        self.popups.refresh(window, index);
    }

    pub(crate) fn mount_plugin(
        &mut self,
        id: u64,
        key: OwnedNodeKey,
        scope: &PopupScope,
        parent: Option<PopupNode>,
    ) {
        self.popups.insert_plugin(id, key, scope, parent);
    }

    #[cfg(test)]
    pub(crate) fn mount_plugin_for_test(&mut self, id: u64, scope: PopupScope) {
        self.mount_plugin(id, OwnedNodeKey::allocate(), &scope, None);
    }

    pub(crate) fn has_open_child(&self, node: PopupNode) -> bool {
        self.popups.address(node).is_some_and(|address| {
            let key = address.path.last().expect("live popup key");
            !self.popups.list(address)[key].children.is_empty()
        })
    }

    pub(crate) fn input_node(
        &self,
        node: PopupNode,
        paint: &super::key_input::occlusion::PopupPaint,
    ) -> Option<PopupInput> {
        let address = self.popups.address(node)?;
        let entry = self.popups.list(address).get(address.path.last()?)?;
        Some(entry.input(&address.layout.scope, self.popups.placement_pass, paint))
    }

    /// Walk the layout roots and their popup children. Paint order determines precedence,
    /// but neither a paint record nor an instance number can create an eligible node.
    pub(crate) fn top_input_cover(
        &self,
        path: &super::key_input::route::ScopePath,
        above: Option<u64>,
        paint: &super::key_input::occlusion::PopupPaint,
    ) -> Option<PopupNode> {
        let mut best = None;
        let mut pending = Vec::new();
        for (layout, roots) in &self.popups.layouts {
            pending.push(roots);
            while let Some(list) = pending.pop() {
                for entry in list.values() {
                    let p = entry.input(&layout.scope, self.popups.placement_pass, paint);
                    if p.placed
                        && p.takes_focus
                        && p.covers
                        && path.contains(&p.placement_scope())
                        && above.is_none_or(|z| p.rank > z)
                        && best.is_none_or(|(_, z)| p.rank > z)
                    {
                        best = Some((entry.node(), p.rank));
                    }
                    if !entry.children.is_empty() {
                        pending.push(&entry.children);
                    }
                }
            }
        }
        best.map(|(node, _)| node)
    }

    pub(crate) fn begin_plugin_placement(&mut self) {
        self.popups.placement_pass += 1;
    }

    pub(crate) fn note_plugin_placement(&mut self, id: u64) {
        let pass = self.popups.placement_pass;
        if let Some(p) = self.popups.plugin_mut(id) {
            p.placed_in = Some(pass);
        }
    }

    /// A mounted instance keeps the input declaration it opened with. A restored or
    /// externally supplied instance can receive its declaration on its first frame.
    ///
    /// A popup declared without keys moves below the popups that take focus.
    pub(crate) fn init_plugin_policy(&mut self, id: u64, policy: PopupInputPolicy) {
        let Some(p) = self.popups.plugin_mut(id) else {
            return;
        };
        if p.policy.is_some() {
            return;
        }
        p.policy = Some(policy);
        if !policy.takes_focus() {
            p.rank = p.quiet_rank;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_plugin_keys(
        &mut self,
        id: u64,
        keys: (super::PopupKeyboard, super::PopupEscape),
    ) {
        let p = self.popups.plugin_mut(id).expect("mounted popup");
        p.policy = Some(PopupInputPolicy {
            keyboard: keys.0,
            escape: keys.1,
            ..p.policy.unwrap_or_default()
        });
    }

    #[cfg(any(not(windows), test))]
    pub(crate) fn plugin_policy(&self, id: u64) -> Option<PopupInputPolicy> {
        self.popups
            .plugin(id)
            .map(|(_, p)| p.policy.unwrap_or_default())
    }

    /// Whether the plugin popup can become the focus node. A node that is not mounted has no
    /// declaration to exclude it; focus normalization drops it.
    pub(crate) fn plugin_takes_focus(&self, id: u64) -> bool {
        self.popups
            .plugin(id)
            .is_none_or(|(_, p)| p.policy.unwrap_or_default().takes_focus())
    }

    pub(crate) fn plugin_scope_and_rank(&self, id: u64) -> Option<(&PopupScope, u64)> {
        self.popups.plugin(id).map(|(scope, p)| (scope, p.rank))
    }

    /// Puts a live plugin popup in front. Like a host popup (`PopupManager::bring_to_front`), one
    /// declared without keys stays where it is.
    pub(crate) fn raise_plugin(&mut self, id: u64) -> bool {
        if !self.popups.plugins.contains_key(&id) || !self.plugin_takes_focus(id) {
            return false;
        }
        let next = self.popups.next_rank();
        self.popups.plugin_mut(id).expect("live plugin").rank = next;
        true
    }

    pub(crate) fn plugin_scope_visible(&self, id: u64) -> bool {
        self.popups.plugin(id).is_some_and(|(_, p)| p.scope_visible)
    }

    pub(crate) fn set_plugin_scope_visible(&mut self, id: u64, visible: bool) {
        if let Some(popup) = self.popups.plugin_mut(id) {
            popup.scope_visible = visible;
        }
    }

    pub(crate) fn plugin_is_expanded(&self, id: u64) -> bool {
        self.popups.plugin(id).is_some_and(|(_, p)| p.expanded)
    }

    pub(super) fn set_plugin_expanded(&mut self, id: u64, value: bool) -> bool {
        self.popups
            .plugin_mut(id)
            .is_some_and(|p| std::mem::replace(&mut p.expanded, value) != value)
    }

    pub(crate) fn plugin_scope(&self, id: u64) -> Option<&PopupScope> {
        Some(&self.popups.plugins.get(&id)?.layout.scope)
    }

    /// host·plugin 팝업 노드의 노드 키. 닫힌 노드는 없다.
    pub(crate) fn node_key(&self, node: PopupNode) -> Option<NodeKey> {
        self.popups.address(node)?.path.last().copied()
    }

    pub(crate) fn plugin_node_key(&self, id: u64) -> Option<NodeKey> {
        self.popups.plugins.get(&id)?.path.last().copied()
    }

    pub(crate) fn plugin_popup_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.popups.plugins.keys().copied()
    }

    pub(crate) fn unresolved_plugin_ids(&self) -> Vec<u64> {
        self.popups
            .plugins
            .iter()
            .filter_map(|(&id, address)| address.layout.key.is_none().then_some(id))
            .collect()
    }

    pub(crate) fn detach_plugin(&mut self, id: u64) {
        self.plugin_displays.remove(&id);
        self.popups.remove_plugin(id);
    }

    pub(crate) fn close_plugin_branch(&mut self, id: u64) {
        self.close_children(PopupNode::Plugin(id), true);
        self.detach_plugin(id);
    }

    /// 프레임 밖에서 닫은 host 팝업이 화면에 남지 않게 한다. plugin 팝업은 목록에서 빠질 때 스스로 표시한다.
    pub(crate) fn mark_stale_frame(&mut self) {
        self.popups.stale_frame = true;
    }

    /// 마지막으로 물은 뒤 프레임 밖에서 빠진 팝업이 있는지. 있으면 호출자가 창을 다시 그린다.
    pub(crate) fn take_stale_frame(&mut self) -> bool {
        std::mem::take(&mut self.popups.stale_frame)
    }

    pub(crate) fn take_parent_closed_plugins(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.popups.parent_closed_plugins)
    }

    pub(super) fn close_children(&mut self, node: PopupNode, record: bool) {
        for child in self.popups.children_in_order(node) {
            match child {
                PopupNode::Host(id) => {
                    if matches!(node, PopupNode::Plugin(_))
                        && let Some(data) = self.instance_mut(id).and_then(|popup| {
                            super::kinds::file_picker::instances::picker_of_mut(&mut popup.payload)
                        })
                    {
                        super::kinds::file_picker::instances::cancel_with_parent(data);
                    }
                    self.close_instance_with(id, super::PopupCloseReason::ParentClosed, record);
                }
                PopupNode::Plugin(id) => {
                    self.popups.parent_closed_plugins.push(id);
                    self.close_children(child, record);
                    self.detach_plugin(id);
                }
            }
        }
    }

    pub(crate) fn move_layout_scope(&mut self, id: PopupInstanceId, scope: PopupScope) {
        if self.popups.get(id).is_some() {
            let parent = self.popups.parent_node(id);
            self.popups.bind(id, parent, &scope);
        }
    }

    /// Attaches a live popup under its host parent, or under the layout node of `scope`.
    pub(super) fn place(
        &mut self,
        id: PopupInstanceId,
        parent: Option<PopupNode>,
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
        self.popups.rank_host(iid);
        self.popups.get_mut(iid)
    }
}

#[cfg(test)]
#[path = "tests/lists_tests.rs"]
mod tests;
