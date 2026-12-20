//! A live host popup owns its registration in the View's node index.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use super::{ClosedPopup, PopupCloseReason, PopupId, PopupInstanceId, PopupManager, PopupState};
use tasty_model::{NodeKey, OwnedNodeKey};

#[derive(Debug, Default)]
pub(super) struct PopupLifetimes {
    pub(super) instances: HashMap<NodeKey, PopupInstanceId>,
    pub(super) closed: Vec<ClosedPopup>,
}

#[derive(Debug)]
pub(super) struct CloseTicket {
    key: OwnedNodeKey,
    pub(super) reason: PopupCloseReason,
    owner: Weak<RefCell<PopupLifetimes>>,
}

impl CloseTicket {
    pub(super) fn open(owner: &Rc<RefCell<PopupLifetimes>>, instance: PopupInstanceId) -> Self {
        let key = OwnedNodeKey::allocate();
        owner.borrow_mut().instances.insert(key.get(), instance);
        Self {
            key,
            reason: PopupCloseReason::TargetGone,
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
            scope: self.scope().clone(),
            payload: std::mem::take(&mut self.payload),
        }
    }

    pub(super) fn node_key(&self) -> Option<NodeKey> {
        self.ticket.as_ref().map(|ticket| ticket.key.get())
    }
}

impl PopupManager {
    /// 닫혔지만 닫기 훅이 아직 처리하지 않은 `id` 인스턴스의 데이터를 버린다. 닫힘 기록은 남는다.
    pub(crate) fn discard_closed_payloads(&mut self, id: PopupId) {
        let mut lifetimes = self.lifetimes.borrow_mut();
        for closed in lifetimes.closed.iter_mut().filter(|c| c.id == id) {
            closed.payload = super::PopupPayload::None;
        }
    }
}

impl Drop for PopupState {
    fn drop(&mut self) {
        // Explicit and silent closes have already consumed the ticket. A discarded
        // View has dropped the owner, so it cannot enqueue work for a later frame.
        let Some(ticket) = &self.ticket else { return };
        let Some(owner) = ticket.owner.upgrade() else {
            return;
        };
        let reason = ticket.reason;
        owner
            .borrow_mut()
            .closed
            .push(self.take_close_record(reason));
    }
}
