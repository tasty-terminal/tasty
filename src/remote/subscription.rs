//! Engine-owned attach receivers. No forwarding thread outlives its grant or physical terminal.
use crate::runtime::engine::engine_access::EngineMut;
use std::sync::Weak;
use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag, encode_mux};
use tasty_ipc::stream_hub::{PushResult, ReceiptedPaste, StreamHub};

use tasty_attach_host::terminal::TerminalHost;
impl TerminalHost for crate::runtime::terminals::terminal_store::TerminalStore {
    type Generation = tasty_terminal::ResourceGeneration;
    type Subscription = tasty_terminal::AttachStreamSubscription;
    fn generation(&self, id: u32) -> Option<Self::Generation> {
        self.generation(id)
    }
    fn subscribe(&mut self, id: u32) -> Option<(Self::Generation, Self::Subscription)> {
        let terminal = self.get_mut(id)?;
        Some((
            terminal.resource_generation(),
            terminal.snapshot_and_stream(),
        ))
    }
    fn write(&mut self, id: u32, bytes: &[u8]) -> bool {
        let Some(terminal) = self.get_mut(id) else {
            return false;
        };
        terminal.send_bytes(bytes);
        true
    }
    fn resize(&mut self, id: u32, cols: usize, rows: usize) -> bool {
        self.resize_for_attach(id, cols, rows)
    }
}

pub(crate) struct Subscription {
    surface: u32,
    client: u32,
    grant: u64,
    generation: tasty_terminal::ResourceGeneration,
    binding: Weak<()>,
    hub: StreamHub,
    mux: bool,
    events: tasty_terminal::AttachEventReceiver,
    /// Receipted paste target token, announced with `StreamControl::InputTarget` to a connection
    /// that opted in ([`StreamHub::announce_input_target`]). A new
    /// subscription for the same surface (terminal replaced, re-attach) gets a new token, so a
    /// token from an earlier subscription no longer matches.
    token: u64,
}

/// Tokens only need to differ between subscriptions; one counter for the process keeps them
/// distinct across engines as well.
static NEXT_INPUT_TARGET_TOKEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
impl Subscription {
    /// 이 구독이 지금 출력을 보낼 수 있는지: 같은 holder의 ready grant, 같은 터미널 세대, 같은 연결.
    fn is_current(
        &self,
        grant: Option<&crate::core::attach::AttachLock>,
        terminals: &crate::runtime::terminals::terminal_store::TerminalStore,
    ) -> bool {
        self.owns_stream(grant)
            && TerminalHost::generation(terminals, self.surface) == Some(self.generation)
    }

    fn owns_stream(&self, grant: Option<&crate::core::attach::AttachLock>) -> bool {
        grant.is_some_and(|grant| {
            grant.ready && grant.holder == self.client && grant.granted_seq == self.grant
        }) && self.hub.matches_client_binding(self.client, &self.binding)
    }
}

impl EngineMut<'_> {
    pub(super) fn holds_offered_terminal(&self, client: u32, surface: u32) -> bool {
        self.remote
            .host
            .attach_subscriptions
            .get(&(surface, client))
            .is_some_and(|sub| {
                sub.hub.offered_surface(client) == Some(surface)
                    && sub.is_current(
                        self.live.occupancy.surface_lock(surface).as_ref(),
                        &self.runtime.terminals,
                    )
            })
    }

    pub(crate) fn subscribe_terminal(
        &mut self,
        surface: u32,
        client: u32,
        hub: &StreamHub,
        mux: bool,
        announce: bool,
    ) {
        let Some(binding) = hub.client_binding(client) else {
            return;
        };
        let Some((_, grant)) = self
            .live
            .occupancy
            .locks_snapshot()
            .into_iter()
            .find(|(id, grant)| *id == surface && grant.holder == client && grant.ready)
        else {
            return;
        };
        if self.remote.host.attach_subscriptions.len() >= 1024
            && !self
                .remote
                .host
                .attach_subscriptions
                .contains_key(&(surface, client))
        {
            tracing::warn!(surface, client, "attach subscription capacity exhausted");
            hub.unregister_bound(client, &binding);
            return;
        }
        self.install_terminal_subscription(
            (surface, client),
            grant.granted_seq,
            hub,
            binding,
            mux,
            announce,
        );
    }

    fn install_terminal_subscription(
        &mut self,
        (surface, client): (u32, u32),
        grant: u64,
        hub: &StreamHub,
        binding: Weak<()>,
        mux: bool,
        announce: bool,
    ) {
        let Some((generation, subscription)) = self.runtime.terminals.subscribe(surface) else {
            return;
        };
        let tasty_terminal::AttachStreamSubscription {
            snapshot,
            cols,
            rows,
            events,
        } = subscription;
        events.set_effects_owner(hub.accepts_terminal_effects(client));
        let single = hub.offered_surface(client) == Some(surface);
        let mux = mux || single;
        if announce {
            let descriptor = if single {
                serde_json::json!({"event":"attached_workspace","workspace_id":surface,"name":format!("#{surface}"),"tree":{
                    "id":surface, "focused_pane":1,
                    "panes":[{"id":1,"tabs":[{"id":1,"active":true,"name":format!("#{surface}"),
                        "focused_surface":surface,"layout":{"type":"Leaf","id":surface,"kind":"terminal"}}]}]
                },
                    "surfaces":[{"role":"terminal","remote_id":surface,"cols":cols,"rows":rows}]})
            } else {
                serde_json::json!({"event":"attached","surface_id":surface,"cols":cols,"rows":rows})
            };
            if hub.push_bound(
                client,
                &binding,
                StreamFrame::new(
                    StreamTag::Control,
                    serde_json::to_vec(&descriptor).unwrap_or_default(),
                ),
            ) != PushResult::Sent
            {
                hub.unregister_bound(client, &binding);
                return;
            }
        }
        let payload = if mux {
            encode_mux(surface, &snapshot)
        } else {
            snapshot
        };
        if hub.push_bound(client, &binding, StreamFrame::new(StreamTag::Data, payload))
            != PushResult::Sent
        {
            hub.unregister_bound(client, &binding);
            return;
        }
        // After the snapshot, so the token never precedes the attach descriptor. A connection that
        // did not opt in gets no frame here and is never dropped for it.
        let token = NEXT_INPUT_TARGET_TOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !hub.announce_input_target(client, &binding, surface, token) {
            return;
        }
        self.remote.host.attach_subscriptions.insert(
            (surface, client),
            Subscription {
                surface,
                client,
                grant,
                generation,
                binding,
                hub: hub.clone(),
                mux,
                events,
                token,
            },
        );
    }

    /// Whether this engine holds the subscription a receipted paste names. Picks the engine
    /// that answers the request; [`admit_receipted_paste`] then decides the result.
    /// Only the GUI host has several engines to choose from.
    #[cfg(any(feature = "gui", test))]
    pub(crate) fn has_input_target(&self, surface: u32, client: u32) -> bool {
        self.remote
            .host
            .attach_subscriptions
            .contains_key(&(surface, client))
    }

    /// Announces the tokens of this connection's current subscriptions once it opts in to
    /// receipted pastes. A subscription the output poll would drop (grant, terminal generation, or
    /// connection no longer current) is skipped and left for that poll to remove. Stops when the
    /// connection ends because a token could not be queued.
    pub(crate) fn announce_input_targets(&self, client: u32, hub: &StreamHub) {
        let occupancy = &self.live.occupancy;
        let terminals = &self.runtime.terminals;
        let subscriptions = self.remote.host.attach_subscriptions.values();
        for subscription in subscriptions.filter(|subscription| {
            subscription.client == client
                && subscription.is_current(
                    occupancy.surface_lock(subscription.surface).as_ref(),
                    terminals,
                )
        }) {
            if !hub.announce_input_target(
                client,
                &subscription.binding,
                subscription.surface,
                subscription.token,
            ) {
                return;
            }
        }
    }

    /// Steps 2 to 4 of [`admit_receipted_paste`] for the engine that holds the named subscription.
    fn admit_subscribed_paste(
        &mut self,
        client: u32,
        paste: &ReceiptedPaste,
    ) -> Result<(), &'static str> {
        use tasty_ipc::stream::{
            INPUT_RECEIPT_INPUT_CLOSED, INPUT_RECEIPT_NOT_HOLDER, INPUT_RECEIPT_TARGET_RETIRED,
        };
        let surface = paste.surface_id;
        let Some(subscription) = self
            .remote
            .host
            .attach_subscriptions
            .get(&(surface, client))
            .filter(|subscription| subscription.token == paste.target_token)
        else {
            return Err(INPUT_RECEIPT_TARGET_RETIRED);
        };
        let occupancy = &self.live.occupancy;
        // The token belongs to this grant, terminal generation, and connection; the output poll
        // drops the subscription once any of them changes, so the target is gone before holder
        // checks apply.
        if !subscription.is_current(
            occupancy.surface_lock(surface).as_ref(),
            &self.runtime.terminals,
        ) {
            return Err(INPUT_RECEIPT_TARGET_RETIRED);
        }
        let holder = if occupancy.client_holds_workspace(client) {
            occupancy.workspace_of_surface(surface).is_some_and(|ws| {
                occupancy.workspace_attachment_ready(ws)
                    && occupancy.workspace_holder(ws) == Some(client)
            })
        } else {
            occupancy.surface_held_by(client) == Some(surface)
        };
        if !holder {
            return Err(INPUT_RECEIPT_NOT_HOLDER);
        }
        self.runtime
            .terminals
            .get_mut(surface)
            .ok_or(INPUT_RECEIPT_TARGET_RETIRED)?
            .try_send_paste_with_ack(&paste.path)
            .map(drop)
            .map_err(|_| INPUT_RECEIPT_INPUT_CLOSED)
    }

    pub(crate) fn poll_attach_subscriptions(&mut self) {
        self.poll_html_transfers();
        let grants: std::collections::HashMap<_, _> =
            self.live.occupancy.locks_snapshot().into_iter().collect();
        let mut budget = 128usize;
        let mut byte_budget = 1024 * 1024usize;
        let mut needs_poll = false;
        for (key, mut subscription) in std::mem::take(&mut self.remote.host.attach_subscriptions) {
            if !subscription.owns_stream(grants.get(&subscription.surface)) {
                continue;
            }
            if !self
                .runtime
                .terminals
                .matches_generation(subscription.surface, subscription.generation)
            {
                // Workspace taps follow the committed structure delta. A single surface
                // keeps its original connection and grant but needs a fresh snapshot and token.
                if !subscription.mux {
                    self.install_terminal_subscription(
                        key,
                        subscription.grant,
                        &subscription.hub,
                        subscription.binding,
                        false,
                        false,
                    );
                }
                continue;
            }
            // 처리권은 여기서만 바뀐다. 선언 전 구간과 구독이 끊긴 뒤에는 서버가 효과를 낸다.
            subscription.events.set_effects_owner(
                subscription
                    .hub
                    .accepts_terminal_effects(subscription.client),
            );
            let mut keep = true;
            while budget != 0 && byte_budget != 0 {
                let event = match subscription.events.try_recv() {
                    Ok(event) => event,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        keep = false;
                        break;
                    }
                };
                budget -= 1;
                let bytes = match &event {
                    tasty_terminal::AttachEvent::Output(bytes) => bytes.len(),
                    _ => 32,
                };
                byte_budget = byte_budget.saturating_sub(bytes);
                let frame = match event {
                    tasty_terminal::AttachEvent::Output(bytes) => StreamFrame::new(
                        StreamTag::Data,
                        if subscription.mux {
                            encode_mux(subscription.surface, &bytes)
                        } else {
                            bytes
                        },
                    ),
                    tasty_terminal::AttachEvent::Resize { cols, rows } => StreamFrame::new(
                        StreamTag::Control,
                        serde_json::to_vec(&StreamControl::Resize {
                            surface_id: subscription.surface,
                            cols,
                            rows,
                        })
                        .unwrap_or_default(),
                    ),
                    tasty_terminal::AttachEvent::ResizeRedraw => StreamFrame::new(
                        StreamTag::Control,
                        serde_json::to_vec(&StreamControl::ResizeRedraw {
                            surface_id: subscription.surface,
                        })
                        .unwrap_or_default(),
                    ),
                    tasty_terminal::AttachEvent::Loss => {
                        // Loss-aware clients resnapshot; older clients still observe the forced EOF.
                        subscription.hub.push_bound(
                            subscription.client,
                            &subscription.binding,
                            StreamFrame::new(
                                StreamTag::Control,
                                serde_json::to_vec(&StreamControl::Loss { frames: 1 })
                                    .unwrap_or_default(),
                            ),
                        );
                        subscription
                            .hub
                            .unregister_bound(subscription.client, &subscription.binding);
                        keep = false;
                        break;
                    }
                };
                if matches!(
                    subscription
                        .hub
                        .push_bound(subscription.client, &subscription.binding, frame),
                    PushResult::Unknown | PushResult::Disconnected
                ) {
                    keep = false;
                    break;
                }
            }
            if keep {
                self.remote
                    .host
                    .attach_subscriptions
                    .insert(key, subscription);
                needs_poll |= budget == 0 || byte_budget == 0;
            }
        }
        if needs_poll {
            (self.runtime.waker)();
        }
    }
}

/// The admission result of one receipted paste, shared by the GUI and headless loops so the same
/// request gets the same reason. Checked in order: the connection opted in (`unsupported`), the
/// token names its subscription and that subscription's grant, terminal generation, and connection
/// are still current (`target_retired`), the connection passes the attach input holder and
/// readiness checks (`not_holder`), the terminal input took the write (`input_closed`). The write
/// wraps `path` in the bracketed paste mode read under the same terminal lock. `engine` is the
/// engine holding the subscription the request names, if any.
pub(crate) fn admit_receipted_paste(
    hub: &StreamHub,
    client: u32,
    engine: Option<&mut EngineMut<'_>>,
    paste: &ReceiptedPaste,
) -> Result<(), &'static str> {
    if !hub.accepts_input_receipt(client) {
        return Err(tasty_ipc::stream::INPUT_RECEIPT_UNSUPPORTED);
    }
    engine.map_or(
        Err(tasty_ipc::stream::INPUT_RECEIPT_TARGET_RETIRED),
        |engine| engine.admit_subscribed_paste(client, paste),
    )
}

#[cfg(test)]
#[path = "tests/subscription_tests.rs"]
pub(crate) mod tests;
