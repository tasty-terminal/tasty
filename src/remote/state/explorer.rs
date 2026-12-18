//! Keep the local explorer and its history across structural echoes.
//! A new transport always restores the authoritative server snapshot.
use crate::model::{ExplorerPanel, Surface};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use tasty_ipc::explorer_op::{ExplorerNavigation, Navigation};
use tasty_remote::{
    client_session::{OutFrame, SharedFrameSender},
    connection::ConnectionSender,
};

struct Source {
    remote: u32,
    root: PathBuf,
    sender: Weak<ConnectionSender>,
    grant: Option<u64>,
}

#[derive(Default)]
pub(crate) struct MirrorExplorers(HashMap<u32, Source>);

impl MirrorExplorers {
    pub(crate) fn transfer_to(&mut self, dest: &mut Self, id: u32) {
        if let Some(source) = self.0.remove(&id) {
            dest.0.insert(id, source);
        }
    }
    #[must_use]
    pub(crate) fn sync(
        &mut self,
        local: u32,
        remote: u32,
        root: &Path,
        sender: &SharedFrameSender,
        same_kind: bool,
        navigation: Option<Navigation>,
    ) -> Option<Box<dyn Surface>> {
        let restored = navigation.as_ref().and_then(|state| {
            crate::remote::explorer_navigation::restore(local, state)
                .map(|panel| (panel, state.grant))
        });
        let grant = restored.as_ref().map(|(_, grant)| *grant);
        let same_source = self.0.get(&local).is_some_and(|old| {
            old.remote == remote
                && old.grant == grant
                && (grant.is_some() || old.root == root)
                && old.sender.ptr_eq(&Arc::downgrade(sender))
        });
        if same_source && same_kind {
            return None;
        }
        self.0.insert(
            local,
            Source {
                remote,
                root: root.to_owned(),
                sender: Arc::downgrade(sender),
                grant,
            },
        );
        Some(Box::new(restored.map_or_else(
            || ExplorerPanel::new(local, root.to_owned()),
            |(panel, _)| panel,
        )))
    }
    pub(crate) fn publish(&self, panel: &ExplorerPanel) {
        let Some(source) = self.0.get(&panel.id) else {
            return;
        };
        let (Some(sender), Some(grant)) = (source.sender.upgrade(), source.grant) else {
            return;
        };
        if !sender.epoch().is_active() {
            return;
        }
        let Some(state) = crate::remote::explorer_navigation::snapshot(panel, grant) else {
            return;
        };
        let message = ExplorerNavigation::ExplorerNavigation {
            surface_id: source.remote,
            state,
        };
        if let Ok(payload) = serde_json::to_vec(&message)
            && sender
                .send(OutFrame {
                    tag: tasty_ipc::stream::StreamTag::Control,
                    payload,
                })
                .is_err()
        {
            tracing::warn!("explorer navigation transport closed");
        }
    }
    pub(crate) fn remove(&mut self, local: u32) {
        self.0.remove(&local);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_navigation_echo_keeps_history_and_a_new_connection_restores_the_tabs() {
        let mut mirrors = MirrorExplorers::default();
        let (tx, rx) = tasty_remote::connection::channel();
        let root = Path::new("/remote");
        let initial = Navigation {
            grant: 4,
            active: 0,
            tabs: vec![("/remote".into(), "/remote/docs".into())],
        };
        let mut surface = mirrors
            .sync(33, 7, root, &tx, false, Some(initial))
            .unwrap();
        let panel = surface
            .as_any_mut()
            .downcast_mut::<ExplorerPanel>()
            .unwrap();
        panel.add_tab();
        panel.active_tab_mut().navigate_to("/remote/new".into());
        mirrors.publish(panel);
        let queued = rx.try_recv().unwrap();
        let ExplorerNavigation::ExplorerNavigation { surface_id, state } =
            serde_json::from_slice(&queued.frame.payload).unwrap();
        assert_eq!(surface_id, 7);
        assert_eq!(state.active, 1);
        assert_eq!(state.tabs[0].1, "/remote/docs");
        assert_eq!(state.tabs[1].1, "/remote/new");
        assert!(
            mirrors
                .sync(
                    33,
                    7,
                    Path::new("/remote/new"),
                    &tx,
                    true,
                    Some(state.clone())
                )
                .is_none()
        );
        tx.epoch().retire();
        mirrors.publish(panel);
        assert!(rx.try_recv().is_err());
        let (next, next_rx) = tasty_remote::connection::channel();
        let restored = mirrors.sync(33, 7, root, &next, true, Some(state)).unwrap();
        let panel = restored.as_any().downcast_ref::<ExplorerPanel>().unwrap();
        assert_eq!(panel.tabs.len(), 2);
        assert_eq!(panel.active_tab().root, Path::new("/remote/new"));
        drop(next);
        mirrors.publish(panel);
        assert!(matches!(
            next_rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn a_root_only_peer_never_receives_an_extension() {
        let mut mirrors = MirrorExplorers::default();
        let (tx, rx) = tasty_remote::connection::channel();
        let surface = mirrors
            .sync(33, 7, Path::new("/remote"), &tx, false, None)
            .unwrap();
        mirrors.publish(surface.as_any().downcast_ref::<ExplorerPanel>().unwrap());
        assert!(rx.try_recv().is_err());
    }
}
