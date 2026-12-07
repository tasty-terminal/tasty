//! A window records which live plugin popup received a user gesture. A pending engine request
//! can check this evidence without keeping the window or a closed popup alive.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak, atomic::AtomicBool};

type Records = Mutex<HashMap<u64, String>>;
static POISONED: AtomicBool = AtomicBool::new(false);

fn records(map: &Records) -> MutexGuard<'_, HashMap<u64, String>> {
    crate::poison::recover_mutex(map.lock(), "plugin popup user activations", &POISONED)
}

#[derive(Default, Debug)]
pub(crate) struct PopupActivations(Arc<Records>);

impl PopupActivations {
    pub(crate) fn reader(&self) -> ActivationReader {
        ActivationReader(Arc::downgrade(&self.0))
    }
    pub(crate) fn insert(&mut self, instance: u64, owner: String) {
        records(&self.0).insert(instance, owner);
    }
    pub(crate) fn clear(&mut self) {
        records(&self.0).clear();
    }
    pub(crate) fn retain(&mut self, mut live: impl FnMut(u64) -> bool) {
        records(&self.0).retain(|instance, _| live(*instance));
    }
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        records(&self.0).is_empty()
    }
}

#[derive(Clone, Default)]
pub(crate) struct ActivationReader(Weak<Records>);

impl ActivationReader {
    pub(crate) fn confirmed(&self, plugin: &str, instance: u64) -> bool {
        self.0.upgrade().is_some_and(|map| {
            records(&map)
                .get(&instance)
                .is_some_and(|owner| owner == plugin)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_request_loses_user_evidence_when_a_popup_or_its_window_closes() {
        let mut view = PopupActivations::default();
        let pending = view.reader();
        view.insert(8, "editor".into());
        view.insert(9, "files".into());
        assert!(pending.confirmed("editor", 8));
        assert!(!pending.confirmed("editor", 9));
        view.retain(|id| id == 9);
        assert!(!pending.confirmed("editor", 8));
        assert!(pending.confirmed("files", 9));
        drop(view);
        assert!(
            !std::thread::spawn(move || pending.confirmed("files", 9))
                .join()
                .unwrap()
        );
    }
}
