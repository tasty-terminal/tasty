//! Publish both halves before the shared batch acknowledgement.
use super::*;
use crate::runtime::layout_stream::LayoutStream;
use std::collections::BTreeMap;
use tasty_core::{DomainBatch, DomainEvent, JournalModel, StreamBatch};
impl JournalApplication {
    pub(super) fn bind_popout(
        &mut self,
        source: &EngineSession,
        target: &mut EngineSession,
        layout: LayoutStream,
    ) -> Result<(), String> {
        let binding = source
            .journal_binding
            .as_ref()
            .ok_or("missing pop-out source binding")?;
        target.journal_binding = Some(crate::runtime::journal_product::EngineBinding {
            journal_id: binding.journal_id.clone(),
            stream: layout.stream_name(),
            incarnation: 1,
            runtime_epoch: binding.runtime_epoch,
            published_cut: None,
            revision: None,
        });
        self.restorations.register(target.id);
        self.restorations.finish_bootstrap(target.id);
        target.runtime.child_terminals.bind_owner(Some(layout));
        Ok(())
    }
    pub(super) fn publish_transfer(
        &mut self,
        batch: &StreamBatch,
        before: &BTreeMap<String, JournalModel>,
        sessions: &mut [&mut EngineSession],
    ) -> Result<Vec<EngineId>, String> {
        let Some((to, tree)) = batch.streams.iter().find_map(|(name, events)| {
            events.iter().find_map(|e| match &e.event {
                DomainEvent::StructureReceived { tree } => Some((name, tree)),
                _ => None,
            })
        }) else {
            return self.publish_mirror_transfer(batch, before, sessions);
        };
        if batch.streams.len() != 2 {
            return Err("expected two transfer streams".into());
        }
        let from = batch
            .streams
            .keys()
            .find(|s| *s != to)
            .ok_or("source stream missing")?;
        let owner = |stream: &str| {
            sessions
                .iter()
                .position(|s| {
                    s.journal_binding
                        .as_ref()
                        .is_some_and(|b| b.stream == stream)
                        || (s.journal_binding.is_none()
                            && tree.pop_out().is_some()
                            && s.persistence
                                .layout_stream()
                                .is_some_and(|layout| layout.stream_name() == stream))
                })
                .ok_or("transfer owner disappeared")
        };
        let [source, target] = sessions
            .get_disjoint_mut([owner(from)?, owner(to)?])
            .map_err(|_| "duplicate transfer owner")?;
        let domain = |stream: &str| DomainBatch {
            batch_id: batch.batch_id,
            events: batch.streams[stream].clone(),
        };
        let out = domain(from);
        let arrival = domain(to);
        let src = before.get(from).ok_or("transfer source not captured")?;
        let dst = before.get(to).ok_or("transfer target not captured")?;
        let layout = LayoutStream::parse(to).ok_or("transfer has no target layout")?;
        if tree.pop_out().is_some() {
            self.bind_popout(source, target, layout)?;
        }
        self.capture_batch_obligations(target, &arrival, to)?;
        let mut retired = Vec::new();
        tasty_core::projection::apply_transfer(
            (&mut source.core_state, src, &out),
            (&mut target.core_state, dst, &arrival),
            &mut retired,
        )?;
        for mut retired in retired {
            target.runtime.orphan_objects.extend(retired.take_objects());
        }
        let owners: BTreeMap<_, _> = tree.surface_ids().map(|id| (id, layout)).collect();
        for &id in owners.keys() {
            move_runtime(source, target, id)?;
        }
        source.runtime.child_terminals.reassign(&owners, false);
        target.runtime.child_terminals.reassign(&owners, true);
        source
            .borrow_mut()
            .observe_committed_structure(src, &out.events);
        target
            .borrow_mut()
            .observe_committed_structure(dst, &arrival.events);
        self.record_published_session(source, src, &out.events, from, batch.batch_id)?;
        self.record_published_session(target, dst, &arrival.events, to, batch.batch_id)?;
        Ok(vec![source.id, target.id])
    }
}
pub(super) fn move_runtime(
    source: &mut EngineSession,
    target: &mut EngineSession,
    id: u32,
) -> Result<(), String> {
    source
        .runtime
        .terminals
        .transfer_to(&mut target.runtime.terminals, id)?;
    if let Some(lines) = source.runtime.pending_scrollback_inject.remove(&id) {
        target.runtime.pending_scrollback_inject.insert(id, lines);
    }
    target.runtime.pending_submits.extend(
        source
            .runtime
            .pending_submits
            .extract_if(.., |item| item.surface() == id),
    );
    let (from, to) = (&mut source.live, &mut target.live);
    macro_rules! maps {
        ($($field:ident),*)=>{$(if let Some(v)=from.$field.remove(&id){to.$field.insert(id,v);})*};
    }
    maps!(
        surface_titles,
        last_key_input,
        shell_origins,
        shell_integration_first_output_at,
        prompt_shown,
        foreground_names,
        foreground_generation,
        surface_messages
    );
    macro_rules! sets{
        ($($field:ident),*)=>{$(if from.$field.remove(&id){to.$field.insert(id);})*};
    }
    sets!(
        busy_surfaces,
        mouse_capture_disabled_surfaces,
        shell_integration_boundary_seen,
        shell_integration_hint_requested,
        disconnected_surfaces
    );
    to.surface_next_message_id = to.surface_next_message_id.max(from.surface_next_message_id);
    from.attention.transfer_to(&mut to.attention, id);
    to.display_modes.set(id, from.display_modes.get(id));
    from.display_modes.forget(id);
    Ok(())
}
