//! A live host popup owns its registration in the View's node index.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use super::{ClosedPopup, PopupCloseReason, PopupInstanceId, PopupState};
use tasty_model::{NodeKey, OwnedNodeKey};

#[derive(Debug, Default)]
pub(super) struct PopupLifetimes {
    pub(super) instances: HashMap<NodeKey, PopupInstanceId>,
    pub(super) closed: Vec<ClosedPopup>,
}

#[derive(Debug)]
pub(super) struct CloseTicket {
    key: OwnedNodeKey,
    owner: Weak<RefCell<PopupLifetimes>>,
}

impl CloseTicket {
    pub(super) fn open(owner: &Rc<RefCell<PopupLifetimes>>, instance: PopupInstanceId) -> Self {
        let key = OwnedNodeKey::allocate();
        owner.borrow_mut().instances.insert(key.get(), instance);
        Self {
            key,
            owner: Rc::downgrade(owner),
        }
    }
}

impl Drop for CloseTicket {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.upgrade() {
            owner.borrow_mut().instances.remove(&self.key.get());
        }
    }
}

impl PopupState {
    pub(super) fn take_close_record(&mut self, reason: PopupCloseReason) -> ClosedPopup {
        ClosedPopup {
            id: self.id,
            instance: self.instance,
            reason,
            scope: self.scope.clone(),
            payload: std::mem::take(&mut self.payload),
        }
    }

    pub(super) fn node_key(&self) -> Option<NodeKey> {
        self.ticket.as_ref().map(|ticket| ticket.key.get())
    }
}

impl Drop for PopupState {
    fn drop(&mut self) {
        // Explicit and silent closes have already consumed the ticket. A discarded
        // View has dropped the owner, so it cannot enqueue work for a later frame.
        let Some(owner) = self
            .ticket
            .as_ref()
            .and_then(|ticket| ticket.owner.upgrade())
        else {
            return;
        };
        let reason = if self.parent.is_some() {
            PopupCloseReason::ParentClosed
        } else {
            PopupCloseReason::TargetGone
        };
        owner
            .borrow_mut()
            .closed
            .push(self.take_close_record(reason));
    }
}
