//! Bounded worker completion pump and atomic installation before publication acknowledgement.
use super::*;
use crate::runtime::journaling::layout_stream::LayoutStream;

impl JournalApplication {
    pub(super) fn poll_initial(
        &mut self,
        sessions: &mut [&mut EngineSession],
        mut plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        #[cfg(feature = "gui")]
        self.poll_boot_release(plugins.as_deref_mut());
        const MAX_COMPLETIONS: usize = 16;
        for _ in 0..MAX_COMPLETIONS {
            if self.started {
                self.drive_pending_work(sessions, plugins.as_deref_mut())?;
            }
            // Installation starts only from a received Publish completion.
            #[cfg(test)]
            if self.holds_private_candidate(sessions) {
                return Ok(());
            }
            let completion = match self.worker.try_recv() {
                Ok(value) => value,
                Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(()),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err("structure journal worker stopped during bootstrap".into());
                }
            };
            match completion {
                Completion::Ready {
                    cut,
                    bootstrap,
                    runtime_epoch,
                    damage,
                    legacy_slots,
                    ..
                } => {
                    self.legacy_slots = legacy_slots.into_iter().collect();
                    for layout in damage.damaged.keys().filter_map(|s| LayoutStream::parse(s)) {
                        match layout {
                            LayoutStream::Slot(slot) => {
                                self.damaged_slots.insert(slot);
                            }
                            LayoutStream::Display(id) => self.known_displays.mark_damaged(id),
                        }
                    }
                    self.report_load_damage(&damage);
                    self.accept_bootstrap(cut, bootstrap, runtime_epoch, sessions)?;
                }
                Completion::StartupFailed(failure) => {
                    let detail = failure.to_string();
                    #[cfg(feature = "gui")]
                    {
                        self.startup_failure = Some(failure);
                    }
                    return Err(detail);
                }
                Completion::Halted(error) => return Err(error),
                Completion::Publish {
                    batch,
                    before,
                    engine_binding,
                    #[cfg(test)]
                        commit_statistics: _,
                } => {
                    self.publish_batch(
                        batch,
                        before,
                        engine_binding,
                        sessions,
                        plugins.as_deref_mut(),
                    )?;
                }
                Completion::Finished { ticket, result } => {
                    self.accept_finished(ticket, result, sessions, plugins.as_deref_mut())?;
                }
            }
        }
        // A continuously producing worker must not monopolize the event loop. Request another
        // turn even if its earlier wake was coalesced while this bounded batch was consumed.
        (self.wake)();
        Ok(())
    }

    #[cfg(test)]
    fn holds_private_candidate(&self, sessions: &[&mut EngineSession]) -> bool {
        let Some(generation) = self.hold_while_private else {
            return false;
        };
        sessions.iter().any(|session| {
            session.pending_materializations.values().any(|candidate| {
                candidate
                    .connection
                    .as_ref()
                    .is_some_and(|(_, pty)| pty.generation() == generation)
            })
        })
    }

    fn drive_pending_work(
        &mut self,
        sessions: &mut [&mut EngineSession],
        mut plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        if self.pauses_observation()
            && let Some(plugins) = plugins.as_deref_mut()
        {
            plugins.poll_publication_retirements()?;
        }
        self.submit_openings()?;
        self.submit_commands()?;
        #[cfg(feature = "gui")]
        self.submit_forwards()?;
        self.poll_resource_cleanup(sessions, plugins)?;
        self.submit_captures(sessions)?;
        self.submit_preset_captures()?;
        self.refill_execution_ids(sessions)?;
        self.submit_restore_reads()?;
        self.restorations
            .submit_preservations(&self.worker, &mut self.next_ticket)?;
        #[cfg(feature = "gui")]
        {
            let open = sessions
                .iter()
                .filter_map(|session| session.persistence.display)
                .collect();
            self.submit_retirements(&open)?;
        }
        #[cfg(feature = "gui")]
        self.submit_view_writes()?;
        for ((engine, _), creation) in &mut self.creations {
            let session = sessions
                .iter_mut()
                .find(|session| session.id == *engine)
                .ok_or("materializing engine disappeared")?;
            let mirror_count = session.core_state.mirror_workspaces().len();
            let mut view = self
                .completion_views
                .get(engine)
                .cloned()
                .unwrap_or_default();
            view.mirror_count = mirror_count;
            creation.poll_cleanup(&self.worker, view, session)?;
        }
        self.finish_settled_creations();
        Ok(())
    }

    /// A settled creation leaves; its held command reply is read again. An unconfirmed retirement
    /// of the replaced owner is answered as recovery-required for requests already waiting on it.
    fn finish_settled_creations(&mut self) {
        let settled: Vec<_> = self
            .creations
            .iter()
            .filter(|(_, creation)| creation.is_settled())
            .map(|(key, _)| *key)
            .collect();
        if settled.is_empty() {
            return;
        }
        for key in settled {
            let creation = self.creations.remove(&key).expect("settled creation");
            self.note_first_workspace_failure(key.0, &creation);
            if let Some((command, reason)) = creation.unconfirmed_cleanup() {
                self.commands.note_unconfirmed_cleanup(command, reason);
            }
        }
        self.refresh_in_progress_commands();
        // The queued reads are submitted on the next turn. No reply or deadline is left to
        // request it, so ask for it here.
        (self.wake)();
    }

    #[cfg(feature = "gui")]
    fn note_first_workspace_failure(&mut self, engine: EngineId, creation: &creation::Creation) {
        if let Some(reason) = creation.first_workspace_failure() {
            tracing::error!(engine = ?engine, "the first workspace was not created: {reason}");
            self.first_workspace_failures.insert(engine, reason);
        }
    }

    /// Without a View no window waits for an engine's first workspace.
    #[cfg(not(feature = "gui"))]
    fn note_first_workspace_failure(&mut self, _engine: EngineId, _creation: &creation::Creation) {}

    fn accept_bootstrap(
        &mut self,
        cut: Option<u64>,
        mut bootstrap: tasty_core::StructureModels,
        runtime_epoch: u64,
        sessions: &mut [&mut EngineSession],
    ) -> Result<(), String> {
        self.runtime_epoch = Some(runtime_epoch);
        for (stream, model) in &bootstrap.streams {
            #[cfg(feature = "gui")]
            if let Some(layout) = LayoutStream::parse(stream) {
                self.tree_reads
                    .record(layout, model.engine_incarnation, model.applied.revision);
            }
            match LayoutStream::parse(stream) {
                Some(LayoutStream::Slot(slot)) => {
                    self.known_slots.insert(slot, model.engine_retired);
                }
                Some(LayoutStream::Display(id)) => {
                    self.known_displays.note_stream(
                        id,
                        model.engine_retired,
                        model.engine_incarnation,
                    );
                    if !model.engine_retired {
                        // 보관 디스플레이는 engine 없이 여기서 받은 확정 구조로 요약을 한 번 읽는다.
                        self.known_displays
                            .accept_boot_summary(id, display_ledger::DisplaySummary::of(model));
                    }
                }
                None => {}
            }
        }
        // A crash after the journal commit but before the child metadata write must
        // not let the old owner's retirement prune a transferred terminal.
        #[cfg(feature = "gui")]
        if let Some(first) = sessions.first_mut() {
            let mut owners = std::collections::BTreeMap::new();
            for (stream, model) in &bootstrap.streams {
                if !model.engine_retired
                    && let Some(layout) = LayoutStream::parse(stream)
                {
                    owners.extend(model.surfaces.keys().map(|&id| (id, layout)));
                }
            }
            first.runtime.child_terminals.reassign(&owners, true);
        }
        let occupied: Vec<_> = sessions
            .iter()
            .map(|session| (session.id, session.persistence.slot))
            .collect();
        // 이번 bootstrap에서 새로 배정한 슬롯. 같은 bootstrap의 다른 opening이 같은 번호를 받지 않게 한다.
        let mut assigned: Vec<u32> = Vec::new();
        for session in sessions.iter_mut() {
            let Some(opening) = self.opening.get_mut(&session.id) else {
                continue;
            };
            if opening.select_available_slot
                && let EngineSelection::Slot { slot, .. } = &mut opening.selection
                && let Some(available) = self
                    .known_slots
                    .iter()
                    .filter(|(_, retired)| !**retired)
                    .map(|(slot, _)| slot)
                    .find(|candidate| {
                        !occupied
                            .iter()
                            .any(|(id, used)| *id != session.id && *used == Some(**candidate))
                    })
            {
                *slot = *available;
                session.persistence.slot = Some(*available);
            }
            if let EngineSelection::Slot { slot, resume } = &mut opening.selection
                && self.damaged_slots.contains(slot)
            {
                // 복원하는 첫 engine은 아직 가져오지 않은 legacy 슬롯 파일을 대신 연다.
                let legacy = if opening.select_available_slot && *resume {
                    self.legacy_slots.iter().copied().find(|candidate| {
                        !self.known_slots.contains_key(candidate)
                            && !self.damaged_slots.contains(candidate)
                            && !assigned.contains(candidate)
                            && !occupied
                                .iter()
                                .any(|(id, used)| *id != session.id && *used == Some(*candidate))
                    })
                } else {
                    None
                };
                let replacement = if let Some(legacy) = legacy {
                    tracing::warn!(
                        damaged = *slot,
                        legacy,
                        "opening a legacy slot file instead"
                    );
                    legacy
                } else {
                    // 저널 기록에도 legacy 슬롯 파일에도 쓰이지 않은 번호로 새로 시작한다. 파일의 번호를
                    // 쓰면 그 stream에 기록이 생겨 나중에 파일을 가져오지 못한다.
                    let fresh = self
                        .known_slots
                        .keys()
                        .chain(&self.damaged_slots)
                        .chain(&self.legacy_slots)
                        .copied()
                        .chain(occupied.iter().filter_map(|(_, used)| *used))
                        .chain(assigned.iter().copied())
                        .max()
                        .unwrap_or(0)
                        + 1;
                    tracing::warn!(damaged = *slot, fresh, "starting a new layout slot instead");
                    fresh
                };
                assigned.push(replacement);
                *slot = replacement;
                session.persistence.slot = Some(replacement);
            }
            let resumed = matches!(
                opening.selection,
                EngineSelection::Slot { resume: true, .. }
                    | EngineSelection::Display { resume: true, .. }
            );
            let model = match opening.selection.layout_stream() {
                Some(layout) if resumed => bootstrap
                    .streams
                    .remove(&layout.stream_name())
                    .unwrap_or_default(),
                _ => tasty_core::JournalModel::default(),
            };
            projection::bootstrap::initialize(&mut session.core_state, &model)?;
            crate::runtime::surfaces::surface_restorer::initialize_instances(session, &model);
            opening.projected = resumed;
        }
        drop(bootstrap);
        #[cfg(feature = "gui")]
        self.retire_kept_displays_without_restore(sessions);
        #[cfg(feature = "gui")]
        self.forget_child_relations_of_unknown_slots(&occupied, sessions);
        self.worker
            .acknowledge(cut.unwrap_or(0), Ok(()))
            .map_err(|error| format!("bootstrap ACK: {error:?}"))?;
        self.started = true;

        Ok(())
    }

    /// 레이아웃 복원을 끈 실행은 이전 실행이 남긴 보관 디스플레이 레이아웃을 부팅 때 은퇴한다. 정상
    /// 종료라면 종료가 이미 은퇴했고, 여기서는 비정상 종료로 빠진 것을 거둔다. 레이아웃을 쓰는 engine을 여는
    /// 부팅만 판단한다(headless 부팅은 GUI의 보관 레이아웃을 건드리지 않는다).
    #[cfg(feature = "gui")]
    fn retire_kept_displays_without_restore(&mut self, sessions: &[&mut EngineSession]) {
        let mut layout_sessions = sessions.iter().filter(|session| {
            self.opening
                .get(&session.id)
                .is_some_and(|opening| opening.selection.layout_stream().is_some())
        });
        let Some(first) = layout_sessions.next() else {
            return;
        };
        if first.runtime.settings.general.restore_layout {
            return;
        }
        let open = sessions
            .iter()
            .filter_map(|session| session.persistence.display)
            .collect();
        self.retire_kept_displays_except(&open);
    }

    /// 복원이 정한 레이아웃으로 자식 관계 레지스트리를 다시 묶고, 다시 열 수 없는 레이아웃의 관계를
    /// 지운다. 남기는 것은 은퇴하지 않은 슬롯과 장부의 디스플레이 레이아웃(손상 포함)이다. 소속 표시가
    /// 없는 이전 형식의 항목은 첫 복원 engine 의 레이아웃에 속한다.
    #[cfg(feature = "gui")]
    fn forget_child_relations_of_unknown_slots(
        &self,
        occupied: &[(
            crate::runtime::engine::engine_session::EngineId,
            Option<u32>,
        )],
        sessions: &mut [&mut EngineSession],
    ) {
        let mut keep = crate::runtime::terminals::child_terminal::KeepOwners {
            slots: self
                .known_slots
                .iter()
                .filter(|(_, retired)| !**retired)
                .map(|(slot, _)| *slot)
                .collect(),
            displays: self.known_displays.live().collect(),
        };
        keep.slots
            .extend(occupied.iter().filter_map(|(_, slot)| *slot));
        keep.slots
            .extend(sessions.iter().filter_map(|s| s.persistence.slot));
        keep.displays
            .extend(sessions.iter().filter_map(|s| s.persistence.display));
        let mut first = true;
        for session in sessions.iter_mut() {
            let resumed = self.opening.get(&session.id).is_some_and(|opening| {
                matches!(
                    opening.selection,
                    EngineSelection::Slot { resume: true, .. }
                        | EngineSelection::Display { resume: true, .. }
                )
            });
            if !resumed {
                continue;
            }
            let owner = session.persistence.layout_stream();
            let registry = &mut session.runtime.child_terminals;
            registry.bind_owner(owner);
            if session.persistence.slot.is_some() && std::mem::take(&mut first) {
                registry.forget_owners_except(&keep);
            }
        }
    }

    fn publish_batch(
        &mut self,
        batch: tasty_core::StreamBatch,
        before: std::collections::BTreeMap<String, tasty_core::JournalModel>,
        engine_binding: Option<crate::runtime::journaling::journal_product::EngineBinding>,
        sessions: &mut [&mut EngineSession],
        mut plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        #[cfg(feature = "gui")]
        let first_record = self.popup_publications.len();
        #[cfg(feature = "gui")]
        let paired = self.publish_transfer(&batch, &before, sessions)?;
        for session in sessions.iter_mut() {
            #[cfg(feature = "gui")]
            let previous_layout = session.core_state.tree_snapshot();
            #[cfg(feature = "gui")]
            if paired.contains(&session.id) {
                self.popup_publications.push(PopupPublication {
                    engine: session.id,
                    batch_id: batch.batch_id,
                    index: previous_layout,
                    acknowledged: false,
                });
                continue;
            }
            let result = self.publish_session(
                session,
                &batch,
                &before,
                engine_binding.as_ref(),
                plugins.as_deref_mut(),
            );
            // Projection and later installation checks can fail after changing this session.
            #[cfg(feature = "gui")]
            {
                let index = session.core_state.tree_snapshot();
                if !Arc::ptr_eq(&previous_layout, &index) {
                    self.popup_publications.push(PopupPublication {
                        engine: session.id,
                        batch_id: batch.batch_id,
                        index,
                        acknowledged: false,
                    });
                }
            }
            result?;
        }
        self.worker
            .acknowledge(batch.batch_id, Ok(()))
            .map_err(|error| format!("bootstrap publication ACK: {error:?}"))?;
        #[cfg(feature = "gui")]
        for record in &mut self.popup_publications[first_record..] {
            record.acknowledged = true;
        }
        for ((id, _), creation) in &self.creations {
            if let Some(session) = sessions.iter().find(|session| session.id == *id) {
                creation.acknowledge_publication(session);
            }
        }
        self.creations
            .retain(|_, creation| !creation.release_published());

        Ok(())
    }

    pub(super) fn capture_batch_obligations(
        &mut self,
        session: &mut EngineSession,
        domain: &tasty_core::DomainBatch,
        stream: &str,
    ) -> Result<(), String> {
        for event in &domain.events {
            if let tasty_core::DomainEvent::OperationPrepared { operation } = &event.event
                && matches!(
                    operation.creation.as_ref().map(|plan| &plan.destination),
                    Some(tasty_core::CreationDestination::Assembly { .. })
                )
            {
                let ticket = self.next_ticket;
                self.next_ticket = self
                    .next_ticket
                    .checked_add(1)
                    .ok_or("journal ticket exhausted")?;
                let binding = session
                    .journal_binding
                    .clone()
                    .ok_or("assembly engine binding missing")?;
                let creation = creation::Creation::committed(
                    ticket,
                    binding,
                    &self.worker,
                    operation.id.clone(),
                )?;
                self.creations.insert((session.id, ticket), creation);
            }
            if let tasty_core::DomainEvent::OperationPrepared { operation } = &event.event
                && operation.retirement.is_some()
            {
                let retirement =
                    crate::runtime::journaling::resource_retirement::ResourceRetirement::capture(
                        session, operation,
                    )?;
                session
                    .pending_resource_retirements
                    .insert(operation.id.clone(), retirement);
                self.queue_resource_retirement(
                    session.id,
                    stream.to_owned(),
                    operation.id.clone(),
                )?;
            }
        }
        Ok(())
    }

    /// 저널 시험이 정상 publication에서 닿지 않는 실패 분기를 직접 부르도록 `super`까지 연다.
    pub(super) fn install_published_leaf(
        &mut self,
        session: &mut EngineSession,
        predecessor: &tasty_core::JournalModel,
        domain: &tasty_core::DomainBatch,
        leaf: crate::runtime::journaling::effect_runner::PreparedLeaf,
    ) -> Result<(), String> {
        let id = leaf
            .surface
            .surface_id()
            .ok_or("materialized kind has no ID")?;
        let descriptor = session
            .core_state
            .find_surface_by_id(id)
            .ok_or("materialized leaf has no committed descriptor")?;
        if descriptor.kind != leaf.logical_kind {
            return Err("materialized kind differs from committed descriptor".into());
        }
        let deferred = leaf
            .surface
            .as_any()
            .is::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>();
        // The committed descriptor above proves the leaf exists, so the object always finds it.
        drop(session.put_surface_object(id, leaf.surface));
        if deferred {
            let mut after = predecessor.clone();
            tasty_core::evolve(&mut after, domain).map_err(|error| error.to_string())?;
            if let Some(placeholder) = session.surface_object_mut(id).and_then(|surface| {
                surface
                    .as_any_mut()
                    .downcast_mut::<crate::runtime::surfaces::surface_restorer::JournalPlaceholder>(
                    )
            }) {
                let value = after
                    .surfaces
                    .get(&id)
                    .ok_or("deferred assembly leaf missing")?;
                placeholder.data = value.data;
                placeholder.creation_seed = value.creation_seed;
                placeholder.activation = value.activation;
            }
            if let Some(request) =
                crate::runtime::surfaces::surface_restorer::describe(&session.as_ref())
                    .into_iter()
                    .find(|request| request.surface_id == id)
            {
                self.restorations.stage(session.id, request);
            }
        }

        Ok(())
    }

    fn apply_live_batch(
        &mut self,
        session: &mut EngineSession,
        predecessor: &tasty_core::JournalModel,
        domain: &tasty_core::DomainBatch,
        stream: &str,
        mut plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        let mut prepared = Vec::new();
        let mut installations = Vec::new();
        let session_id = session.id;
        for (key, creation) in self
            .creations
            .iter_mut()
            .filter(|((engine, _), _)| *engine == session_id)
        {
            if let Some(installation) = creation.authorize_installation(session, &domain.events)? {
                installations.push((*key, installation));
            }
            if let Some(leaf) = creation.leaf_for_publication(session, &domain.events)? {
                prepared.push(leaf);
            }
        }
        self.capture_batch_obligations(session, domain, stream)?;
        let mut retired = Vec::new();
        projection::apply(&mut session.core_state, predecessor, domain, &mut retired)?;
        // Capture usually takes a closed leaf's object out of the same batch. An object a close path
        // left in a retired leaf goes to the engine's orphan store, so engine teardown and shutdown
        // notification still reach it as they did when it stayed in the old object map.
        for mut value in retired {
            session.runtime.orphan_objects.extend(value.take_objects());
        }
        for leaf in prepared {
            self.install_published_leaf(session, predecessor, domain, leaf)?;
        }
        for (key, installation) in installations {
            let retiring = session
                .surface_object(installation.surface_id())
                .map(crate::runtime::journaling::effect_runner::RetiringKind::capture);
            self.creations
                .get_mut(&key)
                .expect("materialization request")
                .install_candidate(session, plugins.as_deref_mut(), retiring, installation)?;
        }

        Ok(())
    }

    pub(super) fn record_published_session(
        &mut self,
        session: &mut EngineSession,
        predecessor: &tasty_core::JournalModel,
        events: &[tasty_core::RecordedEvent],
        stream: &str,
        batch_id: u64,
    ) -> Result<(), String> {
        for recorded in events {
            match &recorded.event {
                tasty_core::DomainEvent::StructureReplaced { replacement, .. } => {
                    self.replacements.push((session.id, *replacement))
                }
                // 새로 저장된 행은 토큰을 받고, 이름 등을 바꾼 행은 진행 중인 연결을 그대로 둔다.
                tasty_core::DomainEvent::RemoteRowSet { id, .. } => {
                    session
                        .remote
                        .client
                        .row_tokens
                        .entry(*id)
                        .or_insert_with(|| Arc::new(()));
                }
                tasty_core::DomainEvent::RemoteRowRemoved { id } => {
                    session.remote.client.row_tokens.remove(id);
                }
                _ => {}
            }
        }
        if let Some(layout) = LayoutStream::parse(stream) {
            let mut retired = predecessor.engine_retired;
            let mut incarnation = predecessor.engine_incarnation;
            for event in events {
                match event.event {
                    tasty_core::DomainEvent::EngineRetired { .. } => retired = true,
                    tasty_core::DomainEvent::EngineIncarnationStarted { current, .. } => {
                        retired = false;
                        incarnation = current;
                    }
                    _ => {}
                }
            }
            #[cfg(feature = "gui")]
            self.tree_reads.record(
                layout,
                incarnation,
                events
                    .last()
                    .map(|e| e.revision)
                    .or(predecessor.applied.revision),
            );
            match layout {
                LayoutStream::Slot(slot) => {
                    self.known_slots.insert(slot, retired);
                }
                LayoutStream::Display(id) => {
                    self.known_displays.note_stream(id, retired, incarnation);
                    if !retired && let Some(ws) = session.core_state.workspace_at(0) {
                        self.known_displays.set_summary(
                            id,
                            Some(super::display_ledger::DisplaySummary {
                                name: ws.name.clone(),
                                subtitle: ws.subtitle.clone(),
                            }),
                        );
                    }
                }
            }
        }
        if events.iter().any(|recorded| {
            !matches!(
                recorded.event,
                tasty_core::DomainEvent::SurfaceDataRecorded { .. }
            )
        }) {
            session.persistence.dirty.mark_dirty();
        }
        self.changed_engines.insert(session.id);
        if let Some(binding) = session.journal_binding.as_mut() {
            binding.published_cut = Some(batch_id);
            if let Some(last) = events.last() {
                binding.revision = Some(last.revision);
            }
        }

        Ok(())
    }

    fn publish_session(
        &mut self,
        session: &mut EngineSession,
        batch: &tasty_core::StreamBatch,
        before: &std::collections::BTreeMap<String, tasty_core::JournalModel>,
        engine_binding: Option<&crate::runtime::journaling::journal_product::EngineBinding>,
        plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        let opening = self.opening.get_mut(&session.id);
        let stream = match opening.as_ref().map(|opening| &opening.selection) {
            Some(
                selection @ (EngineSelection::Slot { .. }
                | EngineSelection::ImportedSlot { .. }
                | EngineSelection::Display { .. }),
            ) => selection.layout_stream().map(LayoutStream::stream_name),
            Some(EngineSelection::Slotless) => engine_binding
                .as_ref()
                .map(|binding| binding.stream.clone()),
            None => session
                .journal_binding
                .as_ref()
                .map(|binding| binding.stream.clone()),
        };
        let Some(stream) = stream else {
            return Ok(());
        };
        match LayoutStream::parse(&stream) {
            Some(LayoutStream::Slot(slot)) => {
                self.known_slots.entry(slot).or_insert(false);
            }
            Some(LayoutStream::Display(id)) if self.known_displays.entry(id).is_none() => {
                self.known_displays.note_stream(id, false, 0);
            }
            Some(LayoutStream::Display(_)) | None => {}
        }
        let Some(events) = batch.streams.get(&stream) else {
            return Ok(());
        };
        let predecessor = before.get(&stream).ok_or("bootstrap predecessor missing")?;
        let domain = tasty_core::DomainBatch {
            batch_id: batch.batch_id,
            events: events.clone(),
        };
        if let Some(opening) = opening
            && (!opening.projected
                || (session.core_state.local_workspaces().is_empty()
                    && predecessor.workspaces.is_empty()))
        {
            let mut after = predecessor.clone();
            tasty_core::evolve(&mut after, &domain).map_err(|error| error.to_string())?;
            projection::bootstrap::initialize(&mut session.core_state, &after)?;
            crate::runtime::surfaces::surface_restorer::initialize_instances(session, &after);
            opening.projected = true;
        } else {
            self.apply_live_batch(session, predecessor, &domain, &stream, plugins)?;
        }
        session
            .borrow_mut()
            .observe_committed_structure(predecessor, events);
        self.record_published_session(session, predecessor, events, &stream, batch.batch_id)?;
        Ok(())
    }

    fn answer_finished_request(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, String>,
        sessions: &mut [&mut EngineSession],
        plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<bool, String> {
        #[cfg(feature = "gui")]
        if self.answer_forward(ticket, result)? {
            return Ok(true);
        }
        if self.answer_execution_ids(ticket, result, sessions)? {
            return Ok(true);
        }
        if self.answer_capture(ticket, result, sessions) {
            return Ok(true);
        }
        if self.answer_preset_capture(ticket, result) {
            return Ok(true);
        }
        if self.answer_resource_cleanup(ticket, result, sessions, plugins)? {
            return Ok(true);
        }
        #[cfg(feature = "gui")]
        if self.finish_retirement(ticket, result)? {
            return Ok(true);
        }
        #[cfg(feature = "gui")]
        if self.view_writes.complete(ticket, result)? {
            return Ok(true);
        }

        Ok(false)
    }

    fn complete_opening(
        &mut self,
        ticket: u64,
        result: Result<ResultValue, String>,
        sessions: &mut [&mut EngineSession],
    ) -> Result<(), String> {
        let id = self
            .opening
            .iter()
            .find_map(|(id, opening)| (opening.ticket == Some(ticket)).then_some(*id))
            .ok_or_else(|| self.unowned_completion(ticket, &result))?;
        let opening = self.opening.remove(&id).expect("matched opening");
        let session = sessions
            .iter_mut()
            .find(|session| session.id == id)
            .ok_or("opening engine disappeared")?;
        let bound = match result? {
            ResultValue::Bound(bound) => bound,
            // 기록을 남기기 전에 멈췄으므로 다른 engine의 journal은 계속 쓴다.
            ResultValue::OpeningRefused(reason) => {
                self.restorations.forget(id);
                self.refused_openings.insert(id, reason);
                return Ok(());
            }
            _ => return Err("bootstrap did not return an engine binding".into()),
        };
        for issue in &bound.issues {
            self.report_binding_issue(id, issue);
        }
        if bound.restore_legacy_metadata {
            // writer 순서를 따르므로 이 engine의 뒤 요청은 정리된 상태를 본다. 메인 루프는 기다리지 않는다.
            session.runtime.memory_access.submit_detached(
                tasty_memory::writer::MemoryRequest::unit(0, |memory| {
                    Ok(crate::surface_meta::SurfaceMetaStore::purge_out_of_range_surfaces(memory))
                }),
                "legacy surface scope purge",
                Some(Box::new(|output| {
                    let purged = output.into_value::<usize>().unwrap_or(0);
                    if purged > 0 {
                        tracing::error!(
                            purged,
                            "removed legacy surface scopes outside the surface ID range"
                        );
                    }
                })),
            );
        }
        if !opening.projected {
            projection::bootstrap::initialize(&mut session.core_state, &bound.model)?;
            crate::runtime::surfaces::surface_restorer::initialize_instances(session, &bound.model);
        }
        self.restored_views.insert(
            session.id,
            crate::runtime::surfaces::restored_presentation::presentation(
                &session.core_state,
                bound.imported_view,
            ),
        );
        for workspace in session.core_state.mirror_workspaces() {
            if workspace.is_saved_remote_row() {
                session
                    .remote
                    .client
                    .row_tokens
                    .entry(workspace.id)
                    .or_insert_with(|| Arc::new(()));
            }
        }
        session.journal_binding = Some(bound.binding);
        if session.core_state.local_workspaces().is_empty()
            && (session.persistence.display.is_none()
                || session.core_state.mirror_workspaces().is_empty())
        {
            let ticket = self.next_ticket;
            self.next_ticket = ticket
                .checked_add(1)
                .ok_or("journal ticket range exhausted")?;
            let creation = creation::Creation::default_workspace(ticket, session, &self.worker)?;
            self.creations
                .insert((session.id, creation.ticket), creation);
        } else {
            for restoration in
                crate::runtime::surfaces::surface_restorer::describe(&session.as_ref())
            {
                self.restorations.stage(session.id, restoration);
            }
        }

        Ok(())
    }

    fn accept_finished(
        &mut self,
        ticket: u64,
        result: Result<ResultValue, crate::runtime::journaling::journal_product::JournalError>,
        sessions: &mut [&mut EngineSession],
        plugins: Option<&mut crate::plugin::PluginManager>,
    ) -> Result<(), String> {
        if self.answer_command(ticket, &result, sessions)? {
            return Ok(());
        }
        // Resource owners retain diagnostic text; only the command boundary maps IPC categories.
        let result = result.map_err(|error| error.to_string());
        #[cfg(feature = "gui")]
        if self.tree_reads.finish(ticket, &result) {
            (self.wake)();
            return Ok(());
        }
        if self.answer_finished_request(ticket, &result, sessions, plugins)? {
            return Ok(());
        }
        if self.restorations.complete(ticket, &result, sessions)? {
            self.report_payload_failures();
            return Ok(());
        }
        if self.restorations.complete_preservation(ticket, &result) {
            return Ok(());
        }
        if let Some(key) = self
            .creations
            .iter()
            .find_map(|(key, creation)| (creation.ticket == ticket).then_some(*key))
        {
            let id = key.0;
            let session = sessions
                .iter_mut()
                .find(|session| session.id == id)
                .ok_or("creating engine disappeared")?;
            let result = result.map_err(|error| {
                tracing::error!(ticket, engine = ?id, bound = session.journal_binding.is_some(),
                    %error, "journal creation completion failed");
                error
            })?;
            if self
                .creations
                .get_mut(&key)
                .expect("creation exists")
                .answered(&self.worker, session, &self.spawner, result)?
            {
                if let Some(mut creation) = self.creations.remove(&key) {
                    self.note_first_workspace_failure(id, &creation);
                    if let Some(request) = creation.failed_restore(session) {
                        self.restorations.return_ready(id, request);
                    }
                }
                self.refresh_in_progress_commands();
            }
            return Ok(());
        }
        self.complete_opening(ticket, result, sessions)?;
        Ok(())
    }
}

#[cfg(all(test, feature = "gui"))]
#[path = "tests/popup_publication_tests.rs"]
mod popup_publication_tests;
