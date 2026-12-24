//! Persist immutable runtime captures on the storage worker, before deciding their reference facts.
use super::*;
use crate::runtime::journaling::journal_product::{EngineBinding, StreamCommand};
use crate::runtime::surfaces::surface_capture::CapturedSurface;

pub(super) fn persist(
    executor: &Executor<StructureDecider>,
    ticket: u64,
    binding: EngineBinding,
    captures: Vec<CapturedSurface>,
    drop_uncaptured_scrollback: bool,
) -> Result<ResultValue, String> {
    executor
        .with_state(|_| ())
        .map_err(|error| error.to_string())?;
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"tasty-surface-capture-v1");
    hash.update([u8::from(drop_uncaptured_scrollback)]);
    let header = serde_json::to_vec(&binding).map_err(|error| error.to_string())?;
    hash.update((header.len() as u64).to_le_bytes());
    hash.update(&header);
    for capture in &captures {
        let header = serde_json::to_vec(&(capture.surface, &capture.kind, capture.activation))
            .map_err(|error| error.to_string())?;
        hash.update((header.len() as u64).to_le_bytes());
        hash.update(&header);
        hash.update((capture.bytes.len() as u64).to_le_bytes());
        hash.update(&capture.bytes);
    }
    let digest = hash.finalize().to_vec();
    let (key, changes) = {
        let mut inner = executor.inner.lock().map_err(|error| error.to_string())?;
        let epoch = inner.epoch;
        let key = tasty_event_store::CommandKey {
            caller_scope: "surface-capture".into(),
            idempotency_key: format!("{}/{ticket}", epoch.0),
        };
        match inner
            .store
            .lookup_command(&key, &digest)
            .map_err(|error| error.to_string())?
        {
            CommandLookup::Hit(record) => return Ok(ResultValue::Stored(record)),
            CommandLookup::DigestMismatch(_) => {
                return Err("capture identity conflicts with prior request".into());
            }
            CommandLookup::Miss => {}
        }
        if binding.journal_id != inner.store.journal_id() || binding.runtime_epoch != epoch.0 {
            return Err("capture belongs to another journal runtime".into());
        }
        let model = inner
            .state
            .streams
            .get(&binding.stream)
            .ok_or("capture stream missing")?;
        if model.engine_retired || model.engine_incarnation != binding.incarnation {
            return Err("capture belongs to a retired engine".into());
        }
        let observed: std::collections::HashSet<u32> =
            captures.iter().map(|capture| capture.surface).collect();
        // Removed/replaced instances are stale observations, never a reason to write to their successors.
        let mut captures: Vec<_> = captures
            .into_iter()
            .filter(|capture| {
                model.surfaces.get(&capture.surface).is_some_and(|surface| {
                    surface.kind == capture.kind
                        && surface.activation.map(|activation| activation.generation)
                            == capture.activation
                })
            })
            .collect();
        if drop_uncaptured_scrollback {
            captures.extend(without_scrollback(&inner.store, model, &observed)?);
        }
        let high_water = inner
            .state
            .streams
            .values()
            .flat_map(|model| model.surfaces.values())
            .map(|surface| surface.content_generation)
            .max()
            .unwrap_or(0);
        let next = inner
            .store
            .next_unreserved_id("capture")
            .map_err(|error| error.to_string())?;
        if next <= high_water {
            inner
                .store
                .reserve_ids(epoch, "capture", high_water - next + 1, i64::MAX as u64)
                .map_err(|error| error.to_string())?;
        }
        // Later requests wait behind this capture, so the number of disk syncs must not grow with
        // the number of surfaces: one commit reserves every generation, and one stores the payloads
        // unless their total exceeds the store's write limit.
        let mut changes = Vec::new();
        let mut stored = Vec::new();
        if !captures.is_empty() {
            let generations = inner
                .store
                .reserve_ids(epoch, "capture", captures.len() as u64, i64::MAX as u64)
                .map_err(|error| error.to_string())?;
            let holder = format!("admission/{}/{ticket}", epoch.0);
            let contents: Vec<_> = captures.iter().map(|c| c.bytes.as_slice()).collect();
            let references = inner
                .store
                .put_payload_groups_pinned(epoch, &contents, &holder)
                .map_err(|error| error.to_string())?;
            stored = generations.ids().zip(references).collect();
        }
        for (capture, (generation, reference)) in captures.into_iter().zip(stored) {
            changes.push(StreamCommand {
                stream: binding.stream.clone(),
                command: tasty_core::StructuralCommand::RecordCapture {
                    surface: capture.surface,
                    kind: capture.kind,
                    activation: capture.activation,
                    content_generation: generation,
                    snapshot_schema: 1,
                    data: tasty_core::DataRef(reference.0),
                },
            });
        }
        (key, changes)
    };
    executor
        .execute(&ExecuteRequest {
            key: Some(key),
            actor: "system".into(),
            origin: "surface-capture".into(),
            causation_id: None,
            command: ResolvedCommand {
                original_digest: digest,
                response: None,
                changes,
                effect_result: None,
                cancellation: None,
                completion_view: None,
                original_results: Default::default(),
            },
        })
        .map(ResultValue::Executed)
        .map_err(|error| error.to_string())
}

/// 내용 복원이 꺼진 뒤에는 이번 capture가 관측하지 못한 terminal(아직 활성화하지 않은 지연
/// placeholder 등)의 현재 payload도 이전 scrollback을 복원 원본으로 남기지 않는다. cwd·복원 명령은
/// 그대로 두고 scrollback과 legacy 파일 참조만 뺀 새 불변 payload를 현재 activation에 기록한다.
/// 이전 payload는 지우지 않는다. 다른 holder(undo·snapshot)가 없으면 payload GC가 정리한다.
fn without_scrollback(
    store: &tasty_event_store::EventStore,
    model: &tasty_core::JournalModel,
    observed: &std::collections::HashSet<u32>,
) -> Result<Vec<CapturedSurface>, String> {
    use crate::core::layout_persistence::import::surface_data::SurfaceData;
    let mut stripped = Vec::new();
    for (id, surface) in &model.surfaces {
        if surface.kind != "terminal" || observed.contains(id) {
            continue;
        }
        let Some(reference) = surface.data else {
            continue;
        };
        let bytes = store
            .read_payload(tasty_event_store::PayloadRef(reference.0))
            .map_err(|error| error.to_string())?;
        let SurfaceData::Terminal {
            cwd,
            restore_command,
            scrollback_ref,
            scrollback,
        } = (match SurfaceData::decode(&bytes) {
            Ok(data) => data,
            Err(error) => {
                tracing::warn!(surface = id, %error, "lazy terminal payload could not be decoded");
                continue;
            }
        })
        else {
            continue;
        };
        if scrollback.is_none() && scrollback_ref.is_none() {
            continue;
        }
        let data = SurfaceData::Terminal {
            cwd,
            restore_command,
            scrollback_ref: None,
            scrollback: None,
        };
        stripped.push(CapturedSurface {
            surface: *id,
            kind: surface.kind.clone(),
            activation: surface.activation.map(|activation| activation.generation),
            bytes: data.encode().map_err(|error| error.to_string())?,
            restore_pending: false,
            history: None,
        });
    }
    Ok(stripped)
}

/// The close command must already be pinned before this optional write.
/// Never downgrade an obsolete generation, a corrupt record, or a failed command write.
fn undo_payload(
    result: tasty_event_store::StoreResult<tasty_event_store::PayloadRef>,
) -> Result<Option<tasty_event_store::PayloadRef>, String> {
    match result {
        Ok(reference) => Ok(Some(reference)),
        Err(tasty_event_store::StoreError::Sqlite(error))
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) =>
        {
            tracing::warn!("no space for closed item history: {error}");
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}

/// A user close snapshots the canonical removed subtree. Lazy payload/seed references are copied
/// without opening a factory, while live observations replace only the matching captured instances.
pub(super) fn closed(
    executor: &Executor<StructureDecider>,
    ticket: u64,
    binding: EngineBinding,
    target: tasty_core::CloseTarget,
    display_name: Option<String>,
    captures: Vec<CapturedSurface>,
    view: super::super::CompletionView,
) -> Result<(tasty_core::DataRef, Option<tasty_core::UndoCapture>, bool), String> {
    executor
        .with_state(|_| ())
        .map_err(|error| error.to_string())?;
    let mut inner = executor.inner.lock().map_err(|error| error.to_string())?;
    let epoch = inner.epoch;
    let holder = format!("admission/{}/{ticket}", epoch.0);
    if binding.journal_id != inner.store.journal_id() || binding.runtime_epoch != epoch.0 {
        return Err("close capture journal runtime changed".into());
    }
    let model = inner
        .state
        .streams
        .get(&binding.stream)
        .ok_or("close capture stream missing")?;
    if model.engine_retired || model.engine_incarnation != binding.incarnation {
        return Err("close capture engine is retired".into());
    }
    let snapshot = tasty_core::ClosedSnapshot::capture(model, target);
    let input = serde_json::to_vec(&target).map_err(|error| error.to_string())?;
    let input = inner
        .store
        .put_admission_payload_pinned(epoch, &input, &holder)
        .map_err(|error| error.to_string())?;
    let Some(mut snapshot) = snapshot else {
        return Ok((tasty_core::DataRef(input.0), None, false));
    };
    snapshot.presentation = tasty_core::UndoPresentation {
        focused_panes: view
            .focused_panes
            .into_iter()
            .filter(|(workspace, _)| snapshot.workspaces.contains_key(workspace))
            .collect(),
        selected_tabs: view
            .selected_tabs
            .into_iter()
            .filter(|(pane, _)| snapshot.panes.contains_key(pane))
            .collect(),
        selected_surfaces: view
            .selected_surfaces
            .into_iter()
            .filter(|(tab, _)| snapshot.tabs.contains_key(tab))
            .collect(),
    };
    for capture in captures {
        let surface = snapshot
            .surfaces
            .get_mut(&capture.surface)
            .ok_or("capture is outside the closed subtree")?;
        if surface.kind != capture.kind
            || surface.activation.map(|activation| activation.generation) != capture.activation
        {
            return Err("closed snapshot observed an obsolete kind instance".into());
        }
        let Some(reference) = undo_payload(inner.store.put_admission_payload_pinned(
            epoch,
            &capture.bytes,
            &holder,
        ))?
        else {
            return Ok((tasty_core::DataRef(input.0), None, true));
        };
        surface.data = Some(tasty_core::DataRef(reference.0));
        surface.snapshot_schema = 1;
    }
    if snapshot.root.kind == tasty_core::IdKind::Surface {
        snapshot.tab_name = display_name.or(snapshot.tab_name);
    }
    let retained = snapshot.data_refs();
    let bytes = serde_json::to_vec(&snapshot).map_err(|error| error.to_string())?;
    let Some(reference) = undo_payload(
        inner
            .store
            .put_admission_payload_pinned(epoch, &bytes, &holder),
    )?
    else {
        return Ok((tasty_core::DataRef(input.0), None, true));
    };
    Ok((
        tasty_core::DataRef(input.0),
        Some(tasty_core::UndoCapture {
            snapshot: tasty_core::DataRef(reference.0),
            retained,
        }),
        false,
    ))
}

/// Called only after the entire publication batch has been acknowledged. A failed transaction
/// leaves the previous checkpoint, snapshots and live pins intact; it does not undo domain commit.
pub(super) fn checkpoint(
    executor: &Executor<StructureDecider>,
    readers: &crate::runtime::journaling::journal_payload::PayloadReaders,
) -> Result<(), String> {
    // 손상 범위가 있는 동안에는 snapshot·압축·GC·manifest 삭제를 하지 않는다. 새 snapshot은 빠진
    // stream을 담지 못하고, 압축은 읽지 못한 원본 행을 지울 수 있다.
    if !executor.decider().report().is_clean() {
        tracing::debug!("structure checkpoint skipped while damaged journal records are kept");
        return Ok(());
    }
    // 보존 pin을 걸지 못한 복원 실패 원본이 남으면 GC가 지울 수 있으므로 쉰다.
    if let Err(error) = super::retry_unpreserved(executor) {
        tracing::warn!(%error, "structure checkpoint skipped");
        return Ok(());
    }
    let mut inner = executor.inner.lock().map_err(|error| error.to_string())?;
    let Some(batch_id) = inner.state.batch else {
        return Ok(());
    };
    const CONSUMER: &str = "structure-maintenance";
    let epoch = inner.epoch;
    for (key, incarnation) in inner
        .store
        .restore_manifest_bindings()
        .map_err(|error| error.to_string())?
    {
        let Some(layout) =
            crate::runtime::journaling::layout_stream::LayoutStream::parse_view_key(&key)
        else {
            continue;
        };
        let stream = layout.stream_name();
        if inner.state.streams.get(&stream).is_some_and(|model| {
            model.engine_incarnation > incarnation
                || (model.engine_incarnation == incarnation && model.engine_retired)
        }) {
            inner
                .store
                .delete_restore_manifest(epoch, &key, incarnation)
                .map_err(|error| error.to_string())?;
        }
    }
    let current = inner
        .store
        .checkpoint(CONSUMER, tasty_core::MODEL_VERSION)
        .map_err(|error| error.to_string())?
        .is_some_and(|cut| cut.last_batch == Some(batch_id));
    let epoch = inner.epoch;
    if current {
        let target = inner
            .store
            .snapshot_and_tail(tasty_core::MODEL_VERSION)
            .map_err(|error| error.to_string())?
            .snapshot
            .ok_or("maintenance snapshot missing")?
            .snapshot_id;
        let models = inner.state.clone();
        super::manifest_rebase::rebase(&mut inner.store, epoch, &models, target)?;
        return readers.with_refs(|references| {
            inner
                .store
                .replace_payload_holder(epoch, "structure-readers", &references)
                .map_err(|error| error.to_string())?;
            // Snapshot success and compaction failure have separate transaction outcomes. Retry
            // maintenance at the same cut without producing another identical domain snapshot.
            inner
                .store
                .compact_history(epoch, tasty_core::MODEL_VERSION)
                .map_err(|error| error.to_string())?;
            inner
                .store
                .gc_payloads(epoch)
                .map_err(|error| error.to_string())?;
            Ok(())
        });
    }
    let mut snapshot = tasty_event_store::NewSnapshot {
        batch_id,
        model_version: tasty_core::MODEL_VERSION,
        bytes: tasty_core::encode_snapshot(&inner.state).map_err(|error| error.to_string())?,
        referenced_payloads: inner
            .state
            .streams
            .values()
            .flat_map(tasty_core::JournalModel::data_refs)
            .map(|reference| tasty_event_store::PayloadRef(reference.0))
            .collect(),
    };
    let epoch = inner.epoch;
    readers.with_refs(|references| {
        inner
            .store
            .replace_payload_holder(epoch, "structure-readers", &references)
            .map_err(|error| error.to_string())?;
        snapshot.referenced_payloads.extend(references);
        let target = inner
            .store
            .save_live_snapshot(epoch, &snapshot, CONSUMER)
            .map_err(|error| error.to_string())?;
        let models = inner.state.clone();
        super::manifest_rebase::rebase(&mut inner.store, epoch, &models, target)?;
        inner
            .store
            .compact_history(epoch, tasty_core::MODEL_VERSION)
            .map_err(|error| error.to_string())?;
        Ok(())
    })?;
    Ok(())
}

/// The draft owns structure/live values and immutable refs, so late completion cannot capture a
/// successor surface or change the originating View's selection.
pub(super) fn preset(
    executor: &Executor<StructureDecider>,
    draft: crate::intent::preset_capture::PresetCaptureDraft,
) -> Result<(crate::intent::ClonedPreset, String), String> {
    let inner = executor.inner.lock().map_err(|error| error.to_string())?;
    let result = draft.resolve(&inner.store)?;
    let bytes = match &result.0 {
        crate::intent::ClonedPreset::Workspace(value) => serde_json::to_vec(value),
        crate::intent::ClonedPreset::Pane(value) => serde_json::to_vec(value),
        crate::intent::ClonedPreset::Tab(value) => serde_json::to_vec(value),
    }
    .map_err(|error| error.to_string())?;
    if bytes.len().saturating_add(result.1.len())
        > crate::runtime::journaling::journal_product::MAX_PRESET_CAPTURE_BYTES
    {
        return Err("resolved preset exceeds response byte limit".into());
    }
    Ok(result)
}

#[cfg(feature = "gui")]
pub(super) fn save_view(
    executor: &Executor<StructureDecider>,
    home: &std::path::Path,
    view: &super::super::view_record::StoredView,
) -> Result<ResultValue, String> {
    let mut inner = executor.inner.lock().map_err(|error| error.to_string())?;
    if view.binding.journal_id != inner.store.journal_id()
        || view.binding.runtime_epoch != inner.epoch.0
        || inner
            .state
            .streams
            .get(&view.binding.stream)
            .is_none_or(|model| {
                model.engine_retired
                    || model.engine_incarnation != view.binding.incarnation
                    || model.applied.revision < view.binding.revision
                    || model.applied.batch < view.binding.published_cut
            })
    {
        return Err("View snapshot belongs to a retired engine binding".into());
    }
    // View 저장은 지금 모델로 domain snapshot을 쓰고 cache snapshot을 정리한다. 손상 범위가 있으면
    // 그 snapshot에 빠진 stream이 없어 다음 실행이 손상을 다시 찾지 못하고, 정리가 읽지 못한
    // snapshot 원본 행을 지울 수 있으므로 checkpoint처럼 쉰다.
    if !executor.decider().report().is_clean() {
        tracing::debug!("View checkpoint deferred while damaged journal records are kept");
        return Ok(ResultValue::ViewDeferred);
    }
    let snapshot = tasty_event_store::NewSnapshot {
        batch_id: inner
            .state
            .batch
            .ok_or("cannot save a View before domain publication")?,
        model_version: tasty_core::MODEL_VERSION,
        bytes: tasty_core::encode_snapshot(&inner.state).map_err(|error| error.to_string())?,
        referenced_payloads: inner
            .state
            .streams
            .values()
            .flat_map(tasty_core::JournalModel::data_refs)
            .map(|reference| tasty_event_store::PayloadRef(reference.0))
            .collect(),
    };
    let epoch = inner.epoch;
    super::super::view_record::save(&mut inner.store, epoch, &snapshot, home, view)?;
    Ok(ResultValue::ViewSaved)
}

#[cfg(test)]
mod optional_undo_tests {
    use super::undo_payload;
    #[test]
    fn only_a_full_disk_can_skip_an_optional_write() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE t(data BLOB); PRAGMA max_page_count=2;")
            .unwrap();
        let full = db
            .execute("INSERT INTO t VALUES(zeroblob(1000000))", [])
            .unwrap_err();
        assert!(undo_payload(Err(full.into())).unwrap().is_none());
        let missing = db.execute("INSERT INTO missing VALUES(1)", []).unwrap_err();
        assert!(undo_payload(Err(missing.into())).is_err());
        assert!(undo_payload(Err(tasty_event_store::StoreError::GroupAborted)).is_err());
        db.execute("INSERT INTO t VALUES(1)", []).unwrap();
    }
}
