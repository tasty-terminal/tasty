//! PTY producers coalesce a wake for the window and wake the current session owner.
//! While the window is unavailable only repaint hints may be combined. Core events retain
//! their order and resource generations, and the original terminal retains unread input.
use super::{Domain, DomainWake};
use crate::app::command::CoreEvent;
use crate::app::engine_registry::SessionOutput;
use crate::runtime::engine::engine_session::EngineId;
use std::collections::VecDeque;
use std::sync::Mutex;

const BATCH_LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct TerminalSignals(Mutex<Pending>);
#[derive(Default)]
struct Pending {
    window_notified: bool,
    targets: VecDeque<Option<u32>>,
}

impl DomainWake {
    fn terminal_ready(&self, surface: Option<u32>) -> bool {
        let mut pending = self.terminal.0.lock().expect("PTY wakes");
        if !pending.targets.contains(&None) && !pending.targets.contains(&surface) {
            if surface.is_none() || pending.targets.len() == BATCH_LIMIT {
                pending.targets.clear();
                pending.targets.push_back(None);
            } else {
                pending.targets.push_back(surface);
            }
        }
        let notify = !std::mem::replace(&mut pending.window_notified, true);
        drop(pending);
        self.unpark();
        notify
    }
    fn take_for_window(&self) -> VecDeque<Option<u32>> {
        let mut pending = self.terminal.0.lock().expect("PTY wakes");
        pending.window_notified = false;
        std::mem::take(&mut pending.targets)
    }
}

#[derive(Default)]
pub(super) struct TerminalDelivery {
    repaints: Vec<(Option<u32>, Vec<SessionOutput>)>,
    events: Vec<(EngineId, CoreEvent)>,
}

impl TerminalDelivery {
    fn record(&mut self, surface: Option<u32>, results: Vec<SessionOutput>) {
        for mut result in results {
            self.events.extend(
                result
                    .drained
                    .events
                    .drain(..)
                    .map(|event| (result.engine, event)),
            );
            if result.window.is_none() {
                continue;
            }
            // Repainting the same surface twice after a stall shows the same final state.
            // Semantic events above retain their arrival order across surfaces and sessions.
            if let Some((_, rows)) = self.repaints.iter_mut().find(|(id, _)| *id == surface) {
                if let Some(row) = rows
                    .iter_mut()
                    .find(|row| row.engine == result.engine && row.window == result.window)
                {
                    for id in result.drained.output_surfaces {
                        if !row.drained.output_surfaces.contains(&id) {
                            row.drained.output_surfaces.push(id);
                        }
                    }
                } else {
                    rows.push(result);
                }
            } else {
                self.repaints.push((surface, vec![result]));
            }
        }
    }
}

impl Domain {
    fn process_terminal_events(&mut self, results: &mut [SessionOutput]) {
        for row in results {
            let Some(session) = self.sessions.get_mut(row.engine) else {
                continue;
            };
            row.drained.events.retain_mut(|event| {
                let CoreEvent::TerminalProcessExited {
                    surface_id,
                    generation,
                } = event
                else {
                    return true;
                };
                let retire = crate::app::command::DomainIntent::RetireExitedSurface {
                    surface_id: *surface_id,
                    generation: *generation,
                };
                if crate::core::state::mirror_workspace_index_for_structural(
                    &session.core_state,
                    &retire,
                )
                .is_some()
                {
                    return true;
                }
                if let Some(intent) = crate::app::shutdown::process_exit::observe(
                    &mut self.services,
                    &mut session.borrow_mut(),
                    *surface_id,
                    *generation,
                ) {
                    self.journal.admit_metadata_intent(
                        row.engine,
                        &session.core_state,
                        &intent,
                        &crate::intent::IntentOrigin::System,
                        None,
                    );
                }
                false
            });
        }
    }

    pub(super) fn poll_terminal(&mut self, signals: &DomainWake) {
        if self.journal.pauses_observation() || self.journal.is_halted() {
            return;
        }
        let surface = signals
            .terminal
            .0
            .lock()
            .expect("PTY wakes")
            .targets
            .pop_front();
        let Some(surface) = surface else { return };
        let mut results = self.sessions.drain_terminal_wake(
            &mut self.services,
            self.windows.iter().map(|&id| (id, true)),
            surface,
        );
        self.process_terminal_events(&mut results);
        self.terminal.record(surface, results);
        if !signals
            .terminal
            .0
            .lock()
            .expect("PTY wakes")
            .targets
            .is_empty()
        {
            signals.unpark();
        }
    }
}

impl crate::app::App {
    pub(in crate::app) fn terminal_waker(&self) -> crate::waker::SharedWakerFactory {
        let owner = self.native_owner.wake.clone();
        crate::waker_factory_winit::for_window_loop(self.view.proxy.clone(), move |surface| {
            owner.terminal_ready(surface)
        })
    }

    /// Take the calls that plugins sent after a halt and let the next one wake the window again.
    /// Terminal output is not read after a halt, so its own gates stay closed.
    pub(in crate::app) fn collect_halted_plugin_calls(&mut self) {
        // Release before collecting: a call that arrives in between must wake another round.
        drop(self.native_owner.wake.take_for_window());
        if let Some(manager) = self.plugin_manager.as_mut() {
            let refusal = self.journal.halted_refusal().unwrap_or_default();
            manager.collect_calls_while_halted(&refusal);
        }
    }

    pub(in crate::app) fn deliver_terminal_wakes(&mut self) {
        let pending = self.native_owner.wake.take_for_window();
        let delivery = std::mem::take(&mut self.native_owner.terminal);
        for (surface, results) in delivery.repaints {
            self.deliver_terminal_output(surface, results);
        }
        for (engine, event) in delivery.events {
            self.handle_core_event_system(
                crate::app::dispatch_domain::DispatchSource::Engine(engine),
                event,
            );
        }
        for surface in pending {
            self.handle_terminal_output(surface);
        }
    }
}
