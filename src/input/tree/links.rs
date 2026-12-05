//! Links are chosen at a common ancestor. Only this module can seal the key that
//! starts a subsequent event. The existing layout declares no such links.
use super::path::{KeyPath, Position};
use crate::adapters::ui::input::key_level::KeyLevel;
use tasty_model::NodeKey;

pub(super) struct LinkTarget(NodeKey);
impl LinkTarget {
    pub(super) fn key(self) -> NodeKey {
        self.0
    }
}

pub(super) struct Link<'a> {
    at: KeyLevel,
    pick: &'a (dyn Fn(Option<NodeKey>) -> Option<NodeKey> + Sync),
}

pub(super) const LINKS: &[Link<'static>] = &[];

pub(super) fn select(
    table: &[Link<'_>],
    path: &KeyPath,
    position: &Position,
) -> Option<LinkTarget> {
    let start = path.positions.first()?.key();
    let level = position.level()?;
    table
        .iter()
        .filter(|link| link.at == level)
        .find_map(|link| {
            let target = (link.pick)(start)?;
            let ancestors = path.layout_index.addressed_path(target)?;
            let below = match position {
                Position::Window(_) | Position::Engine => true,
                Position::Layout(node, ..) => ancestors.iter().any(|(id, _)| id == node),
                Position::Popup(_) => false,
            };
            below.then_some(LinkTarget(target))
        })
}

#[cfg(test)]
pub(super) fn test_link<'a>(
    at: KeyLevel,
    pick: &'a (dyn Fn(Option<NodeKey>) -> Option<NodeKey> + Sync),
) -> Link<'a> {
    Link { at, pick }
}
