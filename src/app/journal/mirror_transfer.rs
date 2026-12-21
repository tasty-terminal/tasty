//! A saved remote workspace has one durable row but owns a live mirror outside the local model.
use super::*;
use crate::runtime::journaling::layout_stream::LayoutStream;
use std::collections::BTreeMap;
use tasty_core::{DomainBatch, DomainEvent, JournalModel, StreamBatch};

impl JournalApplication {
    pub(super) fn publish_mirror_transfer(
        &mut self,
        batch: &StreamBatch,
        before: &BTreeMap<String, JournalModel>,
        sessions: &mut [&mut EngineSession],
    ) -> Result<Vec<EngineId>, String> {
        if batch.streams.len() != 2 {
            return Ok(Vec::new());
        }
        let Some((from, to, row)) = pair(batch) else {
            return Ok(Vec::new());
        };
        let owner = |stream: &str| {
            sessions
                .iter()
                .position(|s| {
                    s.persistence
                        .layout_stream()
                        .is_some_and(|l| l.stream_name() == stream)
                })
                .ok_or("missing mirror owner")
        };
        let [source, target] = sessions
            .get_disjoint_mut([owner(from)?, owner(to)?])
            .map_err(|_| "duplicate mirror owner")?;
        let domain = |name: &str| DomainBatch {
            batch_id: batch.batch_id,
            events: batch.streams[name].clone(),
        };
        let out = domain(from);
        let arrival = domain(to);
        let src = before.get(from).ok_or("missing mirror source")?;
        let dst = before.get(to).ok_or("missing mirror destination")?;
        let layout = LayoutStream::parse(to).ok_or("missing mirror destination layout")?;
        let initialize_target = target.journal_binding.is_none();
        if initialize_target {
            self.bind_popout(source, target, layout)?;
        }
        let mut retired = Vec::new();
        self.capture_batch_obligations(target, &arrival, to)?;
        let ids = projection::apply_mirror_transfer(
            (&mut source.core_state, src, &out),
            (&mut target.core_state, dst, &arrival),
            row,
            initialize_target,
            &mut retired,
        )?;
        source
            .remote
            .client
            .move_row(&mut target.remote.client, row, &ids);
        for mut old in retired {
            target.runtime.orphan_objects.extend(old.take_objects());
        }
        for &id in &ids {
            super::transfer::move_runtime(source, target, id)?;
        }
        self.record_published_session(source, src, &out.events, from, batch.batch_id)?;
        self.record_published_session(target, dst, &arrival.events, to, batch.batch_id)?;
        self.mirror_moves.push((row, source.id, target.id));
        Ok(vec![source.id, target.id])
    }
    pub(crate) fn moving_row(&self, row: Option<u32>) -> bool {
        self.mirror_moves.iter().any(|&(id, _, _)| Some(id) == row)
    }
    pub(crate) fn take_mirror_moves(&mut self) -> Vec<(u32, EngineId, EngineId)> {
        std::mem::take(&mut self.mirror_moves)
    }
}
fn pair(batch: &StreamBatch) -> Option<(&str, &str, u32)> {
    for (from, events) in &batch.streams {
        for event in events {
            let DomainEvent::RemoteRowRemoved { id } = event.event else {
                continue;
            };
            for (to, items) in &batch.streams {
                if to != from
                    && items.iter().any(|x| {
                        matches!(x.event,
                    DomainEvent::RemoteRowSet {id: other, ..} if other == id)
                    })
                {
                    return Some((from, to, id));
                }
            }
        }
    }
    None
}
