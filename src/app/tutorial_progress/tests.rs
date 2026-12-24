use super::*;
use crate::adapters::ui::tutorial::History;
use std::time::{Duration, Instant};
use tasty_tutorial::TutorialRuntime;
use tasty_utils::local_path::LocalPathExt as _;

fn writer() -> (
    tempfile::TempDir,
    crate::db::writer::StateWriterParts,
    StateQueue,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::db::Db::open(&dir.path().join_local("state.db")).unwrap();
    let (parts, shared) = crate::db::writer::start(
        db,
        tasty_utils::batch_writer::Limits::default(),
        Arc::new(tasty_utils::batch_writer::SystemClock),
        Arc::new(|| {}),
    )
    .unwrap();
    (dir, parts, shared.queue)
}

fn poll_until_settled(history: &mut History, runtime: &mut TutorialRuntime) {
    let deadline = Instant::now() + Duration::from_secs(10);
    // 원래 순서는 읽기 → 기한 검사 → 거두기 → 쉼이다. 거두기는 검사를 통과한 뒤에만 돌리고,
    // 기한 뒤 관측 읽기에서는 끝난 결과만 거둔 뒤 한 번 더 읽는다.
    let mut started = false;
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::ZERO, |last| {
            if last || std::mem::replace(&mut started, true) {
                history.poll_progress(runtime);
                if !last {
                    tasty_utils::time::sleep(Duration::from_millis(1));
                }
            }
            history.pending_progress_is_empty()
        }),
        "tutorial receipts never completed"
    );
}

/// state.db가 없는 실행에서는 접수부터 거절하고 View는 저장 오류를 표시한다.
#[test]
fn without_a_state_database_saves_are_refused_and_marked() {
    let progress = TutorialProgress::default();
    let mut runtime = TutorialRuntime::default();
    let mut runtime_history = History::default();
    runtime_history.client = progress.client();
    runtime_history.save_progress(&mut runtime, 0);
    assert!(runtime.save_error);
    assert!(runtime.progress[0].dirty);
}

/// View의 저장이 writer를 거쳐 확정되면 버전을 받고 dirty를 지운다. 다른 View의 읽기가 그 결과를 본다.
#[test]
fn a_view_save_goes_through_the_writer_and_another_view_loads_it() {
    let (_dir, _parts, queue) = writer();
    let closed = Arc::new(AtomicBool::new(false));
    let mut first = TutorialRuntime::default();
    let mut first_history = History::default();
    first_history.client = TutorialProgress::client_on(Some(queue.clone()), closed.clone());
    first.progress[0].completed = true;
    first_history.save_progress(&mut first, 0);
    poll_until_settled(&mut first_history, &mut first);
    assert!(!first.progress[0].dirty);
    assert!(!first.save_error);
    assert_eq!(first.progress[0].row_version, 1);

    let mut second = TutorialRuntime::default();
    let mut second_history = History::default();
    second_history.client = TutorialProgress::client_on(Some(queue), closed.clone());
    second_history.load_progress(&mut second);
    poll_until_settled(&mut second_history, &mut second);
    assert!(second.progress[0].completed);
    assert_eq!(second.progress[0].row_version, 1);

    // 종료가 시작되면 새 튜토리얼 요청만 거절한다.
    closed.store(true, Ordering::Release);
    second_history.save_progress(&mut second, 0);
    assert!(second.save_error);
}

/// 단계 id를 `inspect_dag`에서 `inspect_workflow`로 바꾸기 전에 저장한 재개 위치를 읽으면 같은 단계에서 이어 본다.
#[test]
fn a_resume_step_saved_under_the_old_inspect_id_resumes_at_the_workflow_step() {
    let (dir, _parts, queue) = writer();
    let (topic, pipeline) = tasty_tutorial::all_topics()
        .iter()
        .enumerate()
        .find(|(_, topic)| topic.id == "pipeline")
        .expect("pipeline topic");
    let step = pipeline
        .steps
        .iter()
        .position(|step| step.id == "inspect_workflow")
        .expect("inspect_workflow step");
    assert_ne!(step, 0, "the renamed step is not the first step");
    let conn = rusqlite::Connection::open(dir.path().join_local("state.db")).unwrap();
    conn.execute(
        "INSERT INTO tutorial_progress(topic_id, revision, resume_step, row_version) VALUES(?1, ?2, 'inspect_dag', 3)",
        rusqlite::params![pipeline.id, pipeline.revision],
    )
    .unwrap();

    let mut runtime = TutorialRuntime::default();
    let mut history = History::default();
    history.client = TutorialProgress::client_on(Some(queue), Arc::new(AtomicBool::new(false)));
    history.load_progress(&mut runtime);
    poll_until_settled(&mut history, &mut runtime);
    assert!(runtime.progress[topic].started);
    assert_eq!(runtime.progress[topic].row_version, 3);
    assert_eq!(runtime.progress[topic].resume, step);
}

/// 갈래 안의 단계에서 멈춘 기록을 다른 View가 읽으면, 보던 단계를 잇는 갈래는 그 단계에서, 연습 공간이 있는 갈래는
/// 그 갈래의 첫 단계에서 시작한다.
#[test]
fn a_saved_step_inside_a_branch_resumes_in_that_branch() {
    use tasty_tutorial::{Branch, BranchResume, MarkerTarget, Requirement, Step, Topic, Track};
    const fn step(id: &'static str, requirement: Requirement) -> Step {
        Step {
            id,
            target: MarkerTarget::Summary,
            title_key: "",
            body_key: "",
            requirement,
            action: None,
            card: tasty_tutorial::Card::Callout,
        }
    }
    const fn branch(id: &'static str, start: usize, resume: BranchResume) -> Branch {
        Branch {
            id,
            title_key: "",
            desc_key: "",
            start,
            resume,
        }
    }
    static TOPICS: [Topic; 1] = [Topic {
        track: Track::InDepth,
        id: "branched",
        revision: 1,
        title_key: "",
        desc_key: "",
        steps: &[
            step("choose", Requirement::ChooseBranch),
            step("practice_first", Requirement::Read),
            step("practice_second", Requirement::Read),
            step("reading_first", Requirement::Read),
            step("reading_second", Requirement::Read),
        ],
        branches: &[
            branch("practice", 1, BranchResume::FirstStep),
            branch("reading", 3, BranchResume::SameStep),
        ],
    }];

    for (branch, saved, resumed) in [(0, 2, 1), (1, 4, 4)] {
        let (_dir, _parts, queue) = writer();
        let closed = Arc::new(AtomicBool::new(false));
        let mut first = TutorialRuntime::with_topics(&TOPICS);
        first.request_start(0);
        first.start_pending();
        first.choose_branch(branch);
        first.advance();
        first.advance();
        first.interrupt();
        let mut history = History::default();
        history.client = TutorialProgress::client_on(Some(queue.clone()), closed.clone());
        history.save_progress(&mut first, 0);
        poll_until_settled(&mut history, &mut first);

        let mut second = TutorialRuntime::with_topics(&TOPICS);
        let mut history = History::default();
        history.client = TutorialProgress::client_on(Some(queue), closed);
        history.load_progress(&mut second);
        poll_until_settled(&mut history, &mut second);
        assert_eq!(second.progress[0].resume, saved);
        second.request_start(0);
        second.start_pending();
        assert_eq!(second.active.map(|active| active.step), Some(resumed));
        assert_eq!(second.selected_branch(), Some(branch));
    }
}

/// state.db가 없으면 최근 파일 핸들은 서로 공유되지 않는 새 캐시다(현재 계약).
#[test]
fn without_a_state_database_each_recent_handle_starts_empty() {
    let mut recent = crate::recent_files::RecentFiles::load();
    recent.add("markdown", "/only-here.md".into());
    assert_eq!(recent.get("markdown"), vec!["/only-here.md"]);
    assert!(
        crate::recent_files::RecentFiles::load()
            .get("markdown")
            .is_empty()
    );
}
