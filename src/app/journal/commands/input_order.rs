//! Order of the inputs held for a terminal whose shell is still starting.
//!
//! An input is written only after every input that arrived earlier for the same terminal has been
//! written or refused. A refused input leaves the queue with its reply, so a failed activation or a
//! closed terminal never keeps the later ones waiting.
use super::live_resume::Resume;
use super::*;
#[cfg(feature = "gui")]
use crate::app::{files::image_jobs::paste, screenshot::screenshot_queue::run::TicketEnd};

/// An input whose turn has come.
#[allow(clippy::large_enum_variant)] // reason: 한 회차에 꺼낸 입력만 담고 바로 소비하며, 큰 쪽인 요청은 MAX_PENDING으로 상한이 걸려 있다
pub(super) enum ReadyInput {
    Request(Resume, JsonRpcResponse),
    #[cfg(feature = "gui")]
    User(UserInput),
}

/// Input of the user that arrived behind a held request. It belongs to the terminal it was typed or
/// pasted into.
#[cfg(feature = "gui")]
pub(super) struct UserInput {
    order: u64,
    pub engine: EngineId,
    surface: u32,
    content: UserContent,
}

#[cfg(feature = "gui")]
enum UserContent {
    /// Keyboard, paste or mouse input.
    Typed {
        payload: crate::app::command::SendPayload,
        receipt: Option<crate::app::attach::attach_client::user_waits::UserInputReceipt>,
    },
    /// The path of a clipboard image whose file is saved.
    Image {
        request: paste::PasteRequest,
        file: paste::SavedFile,
    },
}

#[cfg(feature = "gui")]
impl UserInput {
    fn weight(&self) -> usize {
        std::mem::size_of::<Self>()
            + match &self.content {
                UserContent::Typed { payload, .. } => payload.len(),
                UserContent::Image { .. } => 0,
            }
    }

    /// A terminal that closed or was replaced meanwhile takes nothing, as for input typed late.
    /// Returns the end of the capture queue paste this input belongs to.
    fn write(
        self,
        services: &mut crate::app::services::AppServices,
        mut engine: Option<&mut crate::runtime::engine::engine_access::EngineMut<'_>>,
    ) -> Option<TicketEnd> {
        let (payload, receipt) = match self.content {
            UserContent::Typed { payload, receipt } => (payload, receipt),
            UserContent::Image { request, file } => {
                return paste::finish(engine.as_deref_mut(), &request, file);
            }
        };
        let Some(engine) = engine else {
            tracing::debug!("held user input lost its engine");
            return None;
        };
        let applied = services.apply_live(
            engine,
            crate::app::command::DomainIntent::SendToSurface {
                surface_id: self.surface,
                payload,
            },
        );
        match applied {
            Ok(events) => {
                if let Some(receipt) = receipt {
                    receipt.settle(&events);
                }
            }
            Err(error) => tracing::warn!("held user input failed: {error}"),
        }
        None
    }
}

impl Commands {
    pub(super) fn next_input_order(&mut self) -> u64 {
        self.input_order += 1;
        self.input_order
    }

    fn held_requests(&self) -> impl Iterator<Item = &Resume> {
        self.pending
            .values()
            .filter_map(|pending| match &pending.reply {
                Reply::Resume(resume) => Some(resume),
                _ => None,
            })
            .chain(self.completed_live.iter().map(|(resume, _)| resume))
    }

    pub(super) fn holds_input(&self, engine: EngineId, surface: u32) -> bool {
        #[cfg(feature = "gui")]
        if self
            .held_user_inputs
            .iter()
            .any(|input| input.engine == engine && input.surface == surface)
        {
            return true;
        }
        self.held_requests()
            .any(|resume| resume.engine == engine && resume.targets().any(|id| id == surface))
    }

    /// Bytes of the held inputs that are not counted with a pending request.
    pub(super) fn waiting_input_weight(&self) -> usize {
        let requests = self
            .completed_live
            .iter()
            .map(|(resume, _)| resume.weight())
            .fold(0usize, usize::saturating_add);
        #[cfg(feature = "gui")]
        let requests = self
            .held_user_inputs
            .iter()
            .map(UserInput::weight)
            .fold(requests, usize::saturating_add);
        requests
    }

    fn exceeds_bytes(&self, bytes: usize) -> bool {
        self.pending
            .values()
            .map(|pending| pending.bytes)
            .fold(self.waiting_input_weight(), usize::saturating_add)
            .saturating_add(bytes)
            > tasty_ipc::admission::QUEUED_BYTES_LIMIT
    }

    pub(super) fn is_full(&self, bytes: usize) -> bool {
        self.pending.len() + self.completed_live.len() >= MAX_PENDING || self.exceeds_bytes(bytes)
    }

    /// Takes the inputs that no earlier held input precedes, in arrival order.
    fn take_ready(&mut self) -> Vec<ReadyInput> {
        let mut waiting: Vec<(u64, EngineId, Vec<u32>)> = self
            .pending
            .values()
            .filter_map(|pending| match &pending.reply {
                Reply::Resume(resume) => {
                    Some((resume.order, resume.engine, resume.targets().collect()))
                }
                _ => None,
            })
            .collect();
        let mut inputs: Vec<(u64, ReadyInput)> = std::mem::take(&mut self.completed_live)
            .into_iter()
            .map(|(resume, response)| (resume.order, ReadyInput::Request(resume, response)))
            .collect();
        #[cfg(feature = "gui")]
        inputs.extend(
            std::mem::take(&mut self.held_user_inputs)
                .into_iter()
                .map(|input| (input.order, ReadyInput::User(input))),
        );
        inputs.sort_by_key(|(order, _)| *order);
        let mut ready = Vec::new();
        for (order, input) in inputs {
            let blocked = |engine: EngineId, surface: u32| {
                waiting.iter().any(|(earlier, other, surfaces)| {
                    *earlier < order && *other == engine && surfaces.contains(&surface)
                })
            };
            match input {
                ReadyInput::Request(resume, response) => {
                    if resume.targets().any(|id| blocked(resume.engine, id)) {
                        waiting.push((order, resume.engine, resume.targets().collect()));
                        self.completed_live.push((resume, response));
                    } else {
                        ready.push(ReadyInput::Request(resume, response));
                    }
                }
                // The request that blocks this one also blocks everything after it on the surface.
                #[cfg(feature = "gui")]
                ReadyInput::User(input) => {
                    if blocked(input.engine, input.surface) {
                        self.held_user_inputs.push(input);
                    } else {
                        ready.push(ReadyInput::User(input));
                    }
                }
            }
        }
        ready
    }

    #[cfg(feature = "gui")]
    pub(super) fn drop_user_inputs(&mut self, reason: &str) {
        let dropped = std::mem::take(&mut self.held_user_inputs).len();
        if dropped != 0 {
            tracing::warn!(dropped, "held user input was not written: {reason}");
        }
    }
}

impl JournalApplication {
    /// Whether an earlier input for this terminal has not been written yet.
    pub(crate) fn holds_input(&self, engine: EngineId, surface: u32) -> bool {
        self.commands.holds_input(engine, surface)
    }

    /// Holds a request whose terminals all run already until the earlier inputs are done.
    pub(super) fn queue_ready_input(&mut self, resume: Resume) {
        if self.commands.is_full(resume.weight()) {
            self.commands
                .deliver(Reply::Resume(resume), queue_full(serde_json::Value::Null));
        } else {
            self.commands.completed_live.push((
                resume,
                JsonRpcResponse::success(
                    serde_json::Value::Null,
                    serde_json::json!({"prepared":true}),
                ),
            ));
        }
        (self.wake)();
    }

    /// Takes the inputs whose turn has come. Taking any wakes the loop again, because an attach may
    /// wait for them and the App ends the capture queue pastes among them.
    pub(super) fn take_ready_inputs(&mut self) -> Vec<ReadyInput> {
        let ready = self.commands.take_ready();
        if !ready.is_empty() {
            (self.wake)();
        }
        ready
    }

    #[cfg(feature = "gui")]
    pub(crate) fn hold_user_input(
        &mut self,
        engine: EngineId,
        surface: u32,
        payload: crate::app::command::SendPayload,
        receipt: Option<crate::app::attach::attach_client::user_waits::UserInputReceipt>,
    ) {
        let input = UserInput {
            order: self.commands.next_input_order(),
            engine,
            surface,
            content: UserContent::Typed { payload, receipt },
        };
        if self.commands.exceeds_bytes(input.weight()) {
            tracing::warn!(
                surface,
                "user input dropped: the held input queue has no room"
            );
            return;
        }
        self.commands.held_user_inputs.push(input);
    }

    /// Holds the path of a saved image. It takes its place in the order now, when the save is done.
    /// Only a path is kept in memory, so the byte limit does not refuse it.
    #[cfg(feature = "gui")]
    pub(crate) fn hold_saved_image(
        &mut self,
        engine: EngineId,
        request: paste::PasteRequest,
        file: paste::SavedFile,
    ) {
        let input = UserInput {
            order: self.commands.next_input_order(),
            engine,
            surface: request.target.surface_id(),
            content: UserContent::Image { request, file },
        };
        self.commands.held_user_inputs.push(input);
    }

    /// Writes a user input whose turn has come. A capture queue paste ends in the App, which takes
    /// the result with [`Self::take_ended_pastes`].
    #[cfg(feature = "gui")]
    pub(super) fn write_user_input(
        &mut self,
        input: UserInput,
        services: &mut crate::app::services::AppServices,
        engine: Option<&mut crate::runtime::engine::engine_access::EngineMut<'_>>,
    ) {
        self.commands
            .ended_pastes
            .extend(input.write(services, engine));
    }

    #[cfg(feature = "gui")]
    pub(super) fn take_ended_pastes(&mut self) -> Vec<TicketEnd> {
        std::mem::take(&mut self.commands.ended_pastes)
    }

    /// The images are not pasted once the App shuts down. Their files are removed here.
    #[cfg(feature = "gui")]
    pub(crate) fn drop_held_images(&mut self) {
        self.commands
            .held_user_inputs
            .retain(|input| !matches!(input.content, UserContent::Image { .. }));
    }
}

#[cfg(feature = "gui")]
impl crate::app::App {
    /// The running terminal whose earlier inputs are still held, if new input must wait for them.
    /// An occupied terminal refuses the input at once instead.
    pub(crate) fn input_waits_behind(
        &self,
        engine: EngineId,
        surface: u32,
    ) -> Option<tasty_terminal::ResourceGeneration> {
        if !self.journal.holds_input(engine, surface) {
            return None;
        }
        let session = self.engines.get(engine)?;
        if session.live.occupancy.is_hard_occupied(surface) {
            return None;
        }
        session.runtime.terminals.generation(surface)
    }
}
