//! 디스플레이 stream이 저장소에 있을 때 장부와 슬롯 배정이 어떻게 읽는지 본다. 디스플레이 engine은
//! 시험에서 `EngineSelection::Display`로 직접 연다.
//!
//! 시험용 engine 세션은 만들 때마다 자기 격리 홈을 잡으므로, 한 시험은 세션 하나를 두고 그 영속
//! 식별만 바꿔 가며 같은 홈의 저장소를 쓰고 읽는다.
use crate::app::journal::stall_budget::StallBudget;
use crate::app::journal::{EngineSession, JournalApplication};
use crate::runtime::journaling::journal_product::EngineSelection;
use crate::runtime::journaling::layout_stream::DisplayId;
use std::sync::Arc;
use tasty_utils::local_path::LocalPathExt as _;

fn session() -> EngineSession {
    let mut settings = crate::settings::Settings::default();
    crate::app::journal::test_shell::use_quiet_shell(&mut settings);
    EngineSession::new_with_ids_and_settings(
        crate::runtime::engine::engine_session::EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: Arc::new(|| {}),
            shared_ids: None,
            layout_slot: None,
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(std::sync::Mutex::new(
                tasty_memory::testing::InMemoryStorage::new(),
            ))),
            runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
        },
        settings,
    )
    .unwrap()
}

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
        stall.nap("display ledger");
    }
}

/// 다음 journal이 같은 세션으로 다른 레이아웃을 열 수 있게 시험 투영만 되돌린다. 실행 자원은 그대로
/// 이 세션에 남는다.
fn reset_projection(session: &mut EngineSession) {
    session.core_state = crate::core::CoreState::new_base();
    session.journal_binding = None;
    session.persistence.slot = None;
    session.persistence.display = None;
}

/// 디스플레이 레이아웃 하나를 저장소에 만들고 그 워크스페이스 이름을 돌려준다. 창은 열지 않는다.
fn write_display_stream(session: &mut EngineSession, id: DisplayId) -> String {
    reset_projection(session);
    session.persistence.display = Some(id);
    let engine = session.id;
    let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
    journal
        .begin_engine(session, EngineSelection::Display { id, resume: false })
        .unwrap();
    pump(&mut journal, session, |j| j.is_ready(engine));
    assert_eq!(
        session.journal_binding.as_ref().unwrap().stream,
        format!("structure:display-{id}")
    );
    assert_eq!(session.core_state.local_workspaces().len(), 1);
    let name = session.core_state.local_workspaces()[0].name.clone();
    drop(journal);
    reset_projection(session);
    name
}

/// 메인 슬롯 1을 여는 새 journal. 처음 GUI engine이면 슬롯 배정을 다시 고른다.
fn open_main(
    session: &mut EngineSession,
    restore_layout: bool,
    first_gui_engine: bool,
) -> JournalApplication {
    reset_projection(session);
    session.persistence.slot = Some(1);
    session.runtime.settings.general.restore_layout = restore_layout;
    let engine = session.id;
    let selection = EngineSelection::Slot {
        slot: 1,
        resume: restore_layout,
    };
    let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
    if first_gui_engine {
        journal.begin_first_engine(session, selection).unwrap();
    } else {
        journal.begin_engine(session, selection).unwrap();
    }
    pump(&mut journal, session, |j| {
        j.is_ready(engine) && !j.has_pending_retirements()
    });
    journal
}

fn kept_ids(journal: &JournalApplication) -> Vec<DisplayId> {
    journal.display_ledger().kept().map(|(id, _)| id).collect()
}

#[test]
fn bind_display_selection_opens_display_stream() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(3));
}

#[test]
fn known_slots_skip_display_streams() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(5));
    let journal = open_main(&mut session, true, false);
    assert_eq!(journal.known_layout_slots().collect::<Vec<_>>(), vec![1]);
    assert!(!journal.layout_slot_retired(5));
    assert_eq!(kept_ids(&journal), vec![DisplayId(5)]);
}

#[test]
fn new_main_window_never_takes_a_display_layout() {
    // 디스플레이 번호와 다른 슬롯 번호를 써야 디스플레이를 슬롯으로 잘못 읽은 배정이 드러난다.
    let mut session = session();
    write_display_stream(&mut session, DisplayId(5));
    let _journal = open_main(&mut session, true, true);
    assert_eq!(session.persistence.slot, Some(1));
    assert_eq!(
        session.journal_binding.as_ref().unwrap().stream,
        "structure:slot-1"
    );
}

/// 적재에서 손상으로 빠진 디스플레이 stream도 번호를 차지한다. 장부는 Ready의 손상 명부로 그 번호를 안다.
#[test]
fn ready_damage_only_display_id_counts_for_issue() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(5));
    let database = tasty_utils::path::tasty_home()
        .unwrap()
        .join_local("structure/journal.db");
    let connection = rusqlite::Connection::open(database).unwrap();
    // 닫을 때 남긴 snapshot을 이 모델 판으로 읽지 않게 해, 적재가 이벤트를 처음부터 다시 읽게 한다.
    connection
        .execute(
            "UPDATE snapshots SET model_version = model_version + 1000",
            [],
        )
        .unwrap();
    let changed = connection
        .execute(
            "UPDATE events SET payload = X'00' WHERE stream_id = ?1
             AND stream_revision = (SELECT MAX(stream_revision) FROM events WHERE stream_id = ?1)",
            ["structure:display-5"],
        )
        .unwrap();
    assert_eq!(changed, 1);
    drop(connection);

    let mut journal = open_main(&mut session, true, false);

    let entry = journal.display_ledger().entry(DisplayId(5)).unwrap();
    assert!(entry.damaged);
    assert!(kept_ids(&journal).is_empty());
    assert_eq!(journal.reserve_display_id(), Some(DisplayId(6)));
}

#[test]
fn known_displays_list_display_streams() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    write_display_stream(&mut session, DisplayId(4));
    let mut journal = open_main(&mut session, true, false);
    assert_eq!(
        kept_ids(&journal),
        vec![DisplayId(2), DisplayId(4)],
        "{:?}",
        journal.display_ledger()
    );
    for (_, entry) in journal.display_ledger().kept() {
        assert!(
            entry.summary.is_some(),
            "kept layouts are summarized at boot"
        );
    }
    assert_eq!(journal.reserve_display_id(), Some(DisplayId(5)));
}

#[test]
fn kept_display_summary_is_read_without_opening_an_engine() {
    let mut session = session();
    let name = write_display_stream(&mut session, DisplayId(6));
    let journal = open_main(&mut session, true, false);
    let entry = journal.display_ledger().entry(DisplayId(6)).unwrap();
    assert_eq!(
        entry.summary.as_ref().map(|s| s.name.as_str()),
        Some(name.as_str())
    );
    assert!(!entry.damaged);
}

#[test]
fn display_preserve_close_captures_with_restore_layout_off() {
    use crate::app::journal::CaptureCause;
    let mut display = session();
    display.persistence.display = Some(DisplayId(1));
    display.runtime.settings.general.restore_layout = false;
    let mut main = session();
    main.persistence.slot = Some(1);
    main.runtime.settings.general.restore_layout = false;
    let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();

    journal.queue_surface_capture(&main, true, CaptureCause::PreserveClose);
    assert!(
        !journal.has_pending_capture(main.id),
        "a main window follows the setting"
    );
    journal.queue_surface_capture(&display, true, CaptureCause::Save);
    assert!(
        !journal.has_pending_capture(display.id),
        "only closing keeps a display layout regardless of the setting"
    );
    journal.queue_surface_capture(&display, true, CaptureCause::PreserveClose);
    assert!(journal.has_pending_capture(display.id));

    // 영속 레이아웃이 없는 engine은 설정과 원인에 관계없이 capture하지 않는다.
    let mut unbound = session();
    unbound.runtime.settings.general.restore_layout = true;
    for cause in [CaptureCause::Save, CaptureCause::PreserveClose] {
        journal.queue_surface_capture(&unbound, true, cause);
        assert!(
            !journal.has_pending_capture(unbound.id),
            "{cause:?} without a layout stream"
        );
    }
}

#[test]
fn shutdown_with_restore_layout_off_retires_kept_displays() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    write_display_stream(&mut session, DisplayId(3));
    let mut journal = open_main(&mut session, true, false);
    assert_eq!(kept_ids(&journal), vec![DisplayId(2), DisplayId(3)]);
    // 열린 디스플레이는 자기 engine으로 은퇴하므로 빼고 남은 보관 레이아웃만 은퇴한다.
    journal.retire_kept_displays_except(&[DisplayId(3)].into_iter().collect());
    assert!(journal.has_pending_retirements());
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert_eq!(kept_ids(&journal), vec![DisplayId(3)]);
    assert!(
        journal
            .display_ledger()
            .entry(DisplayId(2))
            .unwrap()
            .retired
    );
    drop(journal);

    let mut journal = open_main(&mut session, true, false);
    assert_eq!(kept_ids(&journal), vec![DisplayId(3)]);
    // 은퇴한 번호도 다시 쓰지 않는다.
    assert_eq!(journal.reserve_display_id(), Some(DisplayId(4)));
}

#[test]
fn boot_with_restore_layout_off_drops_kept_displays() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    let journal = open_main(&mut session, false, false);
    assert!(kept_ids(&journal).is_empty());
    assert!(
        journal
            .display_ledger()
            .entry(DisplayId(2))
            .unwrap()
            .retired
    );
}

#[test]
fn ownerless_retire_refuses_on_incarnation_mismatch() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    let mut journal = open_main(&mut session, true, false);
    let current = journal
        .known_displays
        .entry(DisplayId(2))
        .unwrap()
        .incarnation;
    // 그사이 다시 열린 레이아웃처럼 다른 incarnation을 은퇴하려 하면 기록 전에 거절한다.
    journal
        .known_displays
        .note_stream(DisplayId(2), false, current + 1);
    assert!(journal.retire_kept_display(DisplayId(2), &Default::default()));
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert_eq!(kept_ids(&journal), vec![DisplayId(2)]);

    journal
        .known_displays
        .note_stream(DisplayId(2), false, current);
    assert!(journal.retire_kept_display(DisplayId(2), &Default::default()));
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert!(kept_ids(&journal).is_empty());
    assert!(
        !journal.retire_kept_display(DisplayId(2), &Default::default()),
        "already retired"
    );
}

/// resume은 incarnation을 올리지 않는다. 같은 incarnation으로 다시 열린 디스플레이 레이아웃은 앱이 고르지
/// 않고, 앱이 모르고 내더라도 worker가 기록 전에 거절한다.
#[test]
fn ownerless_retire_refuses_a_layout_resumed_with_the_same_incarnation() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    let current = open_main(&mut session, true, false)
        .known_displays
        .entry(DisplayId(2))
        .unwrap()
        .incarnation;
    reset_projection(&mut session);
    session.persistence.display = Some(DisplayId(2));
    let engine = session.id;
    let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
    journal
        .begin_engine(
            &session,
            EngineSelection::Display {
                id: DisplayId(2),
                resume: true,
            },
        )
        .unwrap();
    pump(&mut journal, &mut session, |j| j.is_ready(engine));
    let entry = journal.known_displays.entry(DisplayId(2)).unwrap();
    assert_eq!(entry.incarnation, current, "resume keeps the incarnation");
    assert!(!entry.retired);

    let open = [DisplayId(2)].into_iter().collect();
    assert!(
        !journal.retire_kept_display(DisplayId(2), &open),
        "an open display is not chosen"
    );
    // 대기열에 넣은 뒤 열린 것으로 보이면 내지 않고 뺀다.
    assert!(journal.retire_kept_display(DisplayId(2), &Default::default()));
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert!(!journal.known_displays.entry(DisplayId(2)).unwrap().retired);
    // 앱이 이 engine을 모르는 경우에도 worker가 거절한다.
    session.persistence.display = None;
    assert!(journal.retire_kept_display(DisplayId(2), &Default::default()));
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert!(!journal.known_displays.entry(DisplayId(2)).unwrap().retired);
    drop(journal);

    let journal = open_main(&mut session, true, false);
    assert_eq!(kept_ids(&journal), vec![DisplayId(2)]);
}

#[test]
fn shutdown_drain_waits_for_ownerless_retire() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    let mut journal = open_main(&mut session, true, false);
    let mut deadline = None;
    assert!(!journal.shutdown_persistence_pending(&mut deadline, std::time::Instant::now()));

    assert!(journal.retire_kept_display(DisplayId(2), &Default::default()));
    assert!(journal.shutdown_persistence_pending(&mut deadline, std::time::Instant::now()));
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    let mut deadline = None;
    assert!(!journal.shutdown_persistence_pending(&mut deadline, std::time::Instant::now()));
    assert!(
        journal
            .display_ledger()
            .entry(DisplayId(2))
            .unwrap()
            .retired
    );
}

/// 모든 engine이 닫힌 뒤의 종료도 마지막으로 제출한 설정을 따른다.
#[test]
fn shutdown_without_engines_follows_the_last_submitted_restore_setting() {
    use crate::app::shutdown::shutdown_machine::retire_kept_layouts_at_shutdown;
    let mut session = session();
    write_display_stream(&mut session, DisplayId(2));
    let mut journal = open_main(&mut session, true, false);
    let mut on = crate::settings::Settings::default();
    on.general.restore_layout = true;
    let mut off = on.clone();
    off.general.restore_layout = false;

    retire_kept_layouts_at_shutdown(&mut journal, Some(&on), &[], || {
        panic!("the applied setting is known")
    });
    assert!(!journal.has_pending_retirements());
    // 이번 실행에서 제출한 설정이 없으면 설정 파일의 값을 읽는다.
    retire_kept_layouts_at_shutdown(&mut journal, None, &[], || on.clone());
    assert!(!journal.has_pending_retirements());
    retire_kept_layouts_at_shutdown(&mut journal, Some(&off), &[], || {
        panic!("the applied setting is known")
    });
    assert!(journal.has_pending_retirements());
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert!(
        journal
            .display_ledger()
            .entry(DisplayId(2))
            .unwrap()
            .retired
    );
}

#[test]
fn preserved_display_can_retire_in_the_same_worker() {
    let mut session = session();
    let id = DisplayId(2);
    session.persistence.display = Some(id);
    let engine = session.id;
    let mut journal = JournalApplication::new(Arc::new(|| {})).unwrap();
    journal
        .begin_engine(&session, EngineSelection::Display { id, resume: false })
        .unwrap();
    pump(&mut journal, &mut session, |j| j.is_ready(engine));
    let binding = session.journal_binding.clone().unwrap();
    journal.release_preserving_layout(engine, binding.clone());
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    journal.release_preserving_layout(engine, binding);
    assert!(!journal.has_pending_retirements());
    assert_eq!(journal.take_retired_engines(), vec![engine]);
    reset_projection(&mut session);
    assert_eq!(kept_ids(&journal), vec![id]);
    journal.retire_kept_displays_except(&Default::default());
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());
    assert!(journal.display_ledger().entry(id).unwrap().retired);
}

/// workflow workspace 의 레이아웃은 보관 중이어도 은퇴하지 않는다.
#[test]
fn the_workflow_display_is_never_retired() {
    let mut session = session();
    write_display_stream(&mut session, DisplayId::WORKFLOW);
    write_display_stream(&mut session, DisplayId(2));
    let mut journal = open_main(&mut session, true, false);
    assert_eq!(kept_ids(&journal), vec![DisplayId::WORKFLOW, DisplayId(2)]);

    assert!(!journal.retire_kept_display(DisplayId::WORKFLOW, &Default::default()));
    journal.retire_kept_displays_except(&Default::default());
    pump(&mut journal, &mut session, |j| !j.has_pending_retirements());

    assert_eq!(kept_ids(&journal), vec![DisplayId::WORKFLOW]);
}
