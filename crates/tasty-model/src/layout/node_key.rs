//! Process-local runtime identity of a tree node (workspace, pane split, pane, tab, surface split,
//! surface leaf). It is neither a domain id nor a journal/replay identity and is never saved,
//! compared in the canonical digest, or sent on wire.
//!
//! A node receives its key once, when the node value is built. Moving or recombining a node moves
//! the value, so the key follows it. The key a node holds cannot be copied into another node: the
//! held form [`OwnedNodeKey`] has no `Clone`, and only this crate allocates or swaps one.

use std::sync::atomic::{AtomicU64, Ordering};

/// A read of a node key, for lookups and map keys. It cannot be put back into a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeKey(u64);

/// The key a node holds. Not `Clone`, so a live key never exists twice.
#[derive(Debug)]
pub struct OwnedNodeKey(NodeKey);

impl OwnedNodeKey {
    /// A key no other node in this process has held.
    pub(crate) fn allocate() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NodeKey(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("node key space exhausted"),
        ))
    }

    pub fn get(&self) -> NodeKey {
        self.0
    }
}
