//! Drive both directions of graph queries on existing registrations.
use crate::{
    app::App,
    remote::graph_hop::{self as hops, Peer},
};
use tasty_remote::client_session::OutFrame;

impl App {
    pub(crate) fn pump_graph_hops(&mut self) {
        hops::mirrors::sync(&self.remote.sessions);
        let hub = self.stream_hub.clone();
        let requests = hops::take_requests();
        if !requests.is_empty() {
            let world =
                hops::world::World::capture(self.engines.graph_sessions().map(|s| s.as_ref()));
            for (peer, id, depth, query) in requests {
                if !self.any_engine(|engine| {
                    hops::answer(engine, peer, id, &query, depth, &hub, &world)
                }) {
                    hops::missing(peer, id);
                }
            }
        }
        let memory = self.services.memory_access().clone();
        let cards = self.services.tasks.cards();
        let wake = self.stream_wake.waker();
        for (peer, id, workspace) in hops::workflows::requests() {
            let request = (peer, id, workspace);
            if !self.any_engine(|engine| {
                hops::workflows::poll(engine, &memory, &cards, &hub, &wake, request)
            }) {
                hops::workflows::fail(peer, id, tasty_ipc::graph_hop::Gap::Gone);
            }
        }
        for (peer, msg) in hops::take_output(&hub) {
            match peer {
                Peer::Holder(..) => hops::send_holder(&hub, peer, msg),
                Peer::Mirror(ws, _) => {
                    let Some(session) = self.remote.sessions.iter().find(|s| {
                        s.state.local_workspace == ws
                            && hops::mirrors::peer_of(ws, &s.transport.frame_tx.epoch())
                                == Some(peer)
                    }) else {
                        continue;
                    };
                    if let Ok(payload) = hops::encode(msg)
                        && session
                            .transport
                            .frame_tx
                            .send(OutFrame {
                                tag: tasty_ipc::stream::StreamTag::Control,
                                payload,
                            })
                            .is_err()
                    {
                        tracing::debug!(ws, "graph hop stream retired");
                    }
                }
            }
        }
    }
}
