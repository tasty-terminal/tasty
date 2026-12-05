//! Read each owning edge first, then check the indices against its full physical path.
use super::super::*;
use std::collections::HashSet;

struct Walk<'a> {
    manager: &'a PopupManager,
    keys: &'a mut HashSet<NodeKey>,
    hosts: HashSet<PopupInstanceId>,
    plugins: BTreeMap<u64, NodeKey>,
}

impl Walk<'_> {
    fn visit(&mut self, list: &List, address: &mut Address, parent: Option<PopupNode>) {
        for (&key, entry) in list {
            assert!(self.keys.insert(key), "duplicate popup node {key:?}");
            address.path.push(key);
            let (node, indexed) = match &entry.content {
                Content::Host(host) => {
                    let id = host.instance;
                    assert!(self.hosts.insert(id));
                    assert_eq!(host.node_key(), Some(key));
                    assert!(Rc::ptr_eq(&host.layout, &address.layout));
                    assert_eq!(self.manager.parent_of(host), parent);
                    assert_eq!(
                        self.manager.lifetimes.borrow().instances.get(&key),
                        Some(&id)
                    );
                    (PopupNode::Host(id), &self.manager.popups.addresses[&id])
                }
                Content::Plugin(plugin) => {
                    let id = &plugin.id;
                    assert_eq!(key, plugin.key.get());
                    assert!(self.plugins.insert(*id, key).is_none());
                    assert_eq!(self.manager.plugin_node_key(*id), Some(key));
                    assert_eq!(self.manager.plugin_scope(*id), Some(&address.layout.scope));
                    (PopupNode::Plugin(*id), &self.manager.popups.plugins[id])
                }
            };
            assert_eq!(indexed.path, address.path, "wrong path for {node:?}");
            assert!(Rc::ptr_eq(&indexed.layout, &address.layout));
            self.visit(&entry.children, address, Some(node));
            address.path.pop();
        }
    }
}

impl PopupManager {
    /// The caller accumulates keys across Views and compares physical plugin nodes to the app-wide declarations.
    pub(crate) fn check_ownership_for_test(
        &self,
        window: NodeKey,
        keys: &mut HashSet<NodeKey>,
    ) -> BTreeMap<u64, NodeKey> {
        let lists = &self.popups;
        let (bound, index) = lists.layout.as_ref().expect("fixture supplied a layout");
        assert_eq!(*bound, window);
        assert!(keys.insert(window));
        let mut walk = Walk {
            manager: self,
            keys,
            hosts: HashSet::new(),
            plugins: BTreeMap::new(),
        };
        for (owner, entries) in &lists.layouts {
            assert!(!entries.is_empty());
            // The two-pane fixture has unique domain IDs in each individual View.
            let domain = match owner.scope {
                PopupScope::Window => Some(window),
                PopupScope::Workspace(id) => index.node_of_workspace(id).map(|node| node.key()),
                PopupScope::Pane(id) => index.node_of_pane(id).map(|node| node.key()),
                PopupScope::Tab(id) => index.node_of_tab(id).map(|node| node.key()),
                PopupScope::Surface(id) => index.node_of_surface(id).map(|node| node.key()),
            };
            assert_eq!(owner.key, domain);
            walk.visit(
                entries,
                &mut Address {
                    layout: owner.clone(),
                    path: Vec::new(),
                },
                None,
            );
        }
        assert_eq!(walk.hosts.len(), lists.addresses.len());
        assert_eq!(walk.hosts.len(), self.lifetimes.borrow().instances.len());
        assert_eq!(walk.hosts.len(), lists.order.len());
        assert_eq!(walk.hosts, lists.order.iter().copied().collect());
        assert_eq!(walk.plugins.len(), lists.plugins.len());
        walk.plugins
    }
}
