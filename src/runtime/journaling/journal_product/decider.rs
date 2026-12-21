//! Typed structural commands are decided without access to the store or live resources.

mod completion;
#[cfg(test)]
#[path = "decider/tests/poison_tests.rs"]
mod poison_tests;
mod transfer;

use serde::{Deserialize, Serialize};
use tasty_core::{
    Decider, Decision, DecisionContext, DomainEvent, Rejection, StructuralCommand,
    StructuralResult, StructureModels, decide_structure,
};
use tasty_event_store::{
    CommandStatus, EventStore, NewEffect, OpaquePayload, PayloadRef, StoredBatch, StreamId,
};

use crate::runtime::journaling::command_executor::{CommandRecordPlan, JournalDecider};
use crate::runtime::journaling::journal;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StreamCommand {
    pub(crate) stream: String,
    pub(crate) command: StructuralCommand,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedCommand {
    /// Caller method and original arguments, before implicit target resolution.
    pub(crate) original_digest: Vec<u8>,
    pub(crate) response: Option<super::ResponsePlan>,
    pub(crate) changes: Vec<StreamCommand>,
    pub(crate) effect_result: Option<super::EffectLease>,
    pub(crate) cancellation: Option<tasty_event_store::EffectTransition>,
    pub(crate) completion_view: Option<super::CompletionView>,
    /// Result templates read before deciding a completion, never fetched from storage inside decide.
    pub(crate) original_results:
        std::collections::BTreeMap<String, super::response::OriginalResults>,
}

#[derive(Debug, Clone)]
pub(crate) struct StreamEvent {
    pub(crate) stream: StreamId,
    pub(crate) event: DomainEvent,
}

/// 마지막 적재에서 손상으로 빠진 범위를 함께 기억한다. 적재는 저장소가 같으면 같은 결과를 낸다.
#[derive(Default)]
pub(crate) struct StructureDecider {
    report: std::sync::Mutex<journal::LoadReport>,
    report_poisoned: std::sync::atomic::AtomicBool,
    /// 보존 pin을 아직 걸지 못한 복원 실패 원본. 남아 있는 동안 checkpoint가 GC하지 않는다.
    unpreserved: std::sync::Mutex<std::collections::BTreeSet<u64>>,
    unpreserved_poisoned: std::sync::atomic::AtomicBool,
    /// 이번 runtime에 engine이 묶인 레이아웃 stream. engine 은퇴가 확정되면 빠진다. engine 없는 은퇴는
    /// 이 stream을 거절한다(resume은 incarnation을 올리지 않아 incarnation만으로는 알 수 없다).
    bound_layouts: std::sync::Mutex<std::collections::BTreeSet<String>>,
    bound_layouts_poisoned: std::sync::atomic::AtomicBool,
}

impl StructureDecider {
    // u64 집합의 단일 insert/remove/clone만 수행한다. 사용자 비교·Drop·콜백이 없으므로
    // poison 뒤에도 남은 ID를 보존해야 원본 보호를 빈 집합으로 오인하지 않는다.
    fn unpreserved_guard(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeSet<u64>> {
        tasty_utils::poison::recover_mutex(
            self.unpreserved.lock(),
            "journal unpreserved payloads",
            &self.unpreserved_poisoned,
        )
    }

    // 보고서는 락 밖에서 완성한 String/Vec/Map 값의 전체 교체·clone만 한다.
    // 손상 stream 기록을 빈 보고서로 바꾸면 그 stream에 다시 쓰는 것을 허용하므로 보존한다.
    fn report_guard(&self) -> std::sync::MutexGuard<'_, journal::LoadReport> {
        tasty_utils::poison::recover_mutex(
            self.report.lock(),
            "journal load report",
            &self.report_poisoned,
        )
    }

    pub(crate) fn remember_unpreserved(&self, payload: u64) {
        self.unpreserved_guard().insert(payload);
    }

    pub(crate) fn unpreserved(&self) -> std::collections::BTreeSet<u64> {
        self.unpreserved_guard().clone()
    }

    pub(crate) fn forget_unpreserved(&self, payload: u64) {
        self.unpreserved_guard().remove(&payload);
    }

    pub(crate) fn report(&self) -> journal::LoadReport {
        self.report_guard().clone()
    }

    // String 집합의 단일 insert/remove/contains만 한다. poison 뒤에도 남은 이름을 보존해야 살아 있는
    // engine의 stream을 소유자 없는 것으로 오인하지 않는다.
    fn bound_layouts_guard(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeSet<String>> {
        tasty_utils::poison::recover_mutex(
            self.bound_layouts.lock(),
            "journal bound layouts",
            &self.bound_layouts_poisoned,
        )
    }

    pub(crate) fn remember_bound_layout(&self, stream: &str) {
        self.bound_layouts_guard().insert(stream.to_owned());
    }

    #[cfg(any(feature = "gui", test))]
    pub(crate) fn forget_bound_layout(&self, stream: &str) {
        self.bound_layouts_guard().remove(stream);
    }

    #[cfg(feature = "gui")]
    pub(crate) fn is_bound_layout(&self, stream: &str) -> bool {
        self.bound_layouts_guard().contains(stream)
    }
}

impl Decider for StructureDecider {
    type State = StructureModels;
    type Command = ResolvedCommand;
    type Event = StreamEvent;
    type Effect = NewEffect;
    type Rejection = Rejection;

    fn request_digest(&self, command: &ResolvedCommand) -> Vec<u8> {
        command.original_digest.clone()
    }

    fn decide(
        &self,
        state: &StructureModels,
        command: &ResolvedCommand,
        context: &mut DecisionContext<'_>,
    ) -> Result<Decision<StreamEvent, NewEffect>, Rejection> {
        match self.decide_changes(state, command, context) {
            Err(error) if command.response.is_some() => Ok(Decision {
                events: Vec::new(),
                effects: Vec::new(),
                resolved: encoded_resolution(
                    &command.changes,
                    &command.response,
                    command.completion_view.clone(),
                )?,
                response: super::ResponsePlan::rejected(&error),
            }),
            result => result,
        }
    }
}

impl StructureDecider {
    fn decide_changes(
        &self,
        state: &StructureModels,
        command: &ResolvedCommand,
        context: &mut DecisionContext<'_>,
    ) -> Result<Decision<StreamEvent, NewEffect>, Rejection> {
        let mut candidate = state.clone();
        let mut events = Vec::new();
        let mut results: Vec<StructuralResult> = Vec::new();
        let mut effects = Vec::new();
        let mut resolved_changes = Vec::new();
        let mut transfer = transfer::prepare(state, &command.changes)?;
        for (index, change) in command.changes.iter().enumerate() {
            if !tasty_core::is_structure_stream(&change.stream) {
                return Err(Rejection("not an engine structure stream".into()));
            }
            let model = candidate.streams.entry(change.stream.clone()).or_default();
            let mut resolved = change.command.clone();
            if let StructuralCommand::PrepareCreation {
                operation,
                command_id,
                ..
            }
            | StructuralCommand::Close {
                operation,
                command_id,
                ..
            }
            | StructuralCommand::PrepareAssembly {
                operation,
                command_id,
                ..
            }
            | StructuralCommand::PrepareForward {
                operation,
                command_id,
                ..
            }
            | StructuralCommand::Replace {
                operation,
                command_id,
                ..
            } = &mut resolved
            {
                *command_id = context.command_id.to_owned();
                *operation =
                    tasty_core::OperationId(format!("{}/prepare/{index}", context.command_id));
            }
            let decision = match (index, transfer.as_mut()) {
                (0, Some((out, _))) => tasty_core::StructuralDecision {
                    events: vec![out.clone()],
                    effects: vec![],
                    completed_command: None,
                    result: StructuralResult::Moved { moved: true },
                },
                (1, Some((_, tree))) => transfer::receive(model, tree, &resolved)?,
                _ => decide_structure(model, &resolved)?,
            };
            resolved_changes.push(StreamCommand {
                stream: change.stream.clone(),
                command: resolved,
            });
            effects.extend(
                decision
                    .effects
                    .iter()
                    .map(|effect| new_effect(&change.stream, effect))
                    .collect::<Result<Vec<_>, _>>()?,
            );
            let revision = model.applied.revision.unwrap_or(0);
            let batch_id = model
                .applied
                .batch
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| Rejection("journal batch range exhausted".into()))?;
            let batch = tasty_core::DomainBatch {
                batch_id,
                events: decision
                    .events
                    .iter()
                    .enumerate()
                    .map(|(index, event)| {
                        Ok(tasty_core::RecordedEvent {
                            revision: revision.checked_add(index as u64 + 1).ok_or_else(|| {
                                Rejection("structure revision range exhausted".into())
                            })?,
                            event: event.clone(),
                        })
                    })
                    .collect::<Result<_, Rejection>>()?,
            };
            tasty_core::evolve(model, &batch).map_err(|e| Rejection(e.to_string()))?;
            events.extend(decision.events.into_iter().map(|event| StreamEvent {
                stream: StreamId::new(&change.stream),
                event,
            }));
            if transfer.is_none() || index != 0 {
                results.push(decision.result);
            }
        }
        Ok(Decision {
            events,
            effects,
            resolved: encoded_resolution(
                &resolved_changes,
                &command.response,
                command.completion_view.clone(),
            )?,
            response: match &command.response {
                Some(response) => {
                    let mut progress = super::response::ResponseProgress::new(results);
                    match progress
                        .freeze(
                            response,
                            &candidate,
                            &command.completion_view.clone().unwrap_or_default(),
                        )
                        .map_err(Rejection)?
                    {
                        Some(wire) => wire,
                        None => serde_json::to_vec(&progress)
                            .map_err(|error| Rejection(error.to_string()))?,
                    }
                }
                None => serde_json::to_vec(&results).map_err(|e| Rejection(e.to_string()))?,
            },
        })
    }
}

impl JournalDecider for StructureDecider {
    fn event_stream(&self, event: &StreamEvent) -> StreamId {
        event.stream.clone()
    }

    fn stream_revision(&self, state: &StructureModels, stream: &StreamId) -> Option<u64> {
        state
            .streams
            .get(stream.as_str())
            .and_then(|model| model.applied.revision)
    }

    fn record(
        &self,
        state: &StructureModels,
        command: &ResolvedCommand,
        decision: &Decision<StreamEvent, NewEffect>,
    ) -> Result<CommandRecordPlan, String> {
        let command_updates = completion::aggregate(state, command, decision)?;
        let internal = command.changes.iter().all(|change| {
            matches!(
                change.command,
                StructuralCommand::ReconcileRetirement { .. }
                    | StructuralCommand::RecoverOperation { .. }
                    | StructuralCommand::FinishCreation { .. }
                    | StructuralCommand::FinishRetirement { .. }
                    | StructuralCommand::FinishCleanup { .. }
                    | StructuralCommand::CancelUnstartedCreation { .. }
                    | StructuralCommand::RejectInstallation { .. }
                    | StructuralCommand::MarkPreparationUncertain { .. }
            )
        });
        let pending = !internal && !decision.effects.is_empty();
        let failed = !pending
            && command.response.is_some()
            && serde_json::from_slice::<tasty_ipc::protocol::JsonRpcResponse>(&decision.response)
                .expect("public structural response serializes")
                .error
                .is_some();
        Ok(CommandRecordPlan {
            status: if pending {
                CommandStatus::InProgress
            } else if failed {
                CommandStatus::Failed
            } else {
                CommandStatus::Completed
            },
            response: Some(decision.response.clone()),
            command_updates,
            effect_transitions: command
                .effect_result
                .as_ref()
                .into_iter()
                .filter_map(|lease| {
                    let outcome = decision
                        .events
                        .iter()
                        .find_map(|event| match &event.event {
                            DomainEvent::OperationFinished { id, outcome }
                                if *id == lease.operation =>
                            {
                                Some(outcome)
                            }
                            _ => None,
                        })?;
                    let to = match outcome {
                        tasty_core::OperationOutcome::Failed { .. } => {
                            tasty_event_store::EffectState::Failed
                        }
                        tasty_core::OperationOutcome::Uncertain { .. } => {
                            tasty_event_store::EffectState::Uncertain
                        }
                        _ => tasty_event_store::EffectState::Succeeded,
                    };
                    Some(tasty_event_store::EffectTransition {
                        effect_id: lease.effect_id.clone(),
                        from: tasty_event_store::EffectState::Running,
                        to,
                        resource_generation: lease.resource_generation,
                        attempt: Some(lease.attempt),
                        claim: None,
                        result: Some(decision.response.clone()),
                    })
                })
                .chain(command.cancellation.iter().cloned())
                .collect(),
        })
    }

    fn encode(&self, event: &StreamEvent) -> Result<OpaquePayload, String> {
        journal::to_payload(&event.event).map_err(|e| e.to_string())
    }

    fn payload_refs(&self, event: &StreamEvent) -> Vec<PayloadRef> {
        event
            .event
            .data_refs()
            .into_iter()
            .map(|reference| PayloadRef(reference.0))
            .collect()
    }

    fn apply(&self, state: &mut StructureModels, batch: &StoredBatch) -> Result<(), String> {
        let report = self.report();
        if let Some(event) = batch
            .events
            .iter()
            .find(|event| report.damaged.contains_key(event.stream_id.as_str()))
        {
            return Err(format!(
                "batch {} writes the damaged stream {}",
                batch.cut.batch_id,
                event.stream_id.as_str()
            ));
        }
        journal::apply_all(state, batch).map_err(|e| e.to_string())
    }

    fn load(&self, store: &EventStore) -> Result<StructureModels, String> {
        let (models, report) = journal::load_recoverable(store).map_err(|e| e.to_string())?;
        for (stream, cause) in &report.damaged {
            tracing::warn!(stream, "structure stream left unloaded: {cause}");
        }
        for (snapshot, cause) in &report.skipped_snapshots {
            tracing::warn!(snapshot, "structure snapshot skipped: {cause}");
        }
        *self.report_guard() = report;
        Ok(models)
    }
}

fn new_effect(stream: &str, effect: &tasty_core::StructuralEffect) -> Result<NewEffect, Rejection> {
    use tasty_core::StructuralEffect;
    let (operation, generation, step) = match effect {
        // A close operation has one cleanup attempt identity; each target retains its own activation.
        StructuralEffect::RetireSurfaces { operation, .. } => (operation, 1, "retire"),
        StructuralEffect::ForwardStructure { operation, .. } => (operation, 1, "forward"),
        StructuralEffect::PrepareSurface {
            operation,
            activation_generation,
            ..
        } => (operation, *activation_generation, "prepare"),
    };
    Ok(NewEffect {
        claim_kind: match effect {
            StructuralEffect::PrepareSurface { .. } => tasty_event_store::ClaimKind::Activation,
            StructuralEffect::RetireSurfaces { .. } | StructuralEffect::ForwardStructure { .. } => {
                tasty_event_store::ClaimKind::Obligation
            }
        },
        effect_id: format!("{}/{}", operation.0, step),
        operation_id: operation.0.clone(),
        // This is the durable activation obligation, not the process-local Pty generation.
        resource_generation: generation,
        payload: OpaquePayload {
            type_tag: "structure.surface_effect".into(),
            schema_version: 1,
            bytes: serde_json::to_vec(&super::preparation::RecordedEffect {
                stream: stream.into(),
                instruction: effect.clone(),
            })
            .map_err(|error| Rejection(error.to_string()))?,
        },
        initial: tasty_event_store::EffectState::Pending,
    })
}

fn encoded_resolution(
    changes: &[StreamCommand],
    response: &Option<super::ResponsePlan>,
    completion_view: Option<super::CompletionView>,
) -> Result<Vec<u8>, Rejection> {
    if response.is_none() && completion_view.is_none() {
        return serde_json::to_vec(changes).map_err(|error| Rejection(error.to_string()));
    }
    serde_json::to_vec(&super::response::RecordedResolution {
        version: 1,
        changes: changes.to_vec(),
        response: response.clone(),
        completion_view,
    })
    .map_err(|error| Rejection(error.to_string()))
}
