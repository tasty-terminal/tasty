//! The target is pinned before upload. One outstanding acknowledgement per connection.
use super::client_session::OutFrame;
use super::connection::ConnectionSender;
use std::collections::BTreeMap;
use std::sync::{Mutex, atomic::AtomicBool, mpsc};
use tasty_ipc::stream::{StreamControl, StreamTag};

static POISON: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub(crate) struct Receipts {
    pub enabled: bool,
    targets: BTreeMap<u32, u64>,
    pending: Option<(u64, u64, mpsc::SyncSender<bool>)>,
    sequence: u64,
}

impl ConnectionSender {
    pub(crate) fn enable_paste_receipts(&self, enabled: bool) {
        self.receipts().enabled = enabled;
    }

    fn receipts(&self) -> std::sync::MutexGuard<'_, Receipts> {
        tasty_utils::poison::recover_mutex(self.pastes.lock(), "paste receipts", &POISON)
    }

    pub(crate) fn paste_control(&self, control: &StreamControl) -> bool {
        match *control {
            StreamControl::InputTarget { surface_id, token } => {
                let mut state = self.receipts();
                if state.enabled {
                    // Bound memory even if an untrusted peer never retires targets.
                    if state.targets.len() >= 65536 && !state.targets.contains_key(&surface_id) {
                        state.targets.clear();
                    }
                    state.targets.insert(surface_id, token);
                }
            }
            StreamControl::InputReceipt {
                epoch,
                sequence,
                accepted,
                ..
            } => {
                let mut state = self.receipts();
                if let Some((_, _, tx)) = state
                    .pending
                    .take_if(|(e, s, _)| (*e, *s) == (epoch, sequence))
                    && tx.try_send(accepted).is_err()
                {
                    tracing::debug!("late paste receipt");
                }
            }
            _ => return false,
        }
        true
    }

    pub fn paste_target(&self, surface: u32) -> Option<u64> {
        if !self.epoch().is_active() {
            return None;
        }
        self.receipts().targets.get(&surface).copied()
    }

    pub fn send_receipted_paste(
        &self,
        surface_id: u32,
        target_token: u64,
        path: String,
    ) -> Option<mpsc::Receiver<bool>> {
        let mut state = self.receipts();
        if state.targets.get(&surface_id) != Some(&target_token) || !self.epoch().is_active() {
            return None;
        }
        let sequence = state.sequence.checked_add(1)?;
        state.sequence = sequence;
        // A token identifies one subscription of this connection; sequences never repeat.
        let epoch = target_token;
        let payload = serde_json::to_vec(&StreamControl::ReceiptedPaste {
            epoch,
            sequence,
            surface_id,
            target_token,
            path,
        })
        .ok()?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(OutFrame {
            tag: StreamTag::Control,
            payload,
        })
        .ok()?;
        state.pending = Some((epoch, sequence, tx));
        Some(rx)
    }
}

pub(crate) type PasteState = Mutex<Receipts>;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_matching_receipts_resolve_a_pinned_target() {
        let (tx, frames) = super::super::connection::channel();
        let announce = |token| {
            tx.paste_control(&StreamControl::InputTarget {
                surface_id: 3,
                token,
            })
        };
        announce(17);
        assert!(tx.paste_target(3).is_none());
        tx.receipts().enabled = true;
        announce(17);
        let token = tx.paste_target(3).unwrap();
        announce(18);
        assert!(tx.send_receipted_paste(3, token, "stale".into()).is_none());
        assert!(frames.try_recv().is_err());
        let rx = tx.send_receipted_paste(3, 18, "file".into()).unwrap();
        let StreamControl::ReceiptedPaste {
            sequence,
            epoch,
            target_token,
            path,
            ..
        } = tasty_ipc::stream::decode_control(&frames.try_recv().unwrap().frame.payload).unwrap()
        else {
            panic!()
        };
        assert_eq!((target_token, path.as_str()), (18, "file"));
        let receipt = |epoch, sequence, accepted| {
            tx.paste_control(&StreamControl::InputReceipt {
                epoch,
                sequence,
                accepted,
                reason: None,
            })
        };
        receipt(epoch + 1, sequence, true);
        receipt(epoch, sequence + 1, true);
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        receipt(epoch, sequence, false);
        assert!(!rx.try_recv().unwrap());
        let next = tx.send_receipted_paste(3, 18, "retry".into()).unwrap();
        receipt(epoch, sequence, true);
        assert!(matches!(next.try_recv(), Err(mpsc::TryRecvError::Empty)));
        receipt(epoch, sequence + 1, true);
        assert!(next.try_recv().unwrap());
        tx.retire();
        assert!(tx.paste_target(3).is_none());
    }
}
