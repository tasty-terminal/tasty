//! A discarded slot is durably retired before its process owners are released or reused.
use super::*;
use crate::runtime::journaling::journal_product::EngineBinding;
use crate::runtime::journaling::layout_stream::{DisplayId, LayoutStream};

pub(super) struct PendingRetirement {
    binding: EngineBinding,
    ticket: Option<u64>,
    release_owner: bool,
    preserve_stream: bool,
}

/// engine 없이 보관된 디스플레이 레이아웃의 은퇴. 결과는 장부에만 반영한다.
pub(super) struct KeptRetirement {
    incarnation: u64,
    ticket: Option<u64>,
}

#[derive(Default)]
pub(super) struct Retirements {
    pub(super) pending: HashMap<EngineId, PendingRetirement>,
    completed: Vec<EngineId>,
    kept: std::collections::BTreeMap<DisplayId, KeptRetirement>,
}

impl JournalApplication {
    pub(crate) fn begin_first_gui_engine(
        &mut self,
        session: &EngineSession,
        selection: EngineSelection,
    ) -> Result<(), String> {
        self.begin_engine(session, selection)?;
        self.opening
            .get_mut(&session.id)
            .expect("opening first engine")
            .select_available_slot = true;
        Ok(())
    }

    pub(crate) fn known_layout_slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.known_slots
            .iter()
            .filter_map(|(slot, retired)| (!retired).then_some(*slot))
    }

    pub(crate) fn layout_slot_retired(&self, slot: u32) -> bool {
        self.known_slots.get(&slot).copied().unwrap_or(false)
    }

    pub(crate) fn retire_engine(
        &mut self,
        id: EngineId,
        binding: EngineBinding,
        release_owner: bool,
    ) {
        self.restorations.retire(id);
        self.view_writes.cancel(&binding.stream);
        self.retirements
            .pending
            .entry(id)
            .or_insert(PendingRetirement {
                binding,
                ticket: None,
                release_owner,
                preserve_stream: false,
            });
        (self.wake)();
    }

    pub(crate) fn deleting_display(&self, id: DisplayId) -> bool {
        self.retirements.kept.contains_key(&id)
    }
    pub(crate) fn has_pending_retirements(&self) -> bool {
        (!self.retirements.pending.is_empty() || !self.retirements.kept.is_empty())
            && !self.is_halted()
    }

    /// 이 디스플레이 레이아웃을 여는 중인 opening이 있거나, `open`(engine이 지금 가진 디스플레이)에 들었는지.
    fn display_in_use(&self, id: DisplayId, open: &std::collections::HashSet<DisplayId>) -> bool {
        open.contains(&id)
            || self
                .opening
                .values()
                .any(|opening| opening.selection.layout_stream() == Some(LayoutStream::Display(id)))
    }

    /// engine 없이 보관된 디스플레이 레이아웃을 은퇴한다. 은퇴했거나 손상된 항목(원본을 남긴다),
    /// incarnation을 모르는 항목, 여는 중이거나 `open`에 든 항목은 고르지 않는다. 이미 은퇴 중이면 다시
    /// 넣지 않는다.
    pub(crate) fn retire_kept_display(
        &mut self,
        id: DisplayId,
        open: &std::collections::HashSet<DisplayId>,
    ) -> bool {
        if self.display_in_use(id, open) {
            return false;
        }
        let Some(entry) = self.known_displays.entry(id) else {
            return false;
        };
        if entry.retired || entry.damaged || entry.incarnation == 0 {
            return false;
        }
        let incarnation = entry.incarnation;
        self.retirements.kept.entry(id).or_insert(KeptRetirement {
            incarnation,
            ticket: None,
        });
        (self.wake)();
        true
    }

    /// `open`(engine이 지금 가진 디스플레이) 밖의 보관 디스플레이 레이아웃을 모두 은퇴한다. 레이아웃 복원을
    /// 끈 실행의 종료와 부팅이 부른다.
    pub(crate) fn retire_kept_displays_except(
        &mut self,
        open: &std::collections::HashSet<DisplayId>,
    ) {
        let kept: Vec<DisplayId> = self.known_displays.kept().map(|(id, _)| id).collect();
        for id in kept {
            self.retire_kept_display(id, open);
        }
    }

    pub(crate) fn take_retired_engines(&mut self) -> Vec<EngineId> {
        std::mem::take(&mut self.retirements.completed)
    }

    /// Release a closed or failed View without retiring its persistent layout.
    pub(crate) fn release_preserving_layout(&mut self, id: EngineId, binding: EngineBinding) {
        if self.retirements.completed.contains(&id) || self.retirements.pending.contains_key(&id) {
            return;
        }
        self.retire_engine(id, binding, true);
        if let Some(pending) = self.retirements.pending.get_mut(&id) {
            pending.preserve_stream = true;
        }
    }

    pub(crate) fn forget_released_engine(&mut self, id: EngineId) {
        self.opening.remove(&id);
        self.completion_views.remove(&id);
        self.completion_windows.remove(&id);
        self.restored_views.remove(&id);
        self.first_workspace_failures.remove(&id);
        self.restorations.forget(id);
    }

    // Drain accepted work while its exact owner remains hidden and alive.
    // `open`은 engine이 지금 가진 디스플레이다. 그 레이아웃의 engine 없는 은퇴는 내지 않는다.
    pub(super) fn submit_retirements(
        &mut self,
        open: &std::collections::HashSet<DisplayId>,
    ) -> Result<(), String> {
        let ready: Vec<_> = self
            .retirements
            .pending
            .iter()
            .filter_map(|(id, pending)| {
                (pending.ticket.is_none()
                    && !self.has_pending_engine_effects(*id)
                    && !self.restorations.has_reads(*id))
                .then_some(*id)
            })
            .take(8)
            .collect();
        self.submit_kept_retirements(open)?;
        for id in ready {
            let retirement = self
                .retirements
                .pending
                .get_mut(&id)
                .ok_or("retiring owner disappeared")?;
            let ticket = self.next_ticket;
            match self.worker.submit(Request {
                ticket,
                work: if retirement.preserve_stream {
                    Work::ReleaseBinding(retirement.binding.clone())
                } else {
                    Work::RetireEngine(retirement.binding.clone())
                },
            }) {
                Ok(()) => {
                    retirement.ticket = Some(ticket);
                    self.next_ticket += 1;
                }
                Err(crate::runtime::journaling::journal_product::SubmitError::Busy) => break,
                Err(error) => return Err(format!("retirement submission failed: {error:?}")),
            }
        }
        Ok(())
    }

    /// 대기열에 넣은 뒤 열린 레이아웃은 은퇴하지 않고 대기열에서 뺀다. 장부의 항목은 그대로 남는다.
    fn submit_kept_retirements(
        &mut self,
        open: &std::collections::HashSet<DisplayId>,
    ) -> Result<(), String> {
        let reopened: Vec<DisplayId> = self
            .retirements
            .kept
            .iter()
            .filter(|(id, kept)| kept.ticket.is_none() && self.display_in_use(**id, open))
            .map(|(id, _)| *id)
            .collect();
        for id in reopened {
            self.retirements.kept.remove(&id);
        }
        let ready: Vec<_> = self
            .retirements
            .kept
            .iter()
            .filter(|(_, kept)| kept.ticket.is_none())
            .map(|(id, kept)| (*id, kept.incarnation))
            .take(8)
            .collect();
        for (id, incarnation) in ready {
            let ticket = self.next_ticket;
            match self.worker.submit(Request {
                ticket,
                work: Work::RetireKeptLayout {
                    stream: LayoutStream::Display(id).stream_name(),
                    incarnation,
                },
            }) {
                Ok(()) => {
                    if let Some(kept) = self.retirements.kept.get_mut(&id) {
                        kept.ticket = Some(ticket);
                    }
                    self.next_ticket += 1;
                }
                Err(crate::runtime::journaling::journal_product::SubmitError::Busy) => break,
                Err(error) => {
                    return Err(format!("layout retirement submission failed: {error:?}"));
                }
            }
        }
        Ok(())
    }

    /// 확정되면 장부의 항목을 은퇴로 적는다. 확정 전 거절은 항목을 그대로 두어 다시 은퇴할 수 있다.
    /// 기록 결과를 모르는 실패는 엔진 은퇴와 같이 오류로 올린다.
    fn finish_kept_retirement(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, String>,
    ) -> Result<bool, String> {
        let Some(id) = self
            .retirements
            .kept
            .iter()
            .find_map(|(id, kept)| (kept.ticket == Some(ticket)).then_some(*id))
        else {
            return Ok(false);
        };
        let kept = self.retirements.kept.remove(&id).expect("kept retirement");
        match result {
            Ok(ResultValue::Executed(_)) => {
                self.known_displays.note_stream(id, true, kept.incarnation);
            }
            Ok(ResultValue::RetirementRefused(reason)) => {
                tracing::warn!(
                    display = id.0,
                    "kept display layout was not retired: {reason}"
                );
            }
            Err(error) => return Err(format!("kept layout retirement failed: {error}")),
            _ => return Err("kept layout retirement returned another completion".into()),
        }
        Ok(true)
    }

    pub(super) fn finish_retirement(
        &mut self,
        ticket: u64,
        result: &Result<ResultValue, String>,
    ) -> Result<bool, String> {
        if self.finish_kept_retirement(ticket, result)? {
            return Ok(true);
        }
        let Some(id) = self
            .retirements
            .pending
            .iter()
            .find_map(|(id, pending)| (pending.ticket == Some(ticket)).then_some(*id))
        else {
            return Ok(false);
        };
        match result {
            Ok(ResultValue::Executed(_)) if !self.retirements.pending[&id].preserve_stream => {}
            Ok(ResultValue::BindingReleased) if self.retirements.pending[&id].preserve_stream => {}
            Err(error) => return Err(format!("engine retirement failed: {error}")),
            _ => return Err("engine retirement returned another completion".into()),
        }
        let pending = self
            .retirements
            .pending
            .remove(&id)
            .expect("retirement ticket");
        if pending.release_owner {
            self.retirements.completed.push(id);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::journal::stall_budget::StallBudget;
    use tasty_utils::local_path::LocalPathExt as _;

    fn pump(
        journal: &mut JournalApplication,
        session: &mut EngineSession,
        ready: impl Fn(&JournalApplication) -> bool,
    ) {
        let mut stall = StallBudget::new(journal);
        loop {
            journal.poll_bootstrap(&mut [session], None).unwrap();
            journal.poll_restore_bootstrap(session).unwrap();
            if ready(journal) {
                return;
            }
            stall.nap("slot lifecycle");
        }
    }

    #[test]
    fn first_boot_prefers_a_live_journal_slot_and_explicit_reuse_advances_retired_incarnation() {
        let mut settings = crate::settings::Settings::default();
        crate::app::journal::test_shell::use_quiet_shell(&mut settings);
        let mut session = EngineSession::new_with_ids_and_settings(
            crate::runtime::engine::engine_session::EngineSessionSpec {
                cols: 80,
                rows: 24,
                waker: Arc::new(|| {}),
                shared_ids: None,
                layout_slot: Some(1),
                memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(
                    std::sync::Mutex::new(tasty_memory::testing::InMemoryStorage::new()),
                )),
                runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
            },
            settings,
        )
        .unwrap();
        let home = tasty_utils::path::tasty_home().unwrap();
        std::fs::create_dir(home.join_local("layouts")).unwrap();
        for slot in [1, 2] {
            let layout = serde_json::json!({"version":2,"active_workspace":0,"workspaces":[{"name":format!("slot-{slot}"),"subtitle":"","description":"","focused_pane_index":0,"pane_layout":{"Leaf":{"tabs":[{"name":"empty","explicit_name":null,"surface":{"Leaf":{"Generic":{"kind":"empty","data":null}}}}],"active_tab":0}}}]});
            std::fs::write(
                home.join_local(format!("layouts/{slot:02}.json")),
                layout.to_string(),
            )
            .unwrap();
        }
        let id = session.id;
        let mut bindings = Vec::new();
        let mut surface_ids = Vec::new();
        for slot in [1, 2] {
            let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
            session.persistence.slot = Some(slot);
            journal
                .begin_engine(&session, EngineSelection::Slot { slot, resume: true })
                .unwrap();
            pump(&mut journal, &mut session, |j| j.is_ready(id));
            bindings.push(session.journal_binding.clone().unwrap());
            surface_ids.push(session.core_state.local_workspaces()[0].all_surface_ids()[0]);
            if slot == 1 {
                journal.retire_engine(id, bindings[0].clone(), true);
                assert!(
                    journal.take_retired_engines().is_empty(),
                    "submission is not durable retirement"
                );
                pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
                assert_eq!(journal.take_retired_engines(), vec![id]);
                assert!(journal.layout_slot_retired(1));
                assert!(!home.join_local("layouts/01.json").exists());
            }
            drop(journal);
            // Reset only the test projection; retained runtime owners still belong to this session.
            session.core_state = crate::core::CoreState::new_base();
            session.journal_binding = None;
        }
        std::fs::remove_dir_all(home.join_local("layouts")).unwrap();
        session.persistence.slot = Some(1); // Early legacy-file selection has no journal data yet.
        let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
        journal
            .begin_first_gui_engine(
                &session,
                EngineSelection::Slot {
                    slot: 1,
                    resume: true,
                },
            )
            .unwrap();
        pump(&mut journal, &mut session, |j| j.is_ready(id));
        assert_eq!(session.persistence.slot, Some(2));
        assert_eq!(
            session.journal_binding.as_ref().unwrap().stream,
            "structure:slot-2"
        );
        assert_eq!(
            session.journal_binding.as_ref().unwrap().incarnation,
            bindings[1].incarnation
        );
        assert_eq!(
            session.core_state.local_workspaces()[0].all_surface_ids(),
            vec![surface_ids[1]]
        );
        assert_eq!(journal.known_layout_slots().collect::<Vec<_>>(), vec![2]);
        drop(journal);
        // Reset only the test projection; retained runtime owners still belong to this session.
        session.core_state = crate::core::CoreState::new_base();
        session.journal_binding = None;
        session.persistence.slot = Some(1);
        let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
        journal
            .begin_engine(
                &session,
                EngineSelection::Slot {
                    slot: 1,
                    resume: true,
                },
            )
            .unwrap();
        pump(&mut journal, &mut session, |j| j.is_ready(id));
        assert_eq!(
            session.journal_binding.as_ref().unwrap().incarnation,
            bindings[0].incarnation + 1
        );
        assert!(!session.core_state.has_surface(surface_ids[0]));
        assert_eq!(
            session.runtime.terminals.iter().count(),
            1,
            "fresh default materializes only after reuse commit"
        );
    }

    #[test]
    fn retirement_drains_an_accepted_materialization_before_releasing_its_owner() {
        let mut settings = crate::settings::Settings::default();
        crate::app::journal::test_shell::use_quiet_shell(&mut settings);
        let mut session = EngineSession::new_with_ids_and_settings(
            crate::runtime::engine::engine_session::EngineSessionSpec {
                cols: 80,
                rows: 24,
                waker: Arc::new(|| {}),
                shared_ids: None,
                layout_slot: Some(1),
                memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(
                    std::sync::Mutex::new(tasty_memory::testing::InMemoryStorage::new()),
                )),
                runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
            },
            settings,
        )
        .unwrap();
        let id = session.id;
        let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
        journal
            .begin_engine(
                &session,
                EngineSelection::Slot {
                    slot: 1,
                    resume: false,
                },
            )
            .unwrap();
        pump(&mut journal, &mut session, |j| j.is_ready(id));
        let ticket = journal.next_ticket;
        journal.next_ticket += 1;
        let creation =
            creation::Creation::default_workspace(ticket, &session, &journal.worker).unwrap();
        journal.creations.insert((id, ticket), creation);
        journal.retire_engine(id, session.journal_binding.clone().unwrap(), true);
        journal.submit_retirements(&Default::default()).unwrap();
        assert!(journal.retirements.pending[&id].ticket.is_none());
        assert!(!journal.activate_restored_surface(&session, 999).unwrap());
        assert!(journal.take_retired_engines().is_empty());
        pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
        assert!(session.pending_materializations.is_empty());
        assert!(!journal.has_creation(id));
        assert_eq!(
            session.runtime.terminals.iter().count(),
            2,
            "both accepted owners survive until retirement publication"
        );
        assert!(journal.layout_slot_retired(1));
        assert_eq!(journal.take_retired_engines(), vec![id]);
    }

    /// A GUI shutdown waits for its slot retirement within the shutdown deadline. A worker that
    /// stops answering halts the journal at that deadline instead of holding the shutdown.
    #[cfg(feature = "gui")]
    #[test]
    fn shutdown_stops_waiting_for_an_unanswered_retirement_at_its_deadline() {
        let mut settings = crate::settings::Settings::default();
        crate::app::journal::test_shell::use_quiet_shell(&mut settings);
        let mut session = EngineSession::new_with_ids_and_settings(
            crate::runtime::engine::engine_session::EngineSessionSpec {
                cols: 80,
                rows: 24,
                waker: Arc::new(|| {}),
                shared_ids: None,
                layout_slot: Some(1),
                memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(
                    std::sync::Mutex::new(tasty_memory::testing::InMemoryStorage::new()),
                )),
                runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
            },
            settings,
        )
        .unwrap();
        let id = session.id;
        let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
        journal
            .begin_engine(
                &session,
                EngineSelection::Slot {
                    slot: 1,
                    resume: false,
                },
            )
            .unwrap();
        pump(&mut journal, &mut session, |j| j.is_ready(id));
        journal
            .worker
            .mute_replies
            .store(true, std::sync::atomic::Ordering::Release);
        journal.retire_engine(id, session.journal_binding.clone().unwrap(), false);
        // The production pump submits it; no reply ever arrives.
        for _ in 0..20 {
            journal.poll_bootstrap(&mut [&mut session], None).unwrap();
            tasty_utils::time::sleep(std::time::Duration::from_millis(10));
        }
        assert!(journal.retirements.pending[&id].ticket.is_some());
        let start = std::time::Instant::now();
        let mut deadline = None;
        assert!(journal.shutdown_persistence_pending(&mut deadline, start));
        let fixed = deadline.expect("the first wait fixes the deadline");
        let late = fixed - std::time::Duration::from_millis(1);
        assert!(journal.shutdown_persistence_pending(&mut deadline, late));
        assert_eq!(deadline, Some(fixed), "a later poll does not extend it");
        assert!(!journal.is_halted());
        assert!(!journal.shutdown_persistence_pending(&mut deadline, fixed));
        assert!(
            journal.is_halted(),
            "the unanswered work is left to recovery"
        );
        assert!(!journal.has_pending_retirements());
        assert!(!journal.layout_slot_retired(1));
    }
}
