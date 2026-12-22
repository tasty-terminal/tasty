//! headless engine이 다시 시작한 뒤 같은 홈의 workspace와 surface를 복원하는지 본다.
//! 호스트를 내려놓고 같은 홈으로 다시 세우는 것으로 재시작을 흉내 낸다. 종료 절차(마지막 저장)는 밟지 않는다.

use super::*;
use crate::runtime::journaling::journal_product::stall_budget::StallBudget;
use crate::runtime::surfaces::surface_restorer::JournalPlaceholder;
use std::sync::{Arc, Mutex, mpsc};

struct Host {
    app: App,
    session: EngineSession,
    state: crate::state::RequestContext,
    waker: crate::adapters::production::headless_waker::HeadlessWaker,
    events: mpsc::Receiver<crate::AppEvent>,
}

fn settings(restore_layout: bool) -> crate::settings::Settings {
    let mut settings = crate::settings::Settings::default();
    settings.general.shell = "/bin/sh".into();
    settings.general.startup_command = "exec sleep 60".into();
    settings.general.restore_layout = restore_layout;
    settings
}

/// 저널과 engine을 만들고 슬롯 열기를 시작한다. 복원이 끝나기를 기다리지는 않는다. 레이아웃은 구조 저널에만
/// 있으므로 memory 저장소는 시작마다 새로 둔다.
fn begin(settings: crate::settings::Settings) -> Host {
    let restore_layout = settings.general.restore_layout;
    let memory = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    ));
    let (tx, events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(tx);
    let app = App::new_headless(waker.journal_waker(), None, Some(memory), None).unwrap();
    let slot = initial_slot();
    let session = EngineSession::for_journal(
        crate::runtime::engine::engine_session::EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: waker.waker_factory().make_default_waker(),
            shared_ids: None,
            layout_slot: Some(slot),
            memory: app.services.memory_access().clone(),
            runner_registry: Arc::clone(app.services.tasks.runner_registry()),
        },
        settings,
        app.services.registries.clone(),
    )
    .unwrap();
    let mut state = crate::state::CommandContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    state.engine_id = Some(session.id);
    let mut host = Host {
        app,
        session,
        state,
        waker,
        events,
    };
    host.app
        .journal
        .begin_first_engine(
            &host.session,
            EngineSelection::Slot {
                slot,
                resume: restore_layout,
            },
        )
        .unwrap();
    host
}

fn start(restore_layout: bool) -> Host {
    let mut host = begin(settings(restore_layout));
    wait_until_open(&mut host.app, &mut host.session).unwrap();
    host
}

impl Host {
    /// 저널 worker의 깨움으로만 진행한다. 정리 기한은 지났을 때 깨움으로 대신한다.
    fn pump(&mut self, stall: &mut StallBudget, waiting_for: &str) {
        let event = match self.events.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Empty)
                if self
                    .app
                    .journal
                    .cleanup_poll_deadline()
                    .is_some_and(|deadline| std::time::Instant::now() >= deadline) =>
            {
                stall.nap(waiting_for);
                crate::AppEvent::JournalReady
            }
            Err(mpsc::TryRecvError::Empty) => {
                stall.nap(waiting_for);
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => panic!("{waiting_for}: disconnected"),
        };
        assert!(
            super::super::dispatch_headless_event(
                &mut self.app,
                &mut self.state,
                &mut self.session,
                &self.waker,
                event,
            )
            .is_continue()
        );
    }

    fn create_workspace(&mut self, name: &str) {
        let (reply, answers) = mpsc::sync_channel(1);
        let request = serde_json::from_value(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "workspace.create",
            "params": {"name": name},
            "id": 1,
            "idempotency_key": format!("create-{name}"),
        }))
        .unwrap();
        assert!(self.app.journal.admit_ipc(
            &crate::ipc::server::IpcCommand::new(request, reply),
            &crate::ipc::caller::CallerContext::local(),
        ));
        let mut stall = StallBudget::new(&self.app.journal);
        let response = loop {
            if let Ok(response) = answers.try_recv() {
                break response;
            }
            self.pump(&mut stall, "workspace creation");
        };
        assert!(response.error.is_none(), "{response:?}");
        // 새 workspace의 터미널 설치가 끝난 뒤의 구조를 본다.
        while !self.app.journal.is_ready(self.session.id) {
            self.pump(&mut stall, "workspace creation settles");
        }
    }

    /// workspace마다 id, 이름, surface id.
    fn layout(&self) -> Vec<(u32, String, Vec<u32>)> {
        self.session
            .core_state
            .local_workspaces()
            .iter()
            .map(|workspace| {
                (
                    workspace.id,
                    workspace.name.clone(),
                    workspace.all_surface_ids(),
                )
            })
            .collect()
    }

    fn is_pending(&self, surface: u32) -> bool {
        self.session
            .surface_object(surface)
            .is_some_and(|object| object.as_any().is::<JournalPlaceholder>())
    }
}

#[test]
fn a_restarted_host_restores_every_workspace_with_the_same_ids() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut first = start(true);
    first.create_workspace("second");
    first.create_workspace("third");
    let saved = first.layout();
    assert_eq!(saved.len(), 3, "{saved:?}");
    let slot = first.session.persistence.slot;
    drop(first);

    let restarted = start(true);
    assert_eq!(restarted.layout(), saved);
    assert_eq!(restarted.session.persistence.slot, slot);
    // 첫 workspace의 터미널만 바로 열고, 나머지는 쓸 때 여는 자리로 남는다.
    assert!(!restarted.is_pending(saved[0].2[0]));
    assert!(restarted.is_pending(saved[1].2[0]));
    assert!(restarted.is_pending(saved[2].2[0]));
}

#[test]
fn a_host_without_saved_state_starts_with_one_workspace() {
    let _home = crate::test_support::IsolatedHome::new();
    let host = start(true);
    assert_eq!(host.layout().len(), 1);
    assert_eq!(host.session.persistence.slot, Some(1));
}

#[test]
fn a_restart_with_restore_turned_off_starts_empty_in_the_same_slot() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut first = start(true);
    first.create_workspace("second");
    let slot = first.session.persistence.slot;
    drop(first);

    let restarted = start(false);
    let layout = restarted.layout();
    assert_eq!(layout.len(), 1, "{layout:?}");
    assert_ne!(layout[0].1, "second");
    assert_eq!(restarted.session.persistence.slot, slot);
}

/// 기록을 복원하다 실패하면 시작이 실패한다. 임시 저장소로 물러나지 않고 원본 저장소도 그대로라,
/// 다음 시작이 다시 복원한다.
#[test]
fn a_failed_restore_fails_the_start_and_keeps_the_saved_state() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut first = start(true);
    first.create_workspace("second");
    let saved = first.layout();
    drop(first);

    let mut failing = begin(settings(true));
    failing
        .app
        .journal
        .halt_for_test("injected restore failure");
    let error = wait_until_open(&mut failing.app, &mut failing.session).unwrap_err();
    assert!(error.to_string().contains("injected restore failure"));
    drop(failing);

    let restarted = start(true);
    assert_eq!(restarted.layout(), saved);
}

/// 첫 workspace를 만들 수 없으면 workspace 없이 준비를 끝내지 않고 시작이 실패한다.
#[test]
fn a_first_workspace_that_cannot_be_created_fails_the_start() {
    let _home = crate::test_support::IsolatedHome::new();
    let directory = tempfile::tempdir().unwrap();
    let mut unusable = settings(true);
    // 디렉터리는 셸로 실행할 수 없다.
    unusable.general.shell = directory.path().to_string_lossy().into_owned();
    let mut host = begin(unusable);
    let error = wait_until_open(&mut host.app, &mut host.session).unwrap_err();
    assert!(host.layout().is_empty(), "{error}");
}
