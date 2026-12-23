//! An existing attach holder may be asked to offer its own resources.
//! The request carries no route. Only the dialer's local decision can start an offer.
use crate::adapters::ipc::handler::pipeline::params::read_int;
use crate::app::App;
use crate::request_runs::{self, RunState};
use crate::view::ui::View as _;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Weak,
    time::{Duration, Instant},
};
use tasty_approval::ApprovalId;
use tasty_ipc::{
    caller::CallerContext,
    remote_link::AttachTarget,
    stream::{OfferQuery, StreamControl, StreamFrame, StreamTag},
    stream_hub::{PushResult, StreamHub},
};
use tasty_remote::{connection::ConnectionEpoch, transport::AttachEndpoint};
const LIMIT: Duration = Duration::from_secs(60);

struct Outgoing {
    client: u32,
    binding: Weak<()>,
    since: Instant,
    action: OfferQuery,
}
struct Incoming {
    id: ApprovalId,
    request: u64,
    epoch: ConnectionEpoch,
    since: Instant,
    action: OfferQuery,
    choice: Option<bool>,
    remember: bool,
}
#[derive(Default)]
pub(crate) struct Broker {
    outgoing: HashMap<u64, Outgoing>,
    incoming: Option<Incoming>,
    trusted: std::collections::BTreeMap<String, tasty_remote::ssh::OfferKey>,
}

fn send(hub: &StreamHub, p: &Outgoing, request_id: u64, action: OfferQuery) -> Result<(), String> {
    let bytes = serde_json::to_vec(&StreamControl::RequestOffer { request_id, action })
        .map_err(|e| e.to_string())?;
    if hub.push_bound(
        p.client,
        &p.binding,
        StreamFrame::new(StreamTag::Control, bytes),
    ) != PushResult::Sent
    {
        return Err("connection no longer available".into());
    }
    Ok(())
}
/// 이 client에게 역점유 요청을 보낼 수 있는지. descriptor를 받기 전의 점유자는 아직 활성 holder가 아니다.
fn can_be_asked(occupancy: &crate::core::attach::OccupancyRegistry, client: u32) -> bool {
    occupancy.ready_workspace_holders().contains(&client)
}
impl Broker {
    /// 연결 하나에 보낸 목록 요청의 답을 `run`이 기다리게 한다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn wait_for_test(&mut self, run: u64, client: u32, binding: Weak<()>) {
        let sent = Outgoing {
            client,
            binding,
            since: Instant::now(),
            action: OfferQuery::List,
        };
        self.outgoing.insert(run, sent);
    }

    fn authorizes(&self, session: &tasty_remote::client_session::AttachClientSession) -> bool {
        matches!((&session.state.profile,&session.transport.offer_key),(Some(profile),Some(key)) if self.trusted.get(profile)==Some(key))
    }

    pub(crate) fn permissions(
        &mut self,
        args: &Value,
        caller: &CallerContext,
    ) -> Result<Value, String> {
        if !matches!(caller, CallerContext::Local { .. }) {
            return Err("local caller required".into());
        }
        if let Some(remove) = args.get("remove") {
            let profile = remove.as_str().ok_or("invalid profile")?;
            self.trusted.remove(profile);
        }
        Ok(json!({"profiles":self.trusted}))
    }

    pub(super) fn answer(&mut self, id: &ApprovalId, choice: &str) {
        if let Some(p) = self
            .incoming
            .as_mut()
            .filter(|p| p.id == *id && p.choice.is_none())
        {
            p.remember = choice == "trust_peer";
            p.choice = Some(choice == "allow_once" || p.remember);
        }
    }
    pub(crate) fn receive(&mut self, client: u32, reply: StreamControl, hub: &StreamHub) {
        let StreamControl::OfferReply {
            request_id,
            status,
            workspaces,
            terminals,
        } = reply
        else {
            return;
        };
        let Some(p) = self.outgoing.get(&request_id) else {
            return;
        };
        if p.client != client || !hub.matches_client_binding(client, &p.binding) {
            return;
        }
        let ok = match p.action {
            OfferQuery::List => status == "listed",
            _ => status == "offering",
        };
        let status = match status.as_str() {
            "listed" | "offering" | "denied" | "expired" | "unavailable" | "busy" => {
                status.as_str()
            }
            _ => "invalid reply",
        };
        self.outgoing.remove(&request_id);
        let extra = if ok && status == "listed" {
            json!({"workspaces":workspaces,"terminals":terminals})
        } else {
            Value::Null
        };
        request_runs::finish(
            request_id,
            if ok {
                RunState::Succeeded
            } else {
                RunState::Failed
            },
            status,
            extra,
        );
    }
    /// 상대의 답을 더 처리하지 않을 때, 답을 기다리던 요청을 결과를 모르는 것으로 끝낸다.
    pub(super) fn end_waiting(&mut self, reason: &str) {
        for (run, _) in self.outgoing.drain() {
            request_runs::finish(run, RunState::Unknown, reason, Value::Null);
        }
    }
    fn expire(&mut self, hub: &StreamHub) {
        self.outgoing.retain(|id, p| {
            if p.since.elapsed() < LIMIT + Duration::from_secs(5)
                && hub.matches_client_binding(p.client, &p.binding)
            {
                return true;
            }
            request_runs::finish(
                *id,
                RunState::Unknown,
                "request expired or connection ended",
                Value::Null,
            );
            false
        });
    }
}

impl App {
    pub(crate) fn request_offer(
        &mut self,
        args: &Value,
        caller: &CallerContext,
    ) -> Result<Value, String> {
        if !matches!(caller, CallerContext::Local { .. }) {
            return Err("local caller required".into());
        }
        let client = read_int::<u32>(args, "client")?.ok_or("client is required")?;
        let action = match (
            read_int::<u32>(args, "workspace_id")?,
            read_int::<u32>(args, "surface_id")?,
            read_int::<u64>(args, "cancel")?,
        ) {
            (None, None, None) => OfferQuery::List,
            (Some(id), None, None) => OfferQuery::Workspace { id },
            (None, Some(id), None) => OfferQuery::Terminal { id },
            (None, None, Some(id)) => {
                let p = self
                    .services
                    .requests
                    .outgoing
                    .get(&id)
                    .filter(|p| p.client == client)
                    .ok_or("request is not pending")?;
                send(&self.stream_hub, p, id, OfferQuery::Cancel)?;
                self.services.requests.outgoing.remove(&id);
                request_runs::finish(id, RunState::Cancelled, "withdrawal sent", Value::Null);
                return Ok(json!({"cancelled":id}));
            }
            _ => return Err("choose one target or cancel".into()),
        };
        if !self
            .engines
            .all_sessions()
            .any(|s| can_be_asked(&s.live.occupancy, client))
        {
            return Err("active workspace holder required".into());
        }
        if self
            .services
            .requests
            .outgoing
            .values()
            .any(|p| p.client == client)
        {
            return Err("request already pending".into());
        }
        let binding = self
            .stream_hub
            .client_binding(client)
            .ok_or("missing client")?;
        let pending = Outgoing {
            client,
            binding,
            since: Instant::now(),
            action,
        };
        let id = request_runs::begin(
            "remote.request_offer",
            request_runs::reader_of(caller),
            json!({"client":client}),
        );
        if let Err(e) = send(&self.stream_hub, &pending, id, action) {
            request_runs::forget(id);
            return Err(e);
        }
        self.services.requests.outgoing.insert(id, pending);
        Ok(json!({"run":id}))
    }
    pub(crate) fn poll_offer_queries(&mut self) {
        self.services.requests.expire(&self.stream_hub);
        for idx in 0..self.remote.sessions.len() {
            let messages = std::mem::take(&mut self.remote.sessions[idx].transport.offer_queries);
            for (id, action) in messages {
                self.ask_peer(idx, id, action);
            }
        }
        self.finish_peer_question();
    }
    fn ask_peer(&mut self, index: usize, request: u64, action: OfferQuery) {
        let session = &self.remote.sessions[index];
        let epoch = session.transport.frame_tx.epoch();
        if action == OfferQuery::Cancel {
            if let Some(p) = self
                .services
                .requests
                .incoming
                .as_mut()
                .filter(|p| p.epoch.same(&epoch) && p.request == request)
            {
                p.choice = Some(false);
            }
            return;
        }
        if session.transport.endpoint.is_none() || self.focused_window().is_none() {
            respond(session, request, "unavailable", vec![], vec![]);
            return;
        }
        if self.services.requests.incoming.is_some() || self.services.reverse_offer.is_some() {
            respond(session, request, "busy", vec![], vec![]);
            return;
        }
        if self.services.requests.authorizes(session) {
            self.services.requests.incoming = Some(Incoming {
                id: ApprovalId::generate(),
                request,
                epoch,
                since: Instant::now(),
                action,
                choice: Some(true),
                remember: false,
            });
            return;
        }
        let Some(req) = question(session, action) else {
            return;
        };
        let id = req.id.clone();
        let Ok(delta) = self.services.request_approval(req) else {
            respond(session, request, "unavailable", vec![], vec![]);
            return;
        };
        delta.record.detach(self.services.memory_access());
        self.services.requests.incoming = Some(Incoming {
            id,
            request,
            epoch,
            since: Instant::now(),
            action,
            choice: None,
            remember: false,
        });
        if let Some(main) = self.focused_window_mut() {
            main.state.approval_inbox.push(delta.change.record);
            crate::adapters::ui::popup::kinds::approval::dispatch_open(&mut main.state);
            main.mark_dirty();
        }
    }
    fn finish_peer_question(&mut self) {
        let Some(p) = self.services.requests.incoming.as_ref() else {
            return;
        };
        let session =
            self.remote.sessions.iter().find(|s| {
                s.transport.frame_tx.epoch().same(&p.epoch) && !s.transport.end.is_ending()
            });
        let expired = p.since.elapsed() >= LIMIT;
        let ended = self
            .services
            .approval_store
            .get(&p.id)
            .is_none_or(|r| r.state.is_terminal());
        if session.is_some() && !expired && !ended && p.choice.is_none() {
            return;
        }
        let Some(p) = self.services.requests.incoming.take() else {
            return;
        };
        if !ended && let Ok(delta) = self.services.cancel_approval(&p.id) {
            delta.record.detach(self.services.memory_access());
        }
        let Some(session) = session else {
            return;
        };
        if expired || p.choice != Some(true) {
            respond(
                session,
                p.request,
                if expired { "expired" } else { "denied" },
                vec![],
                vec![],
            );
            return;
        }
        if p.remember
            && let (Some(profile), Some(key)) =
                (&session.state.profile, &session.transport.offer_key)
        {
            self.services
                .requests
                .trusted
                .insert(profile.clone(), key.clone());
        }
        let target = match p.action {
            OfferQuery::List => {
                let mut ws = Vec::new();
                let mut terms = Vec::new();
                for engine in self.engines.all_sessions() {
                    for row in engine.core_state.local_workspaces() {
                        if row.remote_row.is_none() && !row.mirror {
                            ws.push(row.id);
                            terms.extend(
                                row.all_surface_ids()
                                    .into_iter()
                                    .filter(|id| engine.runtime.terminals.contains(*id)),
                            );
                        }
                    }
                }
                respond(session, p.request, "listed", ws, terms);
                return;
            }
            OfferQuery::Terminal { id } => AttachTarget::Surface(id),
            OfferQuery::Workspace { id } => AttachTarget::Workspace(id),
            OfferQuery::Cancel => return,
        };
        let Some(endpoint) = session.transport.endpoint.clone() else {
            return;
        };
        let route = AttachEndpoint::reuse(endpoint, session.state.bulk_port);
        let started = self
            .start_workspace_offer(target, route, None, None, self.reconnect_window())
            .is_ok();
        respond(
            session,
            p.request,
            if started { "offering" } else { "unavailable" },
            vec![],
            vec![],
        );
    }
}
fn respond(
    session: &tasty_remote::client_session::AttachClientSession,
    request_id: u64,
    status: &str,
    workspaces: Vec<u32>,
    terminals: Vec<u32>,
) {
    if let Ok(bytes) = serde_json::to_vec(&StreamControl::OfferReply {
        request_id,
        status: status.into(),
        workspaces,
        terminals,
    }) && session.send_frame(StreamTag::Control, bytes).is_err()
    {
        tracing::warn!("offer reply channel closed");
    }
}

pub(super) fn enqueue(
    session: &mut tasty_remote::client_session::AttachClientSession,
    id: u64,
    action: OfferQuery,
) {
    if session.transport.offer_queries.len() < 16 {
        session.transport.offer_queries.push((id, action));
    }
}
fn question(
    session: &tasty_remote::client_session::AttachClientSession,
    action: OfferQuery,
) -> Option<tasty_approval::ApprovalRequest> {
    let mut req = super::offers::request("", LIMIT);
    req.title = crate::i18n::t("attach.request_offer_title").into();
    req.body = Some(match action {
        OfferQuery::Workspace { id } => {
            crate::i18n::t_fmt("attach.request_offer_workspace", &id.to_string())
        }
        OfferQuery::Terminal { id } => {
            crate::i18n::t_fmt("attach.request_offer_terminal", &id.to_string())
        }
        OfferQuery::List => crate::i18n::t("attach.request_offer_list").into(),
        OfferQuery::Cancel => return None,
    });
    if let Some(profile) = &session.state.profile
        && let Some(body) = &mut req.body
    {
        body.push_str(&format!("\n{profile}"));
    }
    if let (Some(_), Some(key)) = (&session.state.profile, &session.transport.offer_key) {
        if let Some(body) = &mut req.body {
            body.push_str(&format!(
                " · {} · {}\n{}",
                key.destination,
                key.fingerprint,
                crate::i18n::t("attach.request_offer_warning")
            ));
        }
        req.choices.push(tasty_approval::ApprovalChoice {
            key: "trust_peer".into(),
            label: crate::i18n::t("attach.request_offer_trust").into(),
            destructive: true,
        });
    }
    Some(req)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn peer() -> tasty_remote::client_session::AttachClientSession {
        crate::app::attach::attach_client::tests::test_session(22, HashMap::new())
    }
    /// 첫 Control은 `attached_workspace`여야 하므로 descriptor를 받기 전의 점유자에게는 묻지 않는다.
    #[test]
    fn a_holder_still_waiting_for_its_descriptor_is_not_asked() {
        let mut occupancy = crate::core::attach::OccupancyRegistry::new();
        let grant = occupancy
            .acquire_workspace(1, &[10], &[10], 7)
            .unwrap()
            .granted_seq;
        occupancy.set_attachment_ready(7, grant, false);
        assert!(!can_be_asked(&occupancy, 7));
        occupancy.set_attachment_ready(7, grant, true);
        assert!(can_be_asked(&occupancy, 7));
        assert!(!can_be_asked(&occupancy, 8));
    }
    #[test]
    fn unverified_peers_cannot_register_when_approving() {
        let session = peer();
        let prompt = question(&session, OfferQuery::List).unwrap();
        assert!(
            prompt
                .choices
                .iter()
                .all(|choice| choice.key != "trust_peer")
        );
        assert_eq!(prompt.default_choice.as_deref(), Some("deny"));
    }
    #[test]
    fn changing_host_key_or_profile_never_inherits_the_approval() {
        let mut session = peer();
        session.state.profile = Some("fixture".into());
        let key = tasty_remote::ssh::OfferKey {
            destination: "user@host".into(),
            port: Some(22),
            fingerprint: "SHA256:fixture".into(),
        };
        session.transport.offer_key = Some(key.clone());
        let prompt = question(&session, OfferQuery::Terminal { id: 90 }).unwrap();
        assert!(
            prompt
                .choices
                .iter()
                .any(|choice| choice.key == "trust_peer")
        );
        let mut broker = Broker::default();
        broker.trusted.insert("fixture".into(), key.clone());
        assert!(broker.authorizes(&session));
        session.state.profile = Some("different".into());
        assert!(!broker.authorizes(&session));
        session.state.profile = Some("fixture".into());
        session
            .transport
            .offer_key
            .as_mut()
            .unwrap()
            .fingerprint
            .push('x');
        assert!(!broker.authorizes(&session));
        session.transport.offer_key = None;
        assert!(!broker.authorizes(&session));
    }
}
