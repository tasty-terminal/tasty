//! A surface split's node key together with its default-focus hint cell.

use crate::{NodeKey, OwnedNodeKey};

/// A surface split's node key together with its default-focus hint cell. Rebuilding a split from
/// its parts moves this value, so an existing split keeps its key and hint; a newly allocated split
/// starts with a new key and an empty hint.
#[derive(Debug)]
pub struct SplitNode {
    id: OwnedNodeKey,
    hint: crate::HintCell,
}

impl SplitNode {
    pub fn allocate() -> Self {
        Self {
            id: OwnedNodeKey::allocate(),
            hint: crate::HintCell::default(),
        }
    }
    pub fn id(&self) -> NodeKey {
        self.id.get()
    }
    pub fn hint(&self) -> &crate::HintCell {
        &self.hint
    }
}
