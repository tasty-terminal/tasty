//! GUI attach preflight and connector entry share one decision boundary.

#[cfg(debug_assertions)]
mod debug_completion;

#[derive(Clone, Copy, Debug)]
pub(super) enum AttachSource {
    Ipc,
    User,
    /// IPC `remote.attach`와 자동 attach가 해석한 endpoint.
    Endpoint,
}

#[cfg(debug_assertions)]
impl AttachSource {
    fn label(self) -> &'static str {
        match self {
            Self::Ipc => "attach.into_gui",
            Self::User => "remote-attach",
            Self::Endpoint => "remote.attach/auto-attach",
        }
    }
}

pub(super) fn dispatch_attach<T, E>(
    own_port: Option<u16>,
    port: u16,
    workspace: u32,
    source: AttachSource,
    connect: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    #[cfg(debug_assertions)]
    let observation = debug_completion::Observation::new();
    #[cfg(debug_assertions)]
    observation.enter_connector();
    let outcome = connect();
    #[cfg(debug_assertions)]
    observation.complete(own_port, port, workspace, source, &outcome);
    // The workspace is only diagnostic here; the caller owns its connector arguments.
    let _ = (own_port, port, workspace, source);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn every_source_enters_once_and_returns_the_connector_result() {
        for source in [
            AttachSource::Ipc,
            AttachSource::User,
            AttachSource::Endpoint,
        ] {
            for own_port in [None, Some(1234), Some(4321)] {
                for result in [Ok(7), Err("connector failure")] {
                    let calls = Cell::new(0);
                    let outcome = dispatch_attach(own_port, 4321, 42, source, || {
                        calls.set(calls.get() + 1);
                        result
                    });
                    assert_eq!(outcome, result, "{source:?}");
                    assert_eq!(calls.get(), 1, "{source:?} must enter exactly once");
                }
            }
        }
    }
}
