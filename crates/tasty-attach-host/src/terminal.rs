//! Host-side authorization before the platform terminal adapter runs.
use crate::attach::OccupancyRegistry;

pub trait TerminalHost {
    type Generation: Copy + PartialEq;
    type Subscription;
    fn generation(&self, id: u32) -> Option<Self::Generation>;
    /// Capture the initial screen and subscribe without an output gap.
    fn subscribe(&mut self, id: u32) -> Option<(Self::Generation, Self::Subscription)>;
    fn write(&mut self, id: u32, bytes: &[u8]) -> bool;
    fn resize(&mut self, id: u32, cols: usize, rows: usize) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachResizeOutcome {
    Answered,
    NotHere,
    Rejected,
}

pub fn ready(grants: &OccupancyRegistry, client: u32, surface: u32) -> bool {
    grants
        .surface_lock(surface)
        .is_some_and(|lock| lock.holder == client && lock.ready)
        && grants.workspace_of_surface(surface).is_none_or(|ws| {
            grants.workspace_holder(ws) == Some(client) && grants.workspace_attachment_ready(ws)
        })
}

pub fn write_input(
    host: &mut impl TerminalHost,
    grants: &OccupancyRegistry,
    client: u32,
    surface: Option<u32>,
    bytes: &[u8],
) -> bool {
    let id = match surface {
        Some(id) if grants.workspace_of_surface(id).is_some() => id,
        None if !grants.client_holds_workspace(client) => {
            let Some(id) = grants.surface_held_by(client) else {
                return false;
            };
            id
        }
        _ => return false,
    };
    ready(grants, client, id) && host.write(id, bytes)
}

pub fn resize_workspace(
    host: &mut impl TerminalHost,
    grants: &OccupancyRegistry,
    client: u32,
    surface: u32,
    cols: usize,
    rows: usize,
) -> AttachResizeOutcome {
    if grants.workspace_of_surface(surface).is_none() {
        return AttachResizeOutcome::NotHere;
    }
    if ready(grants, client, surface) && host.resize(surface, cols, rows) {
        AttachResizeOutcome::Answered
    } else {
        AttachResizeOutcome::Rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Sink(usize);
    impl TerminalHost for Sink {
        type Generation = u64;
        type Subscription = ();
        fn generation(&self, _: u32) -> Option<u64> {
            Some(1)
        }
        fn subscribe(&mut self, _: u32) -> Option<(u64, ())> {
            Some((1, ()))
        }
        fn write(&mut self, _: u32, _: &[u8]) -> bool {
            self.0 += 1;
            true
        }
        fn resize(&mut self, _: u32, _: usize, _: usize) -> bool {
            self.0 += 1;
            true
        }
    }
    #[test]
    fn only_ready_workspace_terminals_accept_mux_input_and_resize() {
        let mut grants = OccupancyRegistry::default();
        let seq = grants
            .acquire_workspace(3, &[4], &[4, 5], 7)
            .unwrap()
            .granted_seq;
        let mut sink = Sink::default();
        grants.set_attachment_ready(7, seq, false);
        assert!(!write_input(&mut sink, &grants, 7, Some(4), b"x"));
        assert_eq!(
            resize_workspace(&mut sink, &grants, 7, 4, 80, 24),
            AttachResizeOutcome::Rejected
        );
        grants.set_attachment_ready(7, seq, true);
        assert!(!write_input(&mut sink, &grants, 7, None, b"x"));
        assert!(!write_input(&mut sink, &grants, 7, Some(5), b"x"));
        assert!(!write_input(&mut sink, &grants, 8, Some(4), b"x"));
        assert_eq!(sink.0, 0);
        assert!(write_input(&mut sink, &grants, 7, Some(4), b"x"));
        assert_eq!(
            resize_workspace(&mut sink, &grants, 7, 4, 80, 24),
            AttachResizeOutcome::Answered
        );
        assert_eq!(sink.0, 2);
    }
}
