//! Apply one bounded inbound batch in the same order on every host.
use crate::stream::{StreamFrame, StreamTag};
use crate::stream_hub::{PumpOutcome, StreamHub};
use tasty_attach_protocol::AttachOptions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Surface(u32),
    Workspace(u32),
}

pub trait HostRouter {
    fn mark_disconnected(&mut self, clients: &[u32]);
    /// False means no local engine owns this target. A surface target always comes with default options.
    fn begin(
        &mut self,
        client: u32,
        target: Target,
        options: AttachOptions,
        hub: &StreamHub,
    ) -> bool;
    fn input(&mut self, outcome: &mut PumpOutcome, hub: &StreamHub);
    fn forward(&mut self, outcome: &mut PumpOutcome, hub: &StreamHub);
    fn mesh(&mut self, outcome: &mut PumpOutcome, hub: &StreamHub);
    fn content(&mut self, outcome: &mut PumpOutcome, hub: &StreamHub);
    fn release(&mut self, clients: &[u32]);
}

pub fn reject_attach(hub: &StreamHub, client_id: u32, reason: &str, holder: Option<u32>) {
    let msg = serde_json::json!({"event":"attach_error","reason":reason,"holder":holder});
    let frame = StreamFrame::new(
        StreamTag::Control,
        serde_json::to_vec(&msg).unwrap_or_default(),
    );
    let _ = hub.push(client_id, frame); // Rejection is best effort once the peer has disconnected.
    let _ = hub.push(client_id, StreamFrame::new(StreamTag::Detach, Vec::new())); // Hub owns loss and disconnect handling.
}

pub fn apply(router: &mut impl HostRouter, hub: &StreamHub, outcome: &mut PumpOutcome) {
    // The old grant is reclaimable at admission, but earlier input still
    // needs its mapping unless a new client actually took over.
    router.mark_disconnected(&outcome.disconnected);
    for (client, surface) in outcome.attach_requests.drain(..) {
        if !router.begin(
            client,
            Target::Surface(surface),
            AttachOptions::default(),
            hub,
        ) {
            reject_attach(hub, client, "not_found", None);
        }
    }
    for (client, workspace, options) in outcome.workspace_attach_requests.drain(..) {
        if !router.begin(client, Target::Workspace(workspace), options, hub) {
            reject_attach(hub, client, "workspace_not_found", None);
        }
    }
    router.input(outcome, hub);
    router.forward(outcome, hub);
    router.mesh(outcome, hub);
    router.content(outcome, hub);
    if !outcome.disconnected.is_empty() {
        router.release(&outcome.disconnected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Probe(Vec<&'static str>);

    impl HostRouter for Probe {
        fn mark_disconnected(&mut self, clients: &[u32]) {
            assert_eq!(clients, &[3]);
            self.0.push("mark");
        }
        fn begin(&mut self, _: u32, target: Target, options: AttachOptions, _: &StreamHub) -> bool {
            assert_eq!(options.yields, matches!(target, Target::Workspace(_)));
            self.0.push(match target {
                Target::Surface(_) => "surface",
                Target::Workspace(_) => "workspace",
            });
            true
        }
        fn input(&mut self, _: &mut PumpOutcome, _: &StreamHub) {
            self.0.push("input");
        }
        fn forward(&mut self, _: &mut PumpOutcome, _: &StreamHub) {
            self.0.push("forward");
        }
        fn mesh(&mut self, _: &mut PumpOutcome, _: &StreamHub) {
            self.0.push("mesh");
        }
        fn content(&mut self, batch: &mut PumpOutcome, _: &StreamHub) {
            assert_eq!(batch.disconnected, [3]);
            self.0.push("content");
        }
        fn release(&mut self, clients: &[u32]) {
            assert_eq!(clients, &[3]);
            self.0.push("release");
        }
    }

    #[test]
    fn both_hosts_mark_before_admission_and_release_after_input_and_content() {
        let mut router = Probe::default();
        let mut batch = PumpOutcome::default();
        batch.disconnected.push(3);
        batch.attach_requests.push((4, 5));
        batch.workspace_attach_requests.push((
            6,
            7,
            AttachOptions {
                yields: true,
                ..AttachOptions::default()
            },
        ));
        apply(&mut router, &StreamHub::new(), &mut batch);
        assert_eq!(
            router.0,
            [
                "mark",
                "surface",
                "workspace",
                "input",
                "forward",
                "mesh",
                "content",
                "release"
            ]
        );
    }
}
