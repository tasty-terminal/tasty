//! Publish both halves before the shared batch acknowledgement.
use super::*;
use crate::runtime::journaling::layout_stream::LayoutStream;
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
        target.journal_binding = Some(crate::runtime::journaling::journal_product::EngineBinding {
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
    source
        .runtime
        .surface_sizes
        .transfer_to(&mut target.runtime.surface_sizes, id);
    // 크기는 이미 알린 것으로 적었으므로 큐에 오른 이벤트도 함께 옮겨야 마지막 크기가 빠지지 않는다. 프로세스의
    // 시작도 남겨 두면 받는 engine이 쌓는 종료보다 늦게 나갈 수 있다.
    target
        .runtime
        .pending_host_events
        .extend(source.runtime.pending_host_events.extract_if(.., |event| {
            use crate::core::host_event::PendingHostEvent as Event;
            matches!(
                event,
                Event::SurfaceResized { surface_id, .. }
                | Event::ProcessStarted { surface_id, .. }
                | Event::ProcessExited { surface_id, .. } if *surface_id == id
            )
        }));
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

#[cfg(test)]
mod tests {
    use crate::core::host_event::PendingHostEvent as E;

    /// 알린 크기가 큐에 있는 채로 옮겨 가면 이벤트도 받는 engine이 내고, 남은 surface의 이벤트는 그대로 둔다.
    #[test]
    fn a_queued_size_moves_with_its_surface() {
        let mut source = crate::state::tests::test_state().1;
        let mut target = crate::state::tests::two_pane_fixture().1;
        let stays = source
            .core_state
            .workspaces()
            .iter()
            .next()
            .unwrap()
            .all_surface_ids()[0];
        let moved = 201;
        assert_ne!(stays, moved);
        // 구조는 옮겨 간 뒤의 모습이고, 터미널은 이 시험이 보지 않는다.
        drop(target.runtime.terminals.remove(moved));
        for engine in [&mut source, &mut target] {
            drop(engine.borrow_mut().take_pending_host_events());
        }
        let now = std::time::Instant::now();
        for id in [stays, moved] {
            let sizes = &mut source.runtime.surface_sizes;
            assert!(sizes.observe(id, (800, 600), now).is_none());
            let told = sizes
                .observe(id, (700, 600), now)
                .expect("the first change");
            source.borrow_mut().enqueue_host_event(told);
        }
        super::move_runtime(&mut source, &mut target, moved).unwrap();
        // 받는 쪽에서 같은 크기로 그려도 다시 내지 않으므로, 옮긴 이벤트가 유일한 알림이다.
        let sizes = &mut target.runtime.surface_sizes;
        assert!(sizes.observe(moved, (700, 600), now).is_none());
        for (engine, id) in [(&mut source, stays), (&mut target, moved)] {
            let events = crate::app::dispatch::host_events::take_current_host_events(
                &mut engine.borrow_mut(),
            );
            let sizes: Vec<_> = events
                .iter()
                .filter_map(|event| match event {
                    E::SurfaceResized {
                        surface_id,
                        width_px,
                        ..
                    } => Some((*surface_id, *width_px)),
                    _ => None,
                })
                .collect();
            assert_eq!(sizes, [(id, 700)]);
        }
    }

    /// 시작이 큐에 있는 채 옮겨 가면 종료가 옮기기 전에 왔든 받은 engine에서 왔든, 어느 engine을 먼저 비우든 시작이
    /// 종료보다 먼저 나간다.
    /// 생성 알림을 기다리던 시작이면 그 알림이 처음 engine에서 나와도 생성, 시작, 종료 순서다.
    #[test]
    fn a_waiting_start_stays_ahead_of_an_exit_after_its_surface_moves() {
        let services = crate::adapters::ipc::handler::cli_entry_tests::test_core();
        let moved = 201;
        let exit = |surface_id| E::ProcessExited {
            surface_id,
            exit_code: Some(1),
        };
        for source_first in [true, false] {
            for (waits, ended_before) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let mut source = crate::state::tests::test_state().1;
                let mut target = crate::state::tests::two_pane_fixture().1;
                let stays = source
                    .read()
                    .workspace_at(0)
                    .expect("workspace")
                    .all_surface_ids()[0];
                assert_ne!(stays, moved);
                let generation = source.runtime.terminals.generation(stays).expect("live");
                drop(target.runtime.terminals.remove(moved));
                let drain = |source: &mut _, target: &mut _, waits: bool| {
                    let mut sessions = [source, target];
                    if !source_first {
                        sessions.reverse();
                    }
                    let now = std::time::Instant::now();
                    crate::app::dispatch::host_events::drain_host_events(
                        &services,
                        sessions.into_iter(),
                        now,
                        |surface| waits && surface == moved,
                    )
                    .into_iter()
                    .filter_map(|event| match event {
                        E::SurfaceCreated { surface_id, .. } => Some(("created", surface_id)),
                        E::ProcessStarted { surface_id, .. } => Some(("started", surface_id)),
                        E::ProcessExited { surface_id, .. } => Some(("exited", surface_id)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                };
                drop(drain(&mut source, &mut target, false));
                for surface_id in [stays, moved] {
                    source.borrow_mut().enqueue_host_event(E::ProcessStarted {
                        surface_id,
                        generation,
                        pid: 1,
                        command: crate::core::host_event::Unlogged("/bin/sh".into()),
                    });
                }
                if ended_before {
                    source.borrow_mut().enqueue_host_event(exit(moved));
                }
                super::move_runtime(&mut source, &mut target, moved).unwrap();
                if !ended_before {
                    target.borrow_mut().enqueue_host_event(exit(moved));
                }
                let mut order = drain(&mut source, &mut target, waits);
                // 남은 surface의 시작은 처음 engine이 낸다.
                let stayed = order.iter().position(|told| *told == ("started", stays));
                order.remove(stayed.expect("the other surface"));
                let mut wanted = vec![("started", moved), ("exited", moved)];
                if waits {
                    assert_eq!(order, []);
                    source.borrow_mut().enqueue_host_event(E::SurfaceCreated {
                        surface_id: moved,
                        kind: "terminal",
                        tab_id: 1,
                        pane_id: 1,
                        workspace_id: 1,
                        created_by_plugin: None,
                    });
                    order = drain(&mut source, &mut target, false);
                    wanted.insert(0, ("created", moved));
                }
                assert_eq!(
                    order, wanted,
                    "source first {source_first}, waits {waits}, ended before {ended_before}"
                );
            }
        }
    }
}
