//! Client state that can be driven without an application, SSH backend or socket.
#![forbid(unsafe_code)]
pub mod agent_child;
pub mod control;
pub mod driver;
pub mod file_download;
pub mod input_receipts;
pub mod markdown_requests;
pub mod mirror;
pub mod pending_request;
pub mod reconnect;
pub mod refusal;
pub mod rejection;
pub mod resize_sync;
mod session;
pub mod terminal_read;
pub mod transport_end;

use std::collections::{HashMap, HashSet};

pub use session::{AgentRequests, PendingOpFocus, SessionState, WorkspaceClose};
pub use tasty_type_attach::{OperationOrigin, TargetKey};

#[derive(Default)]
pub struct MirrorStructureIds {
    pub panes: HashMap<u32, u32>,
    pub remote_tabs: HashMap<u32, u32>,
}

impl MirrorStructureIds {
    /// Retain remote mappings by their local IDs after a mirror tree update.
    pub fn retain_local_ids(&mut self, panes: &HashSet<u32>, tabs: &HashSet<u32>) {
        self.panes.retain(|_, id| panes.contains(id));
        self.remote_tabs.retain(|_, id| tabs.contains(id));
    }
}

#[test]
fn pruning_uses_local_ids_and_distinguishes_tabs_from_panes() {
    let mut map = MirrorStructureIds {
        panes: HashMap::from([(1, 2), (2, 1)]),
        remote_tabs: HashMap::from([(1, 2), (2, 1)]),
    };
    map.retain_local_ids(&HashSet::from([2]), &HashSet::from([1]));
    assert_eq!(map.panes, HashMap::from([(1, 2)]));
    assert_eq!(map.remote_tabs, HashMap::from([(2, 1)]));
}

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[derive(Clone)]
pub struct ConnectionEpoch(Arc<AtomicBool>);
impl ConnectionEpoch {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
    pub fn is_active(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn retire(&self) {
        self.0.store(false, Ordering::Release);
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Default for ConnectionEpoch {
    fn default() -> Self {
        Self::new()
    }
}
