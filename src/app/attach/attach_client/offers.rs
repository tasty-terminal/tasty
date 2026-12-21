//! A reverse link is accepted only by the local popup response. The IPC
//! approval store alone cannot authorize an incoming connection.
use super::pending::PendingMirrorInstall;
use crate::app::{App, services::AppServices};
use crate::i18n::t;
use crate::ports::ipc_server::OfferEvent;
use crate::view::ui::View as _;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tasty_approval::{ApprovalChoice, ApprovalId, ApprovalRequest, Requester, Severity};
use tasty_ipc::remote_link::RoleProposal;
use tasty_remote::transport::PreparedConnection;

const LIMIT: Duration = Duration::from_secs(60);

pub(crate) struct Prompt {
    id: ApprovalId,
    started: Instant,
    proposal: RoleProposal,
}

#[derive(PartialEq, Eq)]
struct OfferKey {
    device: String,
    instance: String,
    target: tasty_ipc::remote_link::AttachTarget,
}

pub(crate) struct ReverseMirror {
    key: OfferKey,
    waiting: Option<Instant>,
}

pub(crate) struct Incoming {
    key: OfferKey,
    previous: Option<u32>,
    target: PendingMirrorInstall,
    result: mpsc::Receiver<anyhow::Result<PreparedConnection>>,
}

pub(crate) fn answer(core: &mut AppServices, id: &ApprovalId, choice: &str) {
    core.requests.answer(id, choice);
    if core
        .reverse_offer
        .as_ref()
        .is_none_or(|prompt| prompt.id != *id)
    {
        return;
    }
    if let Some(prompt) = core.reverse_offer.take() {
        if choice == "allow_once" && prompt.started.elapsed() < LIMIT {
            prompt.proposal.accept();
        } else {
            prompt.proposal.refuse();
        }
    }
}

pub(super) fn request(device: &str, remaining: Duration) -> ApprovalRequest {
    ApprovalRequest {
        id: ApprovalId::generate(),
        requester: Requester::User,
        workspace_id: None,
        surface_id: None,
        title: t("attach.offer_title").to_string(),
        body: Some(crate::i18n::t_fmt("attach.offer_body", device)),
        choices: vec![
            ApprovalChoice {
                key: "deny".into(),
                label: t("attach.offer_deny").to_string(),
                destructive: false,
            },
            ApprovalChoice {
                key: "allow_once".into(),
                label: t("attach.offer_allow").to_string(),
                destructive: false,
            },
        ],
        default_choice: Some("deny".into()),
        timeout_ms: Some(remaining.as_millis().max(1) as u64),
        severity: Severity::Warn,
        created_at: 0,
        metadata: serde_json::Value::Null,
        host_elevation: None,
    }
}

impl ReverseMirror {
    fn leaves_placeholder(&self) -> bool {
        matches!(
            self.key.target,
            tasty_ipc::remote_link::AttachTarget::Surface(_)
        )
    }
}

impl App {
    pub(super) fn hold_incoming_mirror(&mut self, index: usize) -> bool {
        let workspace = self.remote.sessions[index].state.local_workspace;
        let immediate = self.reconnect_window().is_zero();
        let Some(mirror) = self.hub.reverse_mirrors.get_mut(&workspace) else {
            return false;
        };
        if immediate && !mirror.leaves_placeholder() {
            return false;
        }
        mirror.waiting = Some(Instant::now());
        self.enter_reconnecting(index);
        if immediate {
            self.remote.sessions[index].state.phase =
                tasty_remote::client_session::SessionState::Disconnected;
        }
        true
    }

    fn expire_incoming_mirrors(&mut self) {
        if self.hub.reverse_mirrors.is_empty() {
            return;
        }
        let window = self.reconnect_window();
        let mut expired = Vec::new();
        self.hub.reverse_mirrors.retain(|ws, mirror| {
            let Some(index) = self
                .remote
                .sessions
                .iter()
                .position(|s| s.state.local_workspace == *ws)
            else {
                return false;
            };
            if mirror
                .waiting
                .is_some_and(|start| start.elapsed() >= window)
            {
                if mirror.leaves_placeholder() {
                    // A fresh offer may reuse this location only after another approval.
                    self.remote.sessions[index].state.phase =
                        tasty_remote::client_session::SessionState::Disconnected;
                    return true;
                }
                expired.push(index);
                return false;
            }
            true
        });
        if !expired.is_empty() {
            self.end_sessions(&expired, &[]);
        }
    }

    fn expire_reverse_prompt(&mut self) {
        if let Some(prompt) = &self.services.reverse_offer {
            let ended = self
                .services
                .approval_store
                .get(&prompt.id)
                .is_none_or(|r| r.state.is_terminal());
            if ended || prompt.started.elapsed() >= LIMIT {
                let id = prompt.id.clone();
                self.services.reverse_offer = None;
                if !ended && let Ok(delta) = self.services.cancel_approval(&id) {
                    delta.record.detach(self.services.memory_access());
                }
            }
        }
    }
    fn install_reverse_connection(&mut self) {
        if let Some(incoming) = self.hub.reverse_connection.take() {
            match incoming.result.try_recv() {
                Ok(Ok(prepared)) if self.mirror_install_target_is_current(&incoming.target) => {
                    if let Some(local) = incoming.previous {
                        if let Some(index) = self
                            .remote
                            .sessions
                            .iter()
                            .position(|s| s.state.local_workspace == local)
                            && self
                                .hub
                                .reverse_mirrors
                                .get(&local)
                                .is_some_and(|m| m.key == incoming.key && m.waiting.is_some())
                        {
                            match self.install_reconnected_mirror(index, &incoming.target, prepared)
                            {
                                Ok(()) => {
                                    if let Some(m) = self.hub.reverse_mirrors.get_mut(&local) {
                                        m.waiting = None;
                                    }
                                }
                                Err(error) => {
                                    tracing::warn!(%error,"reverse workspace resume failed")
                                }
                            }
                        }
                    } else {
                        match self.install_new_mirror(&incoming.target, prepared) {
                            Ok(local) => {
                                self.hub.reverse_mirrors.insert(
                                    local,
                                    ReverseMirror {
                                        key: incoming.key,
                                        waiting: None,
                                    },
                                );
                            }
                            Err(error) => {
                                tracing::warn!(%error,"reverse workspace installation failed")
                            }
                        }
                    }
                }
                Ok(Err(error)) => tracing::warn!(%error,"reverse workspace handshake failed"),
                Err(mpsc::TryRecvError::Empty) => self.hub.reverse_connection = Some(incoming),
                _ => {}
            }
        }
    }

    pub(crate) fn poll_reverse_offers(&mut self) {
        self.expire_incoming_mirrors();
        self.expire_reverse_prompt();
        self.install_reverse_connection();
        for _ in 0..4 {
            let Some(event) = self
                .hub
                .ipc_server
                .as_ref()
                .and_then(|ipc| ipc.next_offer())
            else {
                break;
            };
            if self.hub.reverse_connection.is_some() {
                continue;
            }
            match event {
                OfferEvent::Ask(started, proposal) => {
                    let Some(remaining) = LIMIT.checked_sub(started.elapsed()) else {
                        continue;
                    };
                    if self.services.reverse_offer.is_some() || self.focused_window().is_none() {
                        continue;
                    }
                    let req = request(&proposal.peer().device_id().to_string(), remaining);
                    let id = req.id.clone();
                    let Ok(delta) = self.services.request_approval(req) else {
                        continue;
                    };
                    delta.record.detach(self.services.memory_access());
                    self.services.reverse_offer = Some(Prompt {
                        id,
                        started,
                        proposal,
                    });
                    if let Some(main) = self.focused_window_mut() {
                        main.state.approval_inbox.push(delta.change.record);
                        crate::adapters::ui::popup::kinds::approval::dispatch_open(&mut main.state);
                        main.mark_dirty();
                    }
                }
                OfferEvent::Accepted(link) => {
                    let Ok(target) = tasty_ipc::remote_link::AttachTarget::parse(link.ext()) else {
                        continue;
                    };
                    let key = OfferKey {
                        device: link.peer().device_id().to_string(),
                        instance: link.peer().instance_id().to_owned(),
                        target,
                    };
                    let previous = self
                        .hub
                        .reverse_mirrors
                        .iter()
                        .find_map(|(&id, m)| (m.key == key).then_some((id, m.waiting)));
                    if matches!(previous, Some((_, None))) {
                        continue;
                    }
                    let previous = previous.map(|(id, _)| id);
                    let old = previous.and_then(|id| {
                        self.remote
                            .sessions
                            .iter()
                            .position(|s| s.state.local_workspace == id)
                    });
                    let Ok(target) = self.mirror_install_target(None, None, old, false) else {
                        continue;
                    };
                    let heartbeat = self.services.attach_heartbeat.get();
                    let wake = self.attach_client_wake.waker();
                    let (tx, result) = mpsc::sync_channel(1);
                    let worker = std::thread::Builder::new()
                        .name("reverse-workspace".into())
                        .spawn(move || {
                            let prepared = PreparedConnection::from_offer(
                                *link,
                                wake.clone(),
                                super::wire::mirror_event_from_control,
                                heartbeat,
                            );
                            if tx.send(prepared).is_ok() {
                                wake();
                            }
                        });
                    if worker.is_ok() {
                        self.hub.reverse_connection = Some(Incoming {
                            key,
                            previous,
                            target,
                            result,
                        });
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reverse_prompt_defaults_to_refusal_and_has_no_elevation() {
        let req = request("device-id", Duration::from_secs(59));
        assert_eq!(req.timeout_ms, Some(59000));
        assert_eq!(req.default_choice.as_deref(), Some("deny"));
        assert!(req.body.unwrap().contains("device-id"));
        assert!(req.host_elevation.is_none());
    }
}
