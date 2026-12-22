//! Bounded live capture scheduling. Persistence belongs to the worker, not the View or Core.
#[cfg(test)]
#[path = "tests/capture_save_tests.rs"]
mod save_tests;

use super::*;
pub(super) struct PendingCapture {
    engine: EngineId,
    dirty_generation: std::sync::Weak<()>,
    work: Option<Work>,
}
/// A capture that could never fit the queue. Retrying it before the layout changes again, or
/// before its history shrinks, would repeat the same expensive copy and fail the same way.
pub(super) struct CaptureRejection {
    dirty_generation: std::sync::Weak<()>,
    lower_bound: u64,
}
/// capture를 요청한 이유. 디스플레이 윈도우를 닫아 레이아웃을 보관할 때는 레이아웃 복원 설정과
/// 관계없이 남기므로 설정을 보지 않는다. 메인 창과 headless engine은 어느 이유든 설정을 따른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureCause {
    /// 저장 타이머·종료·명시 저장.
    Save,
    /// 창을 닫으며 레이아웃을 보존한다.
    #[cfg(feature = "gui")]
    PreserveClose,
}

impl JournalApplication {
    pub(crate) fn queue_surface_capture(
        &mut self,
        session: &EngineSession,
        force: bool,
        cause: CaptureCause,
    ) {
        // 영속 레이아웃(슬롯이나 디스플레이)이 없는 engine은 원인과 관계없이 capture하지 않는다.
        if session.persistence.layout_stream().is_none() {
            return;
        }
        let kept_regardless = match cause {
            CaptureCause::Save => false,
            #[cfg(feature = "gui")]
            CaptureCause::PreserveClose => matches!(
                session.persistence.layout_stream(),
                Some(crate::runtime::journaling::layout_stream::LayoutStream::Display(_))
            ),
        };
        if self.is_halted() || !(session.runtime.settings.general.restore_layout || kept_regardless)
        {
            return;
        }
        self.capture_requests
            .entry(session.id)
            .and_modify(|queued| *queued |= force)
            .or_insert(force);
        (self.wake)();
    }
    pub(crate) fn has_pending_capture(&self, engine: EngineId) -> bool {
        self.capture_requests.contains_key(&engine)
            || self
                .captures
                .values()
                .any(|capture| capture.engine == engine)
    }
    pub(super) fn submit_captures(
        &mut self,
        sessions: &mut [&mut EngineSession],
    ) -> Result<(), String> {
        if self.pauses_observation() {
            return Ok(());
        }
        let ready: Vec<_> = self
            .capture_requests
            .keys()
            .copied()
            .filter(|engine| {
                !self
                    .captures
                    .values()
                    .any(|capture| capture.engine == *engine)
            })
            .take(8)
            .collect();
        for id in ready {
            let Some(session) = sessions.iter().find(|session| session.id == id) else {
                return Err("capture engine owner disappeared".into());
            };
            let force = self.capture_requests[&id];
            if !(session.persistence.dirty.is_dirty()
                || force && session.runtime.settings.general.restore_surface_content)
            {
                self.capture_requests.remove(&id);
                continue;
            }
            let binding = session
                .journal_binding
                .clone()
                .ok_or("capture engine is unbound")?;
            let Some(candidate) = self.capture_size_gate(id, session) else {
                self.capture_requests.remove(&id);
                continue;
            };
            let generation = candidate.dirty_generation.clone();
            let surfaces = match crate::runtime::surfaces::surface_capture::capture(session) {
                Ok(surfaces) => surfaces,
                Err(error) => {
                    self.capture_failed(session, &error);
                    self.capture_requests.remove(&id);
                    continue;
                }
            };
            let work = Work::Capture {
                binding,
                surfaces,
                restore: crate::runtime::surfaces::surface_capture::RestoreLookup::of(session),
                drop_uncaptured_scrollback: !session
                    .runtime
                    .settings
                    .general
                    .restore_surface_content,
            };
            let size = crate::runtime::journaling::journal_product::request_size(&work);
            if size > tasty_ipc::admission::QUEUED_BYTES_LIMIT {
                self.reject_oversized(session, candidate, "capture", size as u64);
                self.capture_requests.remove(&id);
                continue;
            }
            let held = self
                .captures
                .values()
                .filter_map(|capture| capture.work.as_ref())
                .map(crate::runtime::journaling::journal_product::request_size)
                .fold(0usize, usize::saturating_add);
            // Bytes held by in-flight captures are released when they finish, so this rejection
            // is temporary and the next dirty tick retries.
            if self.captures.len() >= 64
                || held.saturating_add(size) > tasty_ipc::admission::QUEUED_BYTES_LIMIT
            {
                tracing::warn!(
                    "capture exceeds available queue bytes; previous immutable data retained"
                );
                self.capture_requests.remove(&id);
                continue;
            }
            self.capture_rejections.remove(&id);
            let ticket = self.next_ticket;
            self.next_ticket = ticket
                .checked_add(1)
                .ok_or("capture ticket range exhausted")?;
            self.captures.insert(
                ticket,
                PendingCapture {
                    engine: id,
                    dirty_generation: generation,
                    work: Some(work),
                },
            );
            self.capture_requests.remove(&id);
        }
        for (ticket, capture) in &mut self.captures {
            let Some(work) = capture.work.take() else {
                continue;
            };
            match self.worker.submit_owned(Request {
                ticket: *ticket,
                work,
            }) {
                Ok(()) => {}
                Err((crate::runtime::journaling::journal_product::SubmitError::Busy, request)) => {
                    capture.work = Some(request.work);
                    break;
                }
                Err((error, request)) => {
                    capture.work = Some(request.work);
                    return Err(format!("capture transport unavailable: {error:?}"));
                }
            }
        }
        Ok(())
    }
    /// Cheap checks before copying terminal history. `None` skips the engine this time; otherwise
    /// the returned record is what a later rejection of the full capture remembers.
    fn capture_size_gate(
        &mut self,
        id: EngineId,
        session: &EngineSession,
    ) -> Option<CaptureRejection> {
        let candidate = CaptureRejection {
            dirty_generation: session.persistence.dirty.generation(),
            lower_bound: crate::runtime::surfaces::surface_capture::content_lower_bound(session),
        };
        if self.capture_rejections.get(&id).is_some_and(|rejected| {
            rejected
                .dirty_generation
                .ptr_eq(&candidate.dirty_generation)
                && candidate.lower_bound >= rejected.lower_bound
        }) {
            return None;
        }
        if candidate.lower_bound > tasty_ipc::admission::QUEUED_BYTES_LIMIT as u64 {
            let bytes = candidate.lower_bound;
            self.reject_oversized(session, candidate, "terminal history", bytes);
            return None;
        }
        Some(candidate)
    }
    /// 다음 변경 전까지 다시 시도하지 않으므로 처음 거절할 때 경고 알림을 남긴다.
    fn reject_oversized(
        &mut self,
        session: &EngineSession,
        rejection: CaptureRejection,
        what: &str,
        bytes: u64,
    ) {
        let limit = tasty_ipc::admission::QUEUED_BYTES_LIMIT;
        tracing::warn!(
            "{what} of {bytes} bytes exceeds the {limit} byte capture limit; previous immutable data retained until the layout or history changes"
        );
        self.capture_rejections.insert(session.id, rejection);
        if self.save_failures.oversized(session.id) {
            self.notices
                .push(save_failures::oversized_notice(session, bytes, limit));
        }
    }
    pub(super) fn answer_capture(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, String>,
        sessions: &mut [&mut EngineSession],
    ) -> bool {
        let Some(capture) = self.captures.remove(&ticket) else {
            return false;
        };
        if let Some(session) = sessions
            .iter_mut()
            .find(|session| session.id == capture.engine)
        {
            match result {
                Ok(ResultValue::Executed(_) | ResultValue::Stored(_)) => {
                    self.save_failures.succeeded(&capture.engine);
                    session
                        .persistence
                        .dirty
                        .clear_if_generation(&capture.dirty_generation)
                }
                Err(error) => self.capture_failed(session, error),
                _ => tracing::error!("capture returned an unrelated result; dirty state retained"),
            }
        }
        if !self.capture_requests.is_empty() {
            (self.wake)();
        }
        true
    }
}

pub(crate) enum PresetCaptureReply {
    Ipc {
        id: serde_json::Value,
        sender: std::sync::mpsc::SyncSender<crate::ipc::protocol::JsonRpcResponse>,
        name: Option<String>,
    },
    Plugin {
        plugin: String,
        binding: std::sync::Weak<()>,
        call_id: u64,
        name: Option<String>,
    },
    #[cfg(feature = "gui")]
    Intent {
        origin: crate::intent::IntentOrigin,
        view: std::sync::Weak<()>,
        name: Option<String>,
    },
}
pub(crate) struct PresetCaptureCompletion {
    #[cfg(feature = "gui")]
    pub(crate) engine: EngineId,
    #[cfg(feature = "gui")]
    pub(crate) binding: crate::runtime::journaling::journal_product::EngineBinding,
    pub(crate) reply: PresetCaptureReply,
    pub(crate) result: Result<(crate::intent::ClonedPreset, String), String>,
}
struct PendingPresetCapture {
    #[cfg(feature = "gui")]
    engine: EngineId,
    #[cfg(feature = "gui")]
    binding: crate::runtime::journaling::journal_product::EngineBinding,
    reply: PresetCaptureReply,
    work: Option<Work>,
    weight: usize,
    _lease: crate::runtime::journaling::journal_payload::PayloadReadLease,
}
#[derive(Default)]
pub(super) struct PresetCaptures {
    pending: std::collections::BTreeMap<u64, PendingPresetCapture>,
    completed: Vec<PresetCaptureCompletion>,
    bytes: usize,
}
impl JournalApplication {
    pub(crate) fn queue_preset_capture(
        &mut self,
        session: &EngineSession,
        presentation: &dyn tasty_model::StructurePresentation,
        kind: tasty_presets::PresetKind,
        source: u32,
        reply: PresetCaptureReply,
    ) -> Result<u64, String> {
        let binding = session
            .journal_binding
            .clone()
            .ok_or("preset capture engine is unbound")?;
        self.queue_preset_capture_borrowed(
            &session.as_ref(),
            session.id,
            binding,
            presentation,
            kind,
            source,
            reply,
        )
    }

    #[allow(clippy::too_many_arguments)] // reason: 두 호출부가 서로 다른 엔진 핸들(EngineSession / EngineMut)에서 EngineRef 임시값을 만들어 넘긴다 — 공용 구조체로 묶으면 호출부마다 임시값을 let 으로 끌어올려야 해서 호출부만 복잡해진다
    pub(crate) fn queue_preset_capture_borrowed(
        &mut self,
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        engine_id: EngineId,
        binding: crate::runtime::journaling::journal_product::EngineBinding,
        presentation: &dyn tasty_model::StructurePresentation,
        kind: tasty_presets::PresetKind,
        source: u32,
        reply: PresetCaptureReply,
    ) -> Result<u64, String> {
        // gui 가 꺼지면 PendingPresetCapture 가 engine 식별자를 보관하지 않는다.
        #[cfg(not(feature = "gui"))]
        let _ = engine_id;
        if self.is_halted() {
            return Err("journal is halted".into());
        }
        if self.runtime_epoch != Some(binding.runtime_epoch) {
            return Err("preset capture belongs to another runtime".into());
        }
        let draft =
            crate::intent::preset_capture::capture_draft(presentation, engine, kind, source)?;
        let reply_bytes = preset_reply_weight(&reply);
        let weight = draft
            .weight()
            .saturating_add(reply_bytes)
            .saturating_add(256);
        if self.preset_captures.pending.len() + self.preset_captures.completed.len() >= 64
            || self.preset_captures.bytes.saturating_add(weight)
                > tasty_ipc::admission::QUEUED_BYTES_LIMIT
        {
            return Err("preset capture queue is full".into());
        }
        let lease = self.worker.retain_payloads(draft.references())?;
        let ticket = self.next_ticket;
        self.next_ticket = ticket
            .checked_add(1)
            .ok_or("preset capture ticket range exhausted")?;
        self.preset_captures.bytes += weight;
        self.preset_captures.pending.insert(
            ticket,
            PendingPresetCapture {
                #[cfg(feature = "gui")]
                engine: engine_id,
                #[cfg(feature = "gui")]
                binding,
                reply,
                work: Some(Work::CapturePreset { draft }),
                weight,
                _lease: lease,
            },
        );
        (self.wake)();
        Ok(ticket)
    }

    pub(super) fn submit_preset_captures(&mut self) -> Result<(), String> {
        if self.pauses_observation() {
            return Ok(());
        }
        if self
            .preset_captures
            .pending
            .values()
            .any(|pending| pending.work.is_none())
        {
            return Ok(());
        }
        let mut rejected = Vec::new();
        for (ticket, pending) in &mut self.preset_captures.pending {
            let Some(work) = pending.work.take() else {
                continue;
            };
            match self.worker.submit_owned(Request {
                ticket: *ticket,
                work,
            }) {
                Ok(()) => break,
                Err((crate::runtime::journaling::journal_product::SubmitError::Busy, request)) => {
                    pending.work = Some(request.work);
                    break;
                }
                Err((
                    crate::runtime::journaling::journal_product::SubmitError::TooLarge,
                    _request,
                )) => {
                    rejected.push(*ticket);
                }
                Err((error, request)) => {
                    pending.work = Some(request.work);
                    return Err(format!("preset capture transport unavailable: {error:?}"));
                }
            }
        }
        for ticket in rejected {
            self.answer_preset_capture(
                ticket,
                &Err("preset capture exceeds request byte limit".into()),
            );
        }
        Ok(())
    }

    pub(super) fn answer_preset_capture(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, String>,
    ) -> bool {
        let Some(pending) = self.preset_captures.pending.remove(&ticket) else {
            return false;
        };
        let reply_bytes = preset_reply_weight(&pending.reply);
        let mut completed_weight = reply_bytes.saturating_add(256);
        let captured = match result {
            Ok(ResultValue::CapturedPreset { preset, base_name }) => {
                let bytes = match preset {
                    crate::intent::ClonedPreset::Workspace(value) => serde_json::to_vec(value),
                    crate::intent::ClonedPreset::Pane(value) => serde_json::to_vec(value),
                    crate::intent::ClonedPreset::Tab(value) => serde_json::to_vec(value),
                };
                completed_weight = bytes.map_or(usize::MAX, |bytes| {
                    bytes
                        .len()
                        .saturating_add(base_name.len())
                        .saturating_add(reply_bytes)
                        .saturating_add(256)
                });
                if self
                    .preset_captures
                    .bytes
                    .saturating_sub(pending.weight)
                    .saturating_add(completed_weight)
                    > tasty_ipc::admission::QUEUED_BYTES_LIMIT
                {
                    completed_weight = reply_bytes
                        .saturating_add(256)
                        .saturating_add("resolved preset exceeds available queue bytes".len());
                    Err("resolved preset exceeds available queue bytes".into())
                } else {
                    Ok((preset.clone(), base_name.clone()))
                }
            }
            Err(error) => {
                completed_weight = completed_weight.saturating_add(error.len());
                if self
                    .preset_captures
                    .bytes
                    .saturating_sub(pending.weight)
                    .saturating_add(completed_weight)
                    > tasty_ipc::admission::QUEUED_BYTES_LIMIT
                {
                    completed_weight = reply_bytes
                        .saturating_add(256)
                        .saturating_add("preset capture failed; error exceeds queue limit".len());
                    tracing::warn!("preset capture error exceeded completion queue bytes");
                    Err("preset capture failed; error exceeds queue limit".into())
                } else {
                    Err(error.clone())
                }
            }
            _ => {
                completed_weight = completed_weight
                    .saturating_add("preset capture returned an unrelated result".len());
                Err("preset capture returned an unrelated result".into())
            }
        };
        self.preset_captures.bytes = self
            .preset_captures
            .bytes
            .saturating_sub(pending.weight)
            .saturating_add(completed_weight);
        self.preset_captures
            .completed
            .push(PresetCaptureCompletion {
                #[cfg(feature = "gui")]
                engine: pending.engine,
                #[cfg(feature = "gui")]
                binding: pending.binding,
                reply: pending.reply,
                result: captured,
            });
        (self.wake)();
        true
    }

    /// Take the replies of captures whose file save has not started. A capture that already
    /// failed keeps its own error for the App.
    pub(super) fn take_unsaved_preset_captures(&mut self) -> Vec<PresetCaptureReply> {
        let mut replies = Vec::new();
        for completion in std::mem::take(&mut self.preset_captures.completed) {
            if completion.result.is_ok() {
                replies.push(completion.reply);
            } else {
                self.preset_captures.completed.push(completion);
            }
        }
        replies.extend(
            std::mem::take(&mut self.preset_captures.pending)
                .into_values()
                .map(|pending| pending.reply),
        );
        replies
    }

    #[cfg(feature = "gui")]
    pub(crate) fn has_pending_preset_capture(&self, engine: EngineId) -> bool {
        self.preset_captures
            .pending
            .values()
            .any(|pending| pending.engine == engine)
            || self
                .preset_captures
                .completed
                .iter()
                .any(|result| result.engine == engine)
    }

    #[cfg(feature = "gui")]
    pub(crate) fn has_pending_preset_captures(&self) -> bool {
        !self.preset_captures.pending.is_empty() || !self.preset_captures.completed.is_empty()
    }

    pub(crate) fn take_preset_captures(&mut self) -> Vec<PresetCaptureCompletion> {
        self.preset_captures.bytes = self
            .preset_captures
            .pending
            .values()
            .map(|pending| pending.weight)
            .sum();
        std::mem::take(&mut self.preset_captures.completed)
    }
}

/// Save completion belongs to the original View. The caller validates its weak identity before
/// emitting toast/dialog changes; an absent View never prevents an already accepted preset save.
#[cfg(feature = "gui")]
pub(crate) struct PresetCaptureNotice {
    pub(crate) engine: EngineId,
    pub(crate) binding: crate::runtime::journaling::journal_product::EngineBinding,
    pub(crate) origin: crate::intent::IntentOrigin,
    pub(crate) view: std::sync::Weak<()>,
    pub(crate) result: Result<(tasty_presets::PresetKind, String), String>,
}
pub(crate) struct PendingPresetSave {
    #[cfg(feature = "gui")]
    engine: EngineId,
    #[cfg(feature = "gui")]
    binding: crate::runtime::journaling::journal_product::EngineBinding,
    reply: Option<PresetCaptureReply>,
    state: PresetSaveState,
}
enum PresetSaveState {
    Ready(Option<Result<(tasty_presets::PresetKind, String), PresetSaveError>>),
    Waiting {
        kind: tasty_presets::PresetKind,
        ticket: crate::intent::preset::MutationTicket<crate::intent::preset::SaveOutcome>,
    },
}
impl PresetCaptureCompletion {
    pub(crate) fn save(self, services: &crate::app::services::AppServices) -> PendingPresetSave {
        let name = match &self.reply {
            PresetCaptureReply::Ipc { name, .. } | PresetCaptureReply::Plugin { name, .. } => {
                name.as_deref()
            }
            #[cfg(feature = "gui")]
            PresetCaptureReply::Intent { name, .. } => name.as_deref(),
        };
        let state = match self.result {
            Ok((preset, base)) => PresetSaveState::Waiting {
                kind: preset.kind(),
                ticket: crate::intent::preset::save_inner(services, &base, name, false, preset),
            },
            Err(error) => PresetSaveState::Ready(Some(Err(PresetSaveError::Capture(error)))),
        };
        PendingPresetSave {
            #[cfg(feature = "gui")]
            engine: self.engine,
            #[cfg(feature = "gui")]
            binding: self.binding,
            reply: Some(self.reply),
            state,
        }
    }
}
impl PendingPresetSave {
    pub(crate) fn is_finished(&self) -> bool {
        self.reply.is_none()
    }
    pub(crate) fn poll(&mut self) -> Option<PresetCaptureOutput> {
        self.reply.as_ref()?;
        let result = match &mut self.state {
            PresetSaveState::Ready(result) => result.take()?,
            PresetSaveState::Waiting { kind, ticket } => match ticket.poll()? {
                Ok(crate::intent::preset::SaveOutcome::Saved(name)) => Ok((*kind, name)),
                Ok(crate::intent::preset::SaveOutcome::SkippedExists) => Err(
                    PresetSaveError::Capture("preset name already exists (overwrite=false)".into()),
                ),
                Err(error) => Err(PresetSaveError::Store(error)),
            },
        };
        match self.reply.take().expect("pending preset reply") {
            PresetCaptureReply::Ipc { id, sender, .. } => {
                let response = match result {
                    Ok((_, name)) => crate::ipc::protocol::JsonRpcResponse::success(
                        id,
                        serde_json::json!({"name": name}),
                    ),
                    Err(PresetSaveError::Capture(error)) => {
                        crate::ipc::protocol::JsonRpcResponse::invalid_params(id, error)
                    }
                    Err(PresetSaveError::Store(error)) => {
                        crate::adapters::ipc::handler::preset::mutation_error(id, error)
                    }
                };
                crate::ipc::server::send_response(&sender, response);
                None
            }
            PresetCaptureReply::Plugin {
                plugin,
                binding,
                call_id,
                ..
            } => {
                let id = serde_json::Value::Null;
                let response = match result {
                    Ok((_, name)) => crate::ipc::protocol::JsonRpcResponse::success(
                        id,
                        serde_json::json!({"name": name}),
                    ),
                    Err(PresetSaveError::Capture(error)) => {
                        crate::ipc::protocol::JsonRpcResponse::invalid_params(id, error)
                    }
                    Err(PresetSaveError::Store(error)) => {
                        crate::adapters::ipc::handler::preset::mutation_error(id, error)
                    }
                };
                Some(PresetCaptureOutput::Plugin(PresetPluginReply {
                    plugin,
                    binding,
                    call_id,
                    response,
                }))
            }
            #[cfg(feature = "gui")]
            PresetCaptureReply::Intent { origin, view, .. } => {
                Some(PresetCaptureOutput::Intent(PresetCaptureNotice {
                    engine: self.engine,
                    binding: self.binding.clone(),
                    origin,
                    view,
                    result: result.map_err(|error| match error {
                        PresetSaveError::Capture(error) => error,
                        PresetSaveError::Store(error) => error.to_string(),
                    }),
                }))
            }
        }
    }
}

enum PresetSaveError {
    Capture(String),
    Store(crate::intent::preset::PresetMutationError),
}

fn preset_reply_weight(reply: &PresetCaptureReply) -> usize {
    match reply {
        PresetCaptureReply::Ipc { id, name, .. } => id
            .to_string()
            .len()
            .saturating_add(name.as_ref().map_or(0, String::len)),
        #[cfg(feature = "gui")]
        PresetCaptureReply::Intent { name, .. } => name.as_ref().map_or(0, String::len),
        PresetCaptureReply::Plugin { plugin, name, .. } => plugin
            .len()
            .saturating_add(name.as_ref().map_or(0, String::len)),
    }
}

pub(crate) enum PresetCaptureOutput {
    #[cfg(feature = "gui")]
    Intent(PresetCaptureNotice),
    Plugin(PresetPluginReply),
}
pub(crate) struct PresetPluginReply {
    pub(crate) plugin: String,
    pub(crate) binding: std::sync::Weak<()>,
    pub(crate) call_id: u64,
    pub(crate) response: crate::ipc::protocol::JsonRpcResponse,
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/capture_halt_tests.rs"]
pub(super) mod halt_tests;
#[cfg(all(test, unix, feature = "gui"))]
#[path = "tests/capture_tests.rs"]
mod tests;
