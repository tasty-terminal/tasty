//! 저널이 중단될 때 아직 저장을 시작하지 않은 `preset.capture`의 회신.
use super::*;
use crate::app::journal::stall_budget::StallBudget;
use crate::ipc::protocol::JsonRpcResponse;
use crate::model::StructurePresentationSnapshot;
use serde_json::json;
use std::sync::mpsc;

pub(in crate::app::journal) fn bootstrapped() -> (
    JournalApplication,
    EngineSession,
    StructurePresentationSnapshot,
) {
    let mut settings = crate::settings::Settings::default();
    crate::app::journal::test_shell::use_quiet_shell(&mut settings);
    let mut session = EngineSession::new_with_ids_and_settings(
        crate::runtime::engine::engine_session::EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: Arc::new(|| {}),
            shared_ids: None,
            layout_slot: Some(1),
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(std::sync::Mutex::new(
                tasty_memory::testing::InMemoryStorage::new(),
            ))),
            runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
        },
        settings,
    )
    .expect("engine");
    let mut journal = JournalApplication::new(Arc::new(|| {})).expect("journal");
    journal
        .begin_engine(
            &session,
            EngineSelection::Slot {
                slot: 1,
                resume: false,
            },
        )
        .expect("opening");
    let mut stall = StallBudget::new(&journal);
    while !(session.journal_binding.is_some() && journal.is_ready(session.id)) {
        journal
            .poll_bootstrap(&mut [&mut session], None)
            .expect("bootstrap");
        stall.nap("bootstrap");
    }
    let view = StructurePresentationSnapshot::capture(
        session.core_state.workspaces(),
        session.core_state.categories(),
        &crate::state::tests::test_state().0.navigation,
    );
    (journal, session, view)
}

fn queue(
    journal: &mut JournalApplication,
    session: &EngineSession,
    view: &StructurePresentationSnapshot,
    reply: PresetCaptureReply,
) {
    let source = session.core_state.local_workspaces()[0].id;
    journal
        .queue_preset_capture(
            session,
            view,
            tasty_presets::PresetKind::Workspace,
            source,
            reply,
        )
        .expect("queued");
}

fn external(id: u64) -> (PresetCaptureReply, mpsc::Receiver<JsonRpcResponse>) {
    let (sender, rx) = mpsc::sync_channel(1);
    let reply = PresetCaptureReply::Ipc {
        id: json!(id),
        sender,
        name: Some(format!("halted-{id}")),
    };
    (reply, rx)
}

/// 처리하면 제품 경로로 중단되는, 아무도 기다리지 않는 완료 하나를 worker에 넣는다.
pub(in crate::app::journal) fn probe(journal: &JournalApplication) {
    journal
        .worker
        .submit(Request {
            ticket: u64::MAX,
            work: Work::ReadCommand("never-admitted".into()),
        })
        .expect("journal worker accepts the probe");
}

/// [`probe`]로 저널을 중단시키고 그 사유를 돌려준다.
pub(in crate::app::journal) fn halt(
    journal: &mut JournalApplication,
    session: &mut EngineSession,
) -> String {
    probe(journal);
    let mut stall = StallBudget::new(journal);
    while journal.poll_bootstrap(&mut [&mut *session], None).is_ok() {
        stall.nap("publication halt");
    }
    journal.halted.clone().expect("halted")
}

/// 접수된 구조 명령이 중단 때 받는 것과 같은 오류를 한 번 받는다.
pub(in crate::app::journal) fn assert_refused(
    rx: &mpsc::Receiver<JsonRpcResponse>,
    id: u64,
    reason: &str,
) {
    let response = rx.try_recv().expect("the waiting caller is answered");
    let expected = JsonRpcResponse::internal_error(json!(id), reason);
    assert_eq!(
        serde_json::to_value(response).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    assert!(rx.try_recv().is_err(), "answered once");
}

#[test]
fn a_halt_answers_every_preset_capture_still_waiting_for_the_journal() {
    let (mut journal, mut session, view) = bootstrapped();
    journal.pause_observation_for_test(session.id);
    let (reply, rx) = external(4);
    queue(&mut journal, &session, &view, reply);
    let plugin = PresetCaptureReply::Plugin {
        plugin: "com.test.halted-capture".into(),
        binding: Default::default(),
        call_id: 5,
        name: None,
    };
    queue(&mut journal, &session, &view, plugin);

    let reason = halt(&mut journal, &mut session);
    assert_refused(&rx, 4, &reason);
    let replies = journal.commands.take_plugin_replies_for_test();
    assert_eq!(replies.len(), 1, "{replies:?}");
    assert_eq!(
        (replies[0].0.as_str(), replies[0].1),
        ("com.test.halted-capture", 5)
    );
    assert_eq!(
        replies[0].2.error.as_ref().expect("refusal").message,
        reason
    );
    assert!(journal.preset_captures.pending.is_empty());
    assert!(journal.take_preset_captures().is_empty());
}

/// 캡처를 마쳤어도 파일 저장을 시작하지 않았으면 저장하지 않고 거절한다. 중단 전에 정해진 오류는 그대로 둔다.
#[test]
fn a_halt_refuses_a_finished_capture_whose_save_has_not_started() {
    let (mut journal, mut session, view) = bootstrapped();
    let (reply, saved) = external(4);
    queue(&mut journal, &session, &view, reply);
    let mut stall = StallBudget::new(&journal);
    while journal.preset_captures.completed.is_empty() {
        journal
            .poll_bootstrap(&mut [&mut session], None)
            .expect("capture");
        stall.nap("preset capture");
    }
    assert!(journal.preset_captures.completed[0].result.is_ok());
    let (reply, failed) = external(5);
    queue(&mut journal, &session, &view, reply);
    let ticket = *journal
        .preset_captures
        .pending
        .keys()
        .next()
        .expect("queued");
    assert!(journal.answer_preset_capture(ticket, &Err("capture failed".into())));

    let reason = halt(&mut journal, &mut session);
    assert_refused(&saved, 4, &reason);
    assert!(
        failed.try_recv().is_err(),
        "its own error is delivered by the App"
    );
    let left = journal.take_preset_captures();
    assert_eq!(left.len(), 1);
    assert_eq!(
        left[0].result.as_ref().err().map(String::as_str),
        Some("capture failed")
    );
}
