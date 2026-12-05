//! A common ancestor can start a new event only through a registered link.
use super::dispatch::InputEvent;
use super::path::{KeyPath, Position};
use crate::adapters::ui::input::key_level::KeyLevel;
use tasty_model::NodeKey;

pub(super) struct LinkTarget(NodeKey);
impl LinkTarget {
    pub(super) fn key(self) -> NodeKey {
        self.0
    }
}

/// The picker can inspect only descendants of the ancestor where the event arrived.
pub(super) struct SubtreeView<'a> {
    path: &'a KeyPath,
    root: &'a Position,
}

impl SubtreeView<'_> {
    fn contains(&self, key: NodeKey) -> bool {
        let Some(branch) = self.path.layout_index.addressed_path(key) else {
            return false;
        };
        match self.root {
            Position::Window(_) | Position::Engine => true,
            Position::Layout(root, ..) => branch.iter().any(|(node, _)| node == root),
            Position::Popup(_) | Position::Draft(..) => false,
        }
    }
}

type Picker<'a> = dyn Fn(Option<NodeKey>, &SubtreeView<'_>) -> Option<NodeKey> + Sync + 'a;

pub(super) struct Link<'a> {
    name: &'static str,
    why: &'static str,
    at: KeyLevel,
    event: fn(InputEvent) -> bool,
    pick: &'a Picker<'a>,
}

pub(super) static LINKS: &[Link<'static>] = &[];

#[derive(Clone, Copy)]
pub(super) struct Registered<'a> {
    pub(super) table: &'a [Link<'a>],
    pub(super) event: InputEvent,
}

impl Registered<'_> {
    pub(super) fn select(
        self,
        path: &KeyPath,
        position: &Position,
        ancestors_above: impl Iterator<Item = NodeKey> + Clone,
    ) -> Option<LinkTarget> {
        let level = position.level()?;
        let start = path.positions.first()?.key();
        let view = SubtreeView {
            path,
            root: position,
        };
        self.table
            .iter()
            .filter(|link| link.at == level && (link.event)(self.event))
            .find_map(|link| {
                let target = (link.pick)(start, &view)?;
                if Some(target) == start
                    || ancestors_above.clone().any(|key| key == target)
                    || !view.contains(target)
                {
                    return None;
                }
                tracing::trace!("input link {}: {}", link.name, link.why);
                Some(LinkTarget(target))
            })
    }
}

#[cfg(test)]
pub(super) fn test_link<'a>(at: KeyLevel, pick: &'a Picker<'a>) -> Link<'a> {
    Link {
        name: "follow-test",
        why: "Exercise settlement and recursion suppression",
        at,
        event: |event| matches!(event, InputEvent::Key(key) if key.bare_escape()),
        pick,
    }
}

#[test]
fn link_table_size_is_pinned() {
    assert_eq!(LINKS.len(), 0);
}
