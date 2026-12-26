//! 저장 batch ↔ 도메인 batch 변환과 journal에서의 모델 재구성·snapshot 저장.
//!
//! 저장 봉투(`OpaquePayload`)와 도메인 이벤트 본문 사이의 변환은 여기서만 한다. journal 하나에
//! 엔진마다 구조 stream이 하나 있으며 이름은 [`engine_stream`]이 정한다. 구조 stream이 아닌 이벤트는
//! 해석하지 않고 건너뛰며, batch 위치는 모든 엔진 모델에 그대로 넘긴다.

use std::fmt;

#[cfg(test)]
use tasty_core::encode_snapshot;
use tasty_core::{
    CodecError, DomainEvent, EvolveError, JournalModel, MODEL_VERSION, RecordedEvent, StreamBatch,
    StructureModels, decode_event, decode_snapshot, encode_event, evolve_streams,
    is_structure_stream,
};
use tasty_event_store::{EventStore, OpaquePayload, SnapshotId, StoreError, StoredBatch, StreamId};
#[cfg(test)]
use tasty_event_store::{NewSnapshot, PayloadRef, WriterEpoch};

/// 메인 창 엔진의 구조 stream. 이름은 [`LayoutStream`]이 정한다.
///
/// [`LayoutStream`]: crate::runtime::journaling::layout_stream::LayoutStream
pub(crate) fn engine_stream(slot: u32) -> StreamId {
    crate::runtime::journaling::layout_stream::LayoutStream::Slot(slot).to_stream()
}

#[derive(Debug)]
pub(crate) enum JournalError {
    Store(StoreError),
    Codec(CodecError),
    Evolve(EvolveError),
    /// snapshot 모델의 적용 위치가 저장소가 기록한 snapshot 위치와 다르다.
    SnapshotCutMismatch {
        snapshot_id: SnapshotId,
        stored: Option<u64>,
        model: Option<u64>,
    },
    /// 읽으려는 stream의 기록이 손상됐다.
    DamagedStream {
        stream: String,
        cause: String,
    },
    /// 아직 적용한 batch가 없는 모델은 snapshot으로 저장하지 않는다.
    #[cfg(test)]
    NothingApplied,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => write!(f, "{error}"),
            Self::Codec(error) => write!(f, "{error}"),
            Self::Evolve(error) => write!(f, "{error}"),
            Self::SnapshotCutMismatch {
                snapshot_id,
                stored,
                model,
            } => write!(
                f,
                "snapshot {snapshot_id} is at batch {stored:?}, but its model says {model:?}"
            ),
            Self::DamagedStream { stream, cause } => {
                write!(f, "stream {stream} has damaged records: {cause}")
            }
            #[cfg(test)]
            Self::NothingApplied => f.write_str("the model has no applied batch to snapshot"),
        }
    }
}

impl std::error::Error for JournalError {}

impl From<StoreError> for JournalError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<CodecError> for JournalError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<EvolveError> for JournalError {
    fn from(error: EvolveError) -> Self {
        Self::Evolve(error)
    }
}

/// 도메인 이벤트를 저장 봉투에 담는다.
pub(crate) fn to_payload(event: &DomainEvent) -> Result<OpaquePayload, CodecError> {
    let encoded = encode_event(event)?;
    Ok(OpaquePayload {
        type_tag: encoded.type_tag,
        schema_version: encoded.schema_version,
        bytes: encoded.bytes,
    })
}

/// 저장 batch에서 엔진 구조 stream 이벤트만 stream별로 해석한다. 모르는 tag·version이면 멈춘다.
pub(crate) fn stream_batch(batch: &StoredBatch) -> Result<StreamBatch, CodecError> {
    let mut out = StreamBatch {
        batch_id: batch.cut.batch_id,
        streams: Default::default(),
    };
    for stored in &batch.events {
        if !is_structure_stream(stored.stream_id.as_str()) {
            continue;
        }
        let payload = &stored.payload;
        out.streams
            .entry(stored.stream_id.as_str().to_owned())
            .or_default()
            .push(RecordedEvent {
                revision: stored.stream_revision,
                event: decode_event(&payload.type_tag, payload.schema_version, &payload.bytes)?,
            });
    }
    Ok(out)
}

/// 저장 batch 하나를 모든 엔진 모델에 적용한다. 해석이나 적용이 실패하면 어느 모델도 바뀌지 않는다.
pub(crate) fn apply_all(
    models: &mut StructureModels,
    batch: &StoredBatch,
) -> Result<(), JournalError> {
    evolve_streams(models, &stream_batch(batch)?)?;
    Ok(())
}

/// 저장 batch 하나를 엔진 stream 하나의 모델에 적용한다. 다른 stream은 해석만 하고 적용하지 않는다.
#[cfg(test)]
pub(crate) fn apply(
    model: &mut JournalModel,
    stream: &StreamId,
    batch: &StoredBatch,
) -> Result<(), JournalError> {
    let mut decoded = stream_batch(batch)?;
    let events = decoded.streams.remove(stream.as_str()).unwrap_or_default();
    tasty_core::evolve(
        model,
        &tasty_core::DomainBatch {
            batch_id: decoded.batch_id,
            events,
        },
    )?;
    Ok(())
}

/// 가장 최근의 검증된 snapshot과 그 뒤 batch로 모든 엔진 모델을 만든다. snapshot이 없으면 전체 로그를 쓴다.
/// snapshot 내용을 해석하지 못하면 다른 snapshot으로 넘어가지 않고 오류로 중단한다.
pub(crate) fn load_all(store: &EventStore) -> Result<StructureModels, JournalError> {
    let replay = store.snapshot_and_tail(MODEL_VERSION)?;
    let mut models = match replay.snapshot {
        Some(snapshot) => {
            let models = decode_snapshot(snapshot.model_version, &snapshot.bytes)?;
            if models.batch != snapshot.cut.last_batch {
                return Err(JournalError::SnapshotCutMismatch {
                    snapshot_id: snapshot.snapshot_id,
                    stored: snapshot.cut.last_batch,
                    model: models.batch,
                });
            }
            models
        }
        None => StructureModels::default(),
    };
    for batch in &replay.tail {
        apply_all(&mut models, batch)?;
    }
    Ok(models)
}

/// 복원 가능한 범위만 적재했을 때 빠진 것. 비어 있으면 저장소 전체를 그대로 적재했다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LoadReport {
    /// 적재하지 못한 구조 stream과 원인. 이 stream의 원본 행은 그대로 남는다.
    pub(crate) damaged: std::collections::BTreeMap<String, String>,
    /// checksum은 맞지만 해석하지 못해 건너뛴 snapshot과 원인.
    pub(crate) skipped_snapshots: Vec<(SnapshotId, String)>,
}

impl LoadReport {
    pub(crate) fn is_clean(&self) -> bool {
        self.damaged.is_empty() && self.skipped_snapshots.is_empty()
    }
}

/// [`load_all`]과 같되 손상을 그 범위로 한정한다.
///
/// - 해석하지 못한 snapshot은 건너뛰고 더 이전 snapshot이나 로그 처음부터 다시 읽는다. 보존 경계
///   위에 기반이 남지 않으면 오류다.
/// - 해석·적용하지 못한 batch는 적용하지 않고, 그 batch가 담은 모든 구조 stream을 손상으로 표시한다.
///   batch는 원자 단위이므로 일부 stream에만 적용하지 않는다.
/// - 손상된 stream을 함께 바꾸는 이후 batch도 같은 이유로 적용하지 않고 그 stream들을 손상으로 표시한다.
/// - 손상된 stream은 결과 모델에서 빠진다. 나머지 stream과 batch 위치는 정상으로 이어진다.
pub(crate) fn load_recoverable(
    store: &EventStore,
) -> Result<(StructureModels, LoadReport), JournalError> {
    let mut report = LoadReport::default();
    let (mut models, tail) = loop {
        let excluded: Vec<_> = report.skipped_snapshots.iter().map(|(id, _)| *id).collect();
        let replay = store.snapshot_and_tail_excluding(MODEL_VERSION, &excluded)?;
        let Some(snapshot) = replay.snapshot else {
            break (StructureModels::default(), replay.tail);
        };
        match decode_snapshot(snapshot.model_version, &snapshot.bytes) {
            Ok(models) if models.batch == snapshot.cut.last_batch => break (models, replay.tail),
            Ok(models) => report.skipped_snapshots.push((
                snapshot.snapshot_id,
                JournalError::SnapshotCutMismatch {
                    snapshot_id: snapshot.snapshot_id,
                    stored: snapshot.cut.last_batch,
                    model: models.batch,
                }
                .to_string(),
            )),
            Err(error) => report
                .skipped_snapshots
                .push((snapshot.snapshot_id, error.to_string())),
        }
    };
    for batch in &tail {
        apply_recoverable(&mut models, batch, &mut report.damaged)?;
    }
    Ok((models, report))
}

fn apply_recoverable(
    models: &mut StructureModels,
    batch: &StoredBatch,
    damaged: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), JournalError> {
    let streams: std::collections::BTreeSet<String> = batch
        .events
        .iter()
        .map(|event| event.stream_id.as_str())
        .filter(|stream| is_structure_stream(stream))
        .map(str::to_owned)
        .collect();
    let id = batch.cut.batch_id;
    let failure = if let Some(stream) = streams.iter().find(|stream| damaged.contains_key(*stream))
    {
        Some(format!(
            "batch {id} also changes the damaged stream {stream}"
        ))
    } else {
        // 정상 batch는 committed replay 경계인 apply_all로 적용한다. 실패하면 모델은 바뀌지 않는다.
        apply_all(models, batch)
            .err()
            .map(|error| format!("batch {id}: {error}"))
    };
    let Some(cause) = failure else {
        return Ok(());
    };
    for stream in streams {
        models.streams.remove(&stream);
        damaged.entry(stream).or_insert_with(|| cause.clone());
    }
    // 건너뛴 batch도 위치는 지나간다. 구조 이벤트를 비운 같은 batch를 같은 replay 경계로 적용해
    // 남은 stream의 적용 위치만 옮긴다.
    apply_all(
        models,
        &StoredBatch {
            cut: batch.cut.clone(),
            command_id: batch.command_id.clone(),
            events: Vec::new(),
        },
    )
}

/// 엔진 stream 하나의 모델. 이벤트가 아직 없는 엔진이면 빈 모델이다. 다른 stream의 손상은 막지 않고,
/// 이 stream이 손상됐으면 오류다.
pub(crate) fn load(store: &EventStore, stream: &StreamId) -> Result<JournalModel, JournalError> {
    let (models, mut report) = load_recoverable(store)?;
    match report.damaged.remove(stream.as_str()) {
        Some(cause) => Err(JournalError::DamagedStream {
            stream: stream.as_str().to_owned(),
            cause,
        }),
        None => Ok(models.stream(stream.as_str())),
    }
}

/// 전체 로그만으로 모든 엔진 모델을 만든다. snapshot+tail 결과와 대조할 때 쓴다.
#[cfg(test)]
pub(crate) fn full_replay(store: &EventStore) -> Result<StructureModels, JournalError> {
    let mut models = StructureModels::default();
    for batch in store.read_batches_after(None, usize::MAX)? {
        apply_all(&mut models, &batch)?;
    }
    Ok(models)
}

/// 모든 엔진 모델을 마지막 적용 batch 위치의 snapshot 하나로 저장한다. surface 자료 참조를 함께 pin한다.
#[cfg(test)]
pub(crate) fn save_snapshot(
    store: &mut EventStore,
    epoch: WriterEpoch,
    models: &StructureModels,
) -> Result<SnapshotId, JournalError> {
    let batch_id = models.batch.ok_or(JournalError::NothingApplied)?;
    let referenced_payloads = models
        .streams
        .values()
        .flat_map(JournalModel::data_refs)
        .map(|d| PayloadRef(d.0))
        .collect();
    Ok(store.save_snapshot(
        epoch,
        &NewSnapshot {
            batch_id,
            model_version: MODEL_VERSION,
            bytes: encode_snapshot(models)?,
            referenced_payloads,
        },
    )?)
}
