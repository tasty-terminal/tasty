//! Drain the canonical PTYs independently of a window, retaining the triggering order and
//! returning the original terminal events to the application with their source engine.
use super::{EngineId, SessionRoots, WindowId};
use crate::app::command::ProcessPtyOutcome;
use crate::app::services::AppServices;

pub(in crate::app) struct SessionOutput {
    pub engine: EngineId,
    pub window: Option<WindowId>,
    pub drained: ProcessPtyOutcome,
}

impl SessionRoots {
    pub(in crate::app) fn drain_terminal_wake(
        &mut self,
        services: &mut AppServices,
        windows: impl Iterator<Item = (WindowId, bool)> + Clone,
        surface: Option<u32>,
    ) -> Vec<SessionOutput> {
        // A wake arriving while processing bytes must be able to schedule another round.
        for session in windows
            .clone()
            .filter_map(|(id, _)| self.windows.get(&id))
            .chain(self.parked.iter())
        {
            if let Some(factory) = &session.runtime.waker_factory {
                factory.note_drained(surface);
            }
        }
        let mut sessions = self.split_for_dispatch();
        let mut results = Vec::new();
        for (window, main) in windows {
            if !main {
                continue;
            }
            let Some((id, mut engine)) = sessions.windows.remove(&window) else {
                continue;
            };
            let Some(drained) = drain(services, &mut engine, surface) else {
                continue;
            };
            results.push(SessionOutput {
                engine: id,
                window: Some(window),
                drained,
            });
            if surface.is_some() {
                return results;
            }
        }
        drop(sessions);
        for session in &mut self.parked {
            let id = session.id;
            let mut engine = session.borrow_mut();
            let Some(drained) = drain(services, &mut engine, surface) else {
                continue;
            };
            results.push(SessionOutput {
                engine: id,
                window: None,
                drained,
            });
            if surface.is_some() {
                break;
            }
        }
        results
    }
}

fn drain(
    services: &mut AppServices,
    engine: &mut super::EngineMut<'_>,
    surface: Option<u32>,
) -> Option<ProcessPtyOutcome> {
    match surface {
        Some(id) => {
            engine.find_terminal_by_id(id)?;
            Some(services.process_pty_output(engine, id))
        }
        None => Some(services.process_all_pty_output(engine)),
    }
}
