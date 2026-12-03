//! Process-local runtime identity of a pane or surface split node. This is
//! neither a surface ID nor a journal/replay identity and is never sent on wire.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SplitNodeId(u64);

impl SplitNodeId {
    pub fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("split node identity space exhausted"),
        )
    }
}

/// A surface split's runtime identity together with its default-focus hint cell. Rebuilding a
/// split from its parts moves this value, so an existing split keeps its hint; a newly
/// allocated split starts with an empty hint.
#[derive(Debug)]
pub struct SplitNode {
    id: SplitNodeId,
    hint: crate::HintCell,
}

impl SplitNode {
    pub fn allocate() -> Self {
        Self::from(SplitNodeId::allocate())
    }
    pub fn id(&self) -> SplitNodeId {
        self.id
    }
    pub fn hint(&self) -> &crate::HintCell {
        &self.hint
    }
}

impl From<SplitNodeId> for SplitNode {
    fn from(id: SplitNodeId) -> Self {
        Self {
            id,
            hint: crate::HintCell::default(),
        }
    }
}
