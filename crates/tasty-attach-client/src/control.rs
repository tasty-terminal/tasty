//! Session events shared by terminal-only and graphical clients.
use crate::transport_end::EndReason;
use tasty_attach_protocol::{ForceDetachNotice, StreamControl};

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    End(EndReason),
    Loss(u64),
    InputProcessed(u64),
    Consumed,
    Other,
}

/// A desktop adapter can consume its own typed controls without a second
/// deserialization. Unknown payloads still reach the host's legacy decoders.
pub fn classify(payload: &[u8], consume: impl FnOnce(&StreamControl) -> bool) -> Event {
    if let Some(notice) = tasty_attach_protocol::force_detach_notice(payload) {
        return Event::End(match notice {
            ForceDetachNotice::Final => EndReason::Forced,
            ForceDetachNotice::WorkspaceGone => EndReason::Lost,
        });
    }
    match tasty_attach_protocol::decode_control(payload) {
        Ok(StreamControl::Loss { frames }) => Event::Loss(frames),
        Ok(StreamControl::InputProcessed { sequence }) => Event::InputProcessed(sequence),
        Ok(message) if consume(&message) => Event::Consumed,
        _ => Event::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_host_only_consumes_ordinary_messages() {
        let recv = |p: &[u8]| classify(p, |_| true);
        assert_eq!(
            recv(br#"{"event":"force_detached","reason":"workspace_gone"}"#),
            Event::End(EndReason::Lost)
        );
        assert_eq!(
            recv(br#"{"event":"force_detached"}"#),
            Event::End(EndReason::Forced)
        );
        assert_eq!(
            recv(&serde_json::to_vec(&StreamControl::Loss { frames: 4 }).unwrap()),
            Event::Loss(4)
        );
        assert_eq!(recv(b"invalid"), Event::Other);
    }
}
