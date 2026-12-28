use super::{
    CaptureBusy, CaptureRejected, ItemId, ItemOpError, OwnedCaptureFile, Place, QueueEvent,
    ScreenshotQueue, SessionId,
};
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

fn window() -> winit::window::WindowId {
    winit::window::WindowId::from(1)
}

/// 대기열 폴더와 캡처 worker가 파일을 만드는 폴더를 한 임시 폴더 안에 둔다.
struct Fixture {
    dir: tempfile::TempDir,
    queue: ScreenshotQueue,
    session: SessionId,
    made: usize,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut queue = ScreenshotQueue::open(Some(dir.path().join_local("queue")), true);
        let session = queue.begin_capture_session(window()).expect("session");
        Self {
            dir,
            queue,
            session,
            made: 0,
        }
    }

    fn capture_file(&mut self) -> OwnedCaptureFile {
        self.made += 1;
        let path = self
            .dir
            .path()
            .join_local(format!("shot-{}.png", self.made));
        std::fs::write(&path, b"png").expect("capture written");
        OwnedCaptureFile::new(path)
    }

    fn add(&mut self) -> ItemId {
        let file = self.capture_file();
        self.queue
            .admit_capture(self.session, file)
            .expect("admitted")
    }

    fn original(&self, id: ItemId) -> PathBuf {
        self.queue.item(id).expect("item").original
    }

    fn files_in_queue(&self) -> usize {
        count_files(&self.dir.path().join_local("queue"))
    }
}

fn count_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .count()
    })
}

#[test]
fn an_admitted_capture_moves_into_the_queue_folder_and_is_announced() {
    let mut f = Fixture::new();
    let file = f.capture_file();
    let source = file.path().to_path_buf();
    let (_, seq) = f.queue.events_since(0);
    assert!(!f.queue.capture_session().unwrap().added);
    let id = f.queue.admit_capture(f.session, file).expect("admitted");
    assert!(f.queue.capture_session().unwrap().added);
    assert!(!source.exists(), "the worker file was moved");
    let original = f.original(id);
    assert!(original.starts_with(f.dir.path().join_local("queue")));
    assert!(original.exists());
    assert_eq!(f.queue.queue(), [id]);
    assert_eq!(f.queue.events_since(seq).0, [QueueEvent::Added(id)]);
}

#[test]
fn a_result_of_an_ended_session_is_not_added_and_its_file_is_removed() {
    let mut f = Fixture::new();
    let file = f.capture_file();
    let source = file.path().to_path_buf();
    assert!(f.queue.end_capture_session(f.session));
    let rejected = f.queue.admit_capture(f.session, file);
    assert!(matches!(rejected, Err(CaptureRejected::SessionEnded)));
    assert!(!source.exists(), "the rejected capture is reclaimed");
    assert!(f.queue.queue().is_empty());
}

#[test]
fn a_capture_that_cannot_move_into_the_queue_folder_is_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let blocker = dir.path().join_local("queue");
    std::fs::write(&blocker, b"not a folder").expect("blocker");
    let mut queue = ScreenshotQueue::open(Some(blocker), false);
    let session = queue.begin_capture_session(window()).expect("session");
    let source = dir.path().join_local("shot.png");
    std::fs::write(&source, b"png").expect("capture written");
    let rejected = queue.admit_capture(session, OwnedCaptureFile::new(source.clone()));
    match rejected {
        Err(CaptureRejected::Store(error)) => assert_ne!(error.kind(), std::io::ErrorKind::Other),
        other => panic!("unexpected {other:?}"),
    }
    assert!(!source.exists());
    assert!(queue.queue().is_empty());
}

#[test]
fn a_dropped_capture_file_is_removed() {
    let mut f = Fixture::new();
    let file = f.capture_file();
    let source = file.path().to_path_buf();
    drop(file);
    assert!(!source.exists());
}

#[test]
fn a_session_is_exclusive_until_it_ends_and_selection_does_not_end_it() {
    let mut queue = ScreenshotQueue::open(None, false);
    let first = queue.begin_capture_session(window()).expect("first");
    assert_eq!(queue.begin_capture_session(window()), Err(CaptureBusy));
    assert!(queue.set_selecting(first, true));
    assert!(queue.capture_session().expect("active").selecting);
    assert!(queue.set_selecting(first, false), "a cancelled selection");
    assert_eq!(queue.capture_session().map(|s| s.id), Some(first));
    assert!(queue.end_capture_session(first));
    assert!(!queue.end_capture_session(first), "ends once");
    let second = queue.begin_capture_session(window()).expect("again");
    assert_ne!(first, second);
    assert!(!queue.set_selecting(first, true), "an old session");
}

#[test]
fn moving_and_restoring_items_keep_one_file_per_item() {
    let mut f = Fixture::new();
    let a = f.add();
    let b = f.add();
    let c = f.add();
    assert!(f.queue.move_in_queue(c, 0));
    assert_eq!(f.queue.queue(), [c, a, b]);
    f.queue.move_to_history(a).expect("moved");
    assert_eq!(f.queue.history(), [a]);
    assert_eq!(f.queue.item(a).expect("kept").place, Place::History);
    assert!(f.queue.restore_from_history(a, 1));
    assert_eq!(f.queue.queue(), [c, a, b]);
    assert_eq!(f.queue.item(a).expect("kept").place, Place::Queued);
    assert!(f.original(a).exists(), "restoring keeps the file");
    assert_eq!(f.files_in_queue(), 3, "no file was duplicated");
}

#[test]
fn the_oldest_history_item_and_its_file_go_when_the_limit_is_passed() {
    let mut f = Fixture::new();
    let ids: Vec<ItemId> = (0..11).map(|_| f.add()).collect();
    let oldest = f.original(ids[0]);
    for id in &ids {
        f.queue.move_to_history(*id).expect("moved");
    }
    assert_eq!(f.queue.history(), &ids[1..]);
    assert!(f.queue.item(ids[0]).is_none());
    assert!(!oldest.exists());
    assert_eq!(f.files_in_queue(), 10);
}

#[test]
fn lowering_the_limit_removes_only_history_files() {
    let mut f = Fixture::new();
    let kept: Vec<ItemId> = (0..10).map(|_| f.add()).collect();
    for id in &kept {
        f.queue.move_to_history(*id).expect("moved");
    }
    let queued = f.add();
    f.queue.set_history_limit(3);
    assert_eq!(f.queue.history(), &kept[7..]);
    assert_eq!(f.files_in_queue(), 4);
    f.queue.set_history_limit(0);
    assert!(f.queue.history().is_empty());
    assert!(f.original(queued).exists(), "a queued item is not pruned");
    assert_eq!(f.files_in_queue(), 1);
}

#[test]
fn removing_an_item_removes_its_file() {
    let mut f = Fixture::new();
    let id = f.add();
    let original = f.original(id);
    f.queue.remove(id).expect("removed");
    assert!(!original.exists());
    assert_eq!(f.queue.remove(id), Err(ItemOpError::Missing));
}

#[test]
fn ending_the_store_removes_its_files_but_not_single_captures() {
    let mut f = Fixture::new();
    f.add();
    let kept = f.add();
    f.queue.move_to_history(kept).expect("moved");
    let single = f.dir.path().join_local("screenshot-1.png");
    std::fs::write(&single, b"png").expect("single capture");
    drop(std::mem::replace(
        &mut f.queue,
        ScreenshotQueue::open(None, false),
    ));
    assert_eq!(f.files_in_queue(), 0);
    assert!(single.exists());
}

#[test]
fn opening_with_sweep_removes_files_left_by_an_earlier_process() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join_local("queue");
    std::fs::create_dir_all(root.join_local("nested")).expect("folders");
    std::fs::write(root.join_local("capture-1.png"), b"png").expect("leftover");
    drop(ScreenshotQueue::open(Some(root.clone()), false));
    assert_eq!(count_files(&root), 1, "no sweep without the home lock");
    drop(ScreenshotQueue::open(Some(root.clone()), true));
    assert_eq!(count_files(&root), 0);
    assert!(root.join_local("nested").is_dir(), "folders are left alone");
}

/// 같은 폴더를 쓰는 다른 저장소(다른 프로세스)의 파일은 이름이 겹치지 않고, 끝날 때도 지우지 않는다.
#[test]
fn files_of_another_store_in_the_same_folder_are_left_alone() {
    let mut f = Fixture::new();
    let mine = f.add();
    let root = f.dir.path().join_local("queue");
    let mut other = ScreenshotQueue::open(Some(root.clone()), false);
    let session = other.begin_capture_session(window()).expect("session");
    let source = f.dir.path().join_local("theirs.png");
    std::fs::write(&source, b"theirs").expect("capture written");
    let theirs = other
        .admit_capture(session, OwnedCaptureFile::new(source))
        .expect("admitted");
    assert_eq!(theirs, mine, "both stores count from one");
    let theirs = other.item(theirs).expect("item").original;
    assert_ne!(theirs, f.original(mine), "names do not collide");
    assert_eq!(std::fs::read(f.original(mine)).expect("mine"), b"png");
    drop(other);
    assert!(!theirs.exists());
    assert!(f.original(mine).exists(), "the other store left my file");
    let leftover = root.join_local("capture-1-0-0-1.png");
    std::fs::write(&leftover, b"png").expect("another process file");
    drop(std::mem::replace(
        &mut f.queue,
        ScreenshotQueue::open(None, false),
    ));
    assert!(leftover.exists(), "ending removes only its own files");
    assert_eq!(f.files_in_queue(), 1);
}

/// 대기열 폴더가 링크면 청소하지 않는다. 링크 대상의 파일이 남는다.
#[cfg(unix)]
#[test]
fn a_linked_queue_folder_is_not_swept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let target = dir.path().join_local("screenshots");
    std::fs::create_dir_all(&target).expect("folder");
    std::fs::write(target.join_local("screenshot-1.png"), b"png").expect("single capture");
    let root = dir.path().join_local("queue");
    std::os::unix::fs::symlink(&target, &root).expect("link");
    drop(ScreenshotQueue::open(Some(root), true));
    assert_eq!(count_files(&target), 1);
}

#[test]
fn an_original_copy_is_separate_from_the_original() {
    let mut f = Fixture::new();
    let id = f.add();
    let copy = f.queue.open_original_copy(id).expect("copy");
    std::fs::write(&copy, b"edited").expect("viewer saves");
    assert_eq!(std::fs::read(f.original(id)).expect("original"), b"png");
    let copy_dir = copy.parent().expect("own dir").to_path_buf();
    f.queue.remove(id).expect("removed");
    assert!(copy.exists(), "pruning does not break an open viewer");
    std::fs::remove_dir_all(copy_dir).expect("test cleanup");
}

#[test]
fn reading_events_and_wakes_follow_the_sequence() {
    let mut f = Fixture::new();
    assert!(f.queue.take_wake(), "the session start");
    assert!(!f.queue.take_wake());
    let (_, seq) = f.queue.events_since(0);
    let a = f.add();
    let b = f.add();
    assert!(f.queue.move_in_queue(b, 0));
    assert!(f.queue.move_in_queue(b, 0), "already first, no event");
    assert_eq!(
        f.queue.events_since(seq).0,
        [
            QueueEvent::Added(a),
            QueueEvent::Added(b),
            QueueEvent::Reordered
        ]
    );
    assert!(f.queue.take_wake());
}

mod runs {
    use super::Fixture;
    use crate::app::files::image_jobs::paste::{self, PasteDelivery, PasteRequest};
    use crate::app::screenshot::screenshot_queue::run::{
        Issue, PasteMode, PasteRejection, StartPaste, TicketEnd, TicketOutcome, issue_into,
    };
    use crate::app::screenshot::screenshot_queue::{ItemId, ItemOpError, Place, QueueEvent};
    use crate::runtime::engine::engine_session::EngineSession;
    use crate::runtime::surfaces::surface_binding::SurfaceBinding;
    use std::sync::mpsc;
    use tasty_utils::local_path::LocalPathExt as _;

    struct Target {
        _state: crate::state::RequestContext,
        engine: EngineSession,
        sid: u32,
        input: mpsc::Receiver<Vec<u8>>,
        /// 붙여넣기를 시작한 창. 바꿔 끼우면 그 창이 닫힌 것이다.
        view: std::sync::Arc<()>,
    }

    impl Target {
        fn new() -> Self {
            let (state, mut engine) = crate::state::tests::test_state();
            let sid = engine.read().workspace_at(0).unwrap().all_surface_ids()[0];
            let input = Self::terminal(&mut engine, sid);
            Self {
                _state: state,
                engine,
                sid,
                input,
                view: std::sync::Arc::new(()),
            }
        }

        fn terminal(engine: &mut EngineSession, sid: u32) -> mpsc::Receiver<Vec<u8>> {
            let (tx, rx) = mpsc::channel();
            let mut terminal = tasty_terminal::Terminal::new_detached(80, 24);
            terminal.set_input_sink(tx);
            engine
                .borrow_mut()
                .runtime
                .terminals
                .insert(sid, terminal, None);
            rx
        }

        fn binding(&self) -> SurfaceBinding {
            SurfaceBinding::capture(&self.engine.read(), self.sid).expect("binding")
        }

        fn set_bracketed(&mut self, on: bool) {
            let mode: &[u8] = if on { b"\x1b[?2004h" } else { b"\x1b[?2004l" };
            let engine = self.engine.borrow_mut();
            let terminal = engine
                .runtime
                .terminals
                .get_mut(self.sid)
                .expect("terminal");
            terminal.feed_bytes(mode);
        }

        /// 실행기가 한 항목을 보내고 worker가 사본을 저장한 뒤 App이 전달하는 길을 차례로 밟는다.
        /// 전달 결과와 사본 폴더(전달됐으면 시험 끝에 지운다)를 돌려준다.
        fn send(&mut self, issue: &Issue) -> Result<(PasteDelivery, CopyDir), TicketEnd> {
            if let Some(end) = issue_into(&mut self.engine.borrow_mut(), issue) {
                return Err(end);
            }
            let mut pending =
                std::mem::take(&mut self.engine.borrow_mut().remote.client.pending_image_saves);
            assert_eq!(pending.len(), 1, "one save request per item");
            let save = pending.remove(0);
            let queued = save.queue_ticket.expect("a queue paste");
            assert_eq!(queued.ticket, issue.ticket);
            assert!(save.png_bytes.is_empty(), "the original is copied on disk");
            let file = paste::save_copy(&save.file_name, &queued.source).expect("copied");
            let dir = CopyDir(file.path().parent().expect("own dir").to_path_buf());
            let request = PasteRequest {
                target: save.target,
                origin_view: save.origin_view,
                bracketed: save.bracketed,
                queue_ticket: Some(queued.ticket),
            };
            let delivery = paste::deliver(&mut self.engine.borrow_mut(), &request, file);
            Ok((delivery, dir))
        }

        fn written(&self) -> Vec<String> {
            self.input
                .try_iter()
                .map(|bytes| String::from_utf8(bytes).expect("utf8"))
                .collect()
        }
    }

    /// 전달하면 제품이 남기는 사본 폴더를 시험 끝에서(단언 실패·panic 포함) 지운다.
    #[derive(Debug)]
    struct CopyDir(std::path::PathBuf);

    impl Drop for CopyDir {
        fn drop(&mut self) {
            if self.0.exists()
                && let Err(error) = std::fs::remove_dir_all(&self.0)
            {
                tracing::warn!(%error, "queue paste test folder cleanup failed");
            }
        }
    }

    fn delivered(sent: Result<(PasteDelivery, CopyDir), TicketEnd>) -> CopyDir {
        let (delivery, dir) = sent.expect("saved");
        assert_eq!(delivery, PasteDelivery::Delivered);
        dir
    }

    fn start(f: &mut Fixture, t: &Target, mode: PasteMode) -> StartPaste {
        f.queue.begin_paste(
            mode,
            t.engine.id,
            t.binding(),
            std::sync::Arc::downgrade(&t.view),
            None,
        )
    }

    fn started(start: StartPaste) -> Issue {
        match start {
            StartPaste::Started(issue) => issue,
            other => panic!("not started: {other:?}"),
        }
    }

    fn end(issue: &Issue, outcome: TicketOutcome) -> TicketEnd {
        TicketEnd {
            ticket: issue.ticket,
            outcome,
        }
    }

    fn unknown(f: &Fixture, id: ItemId) -> bool {
        f.queue.item(id).expect("item").result_unknown
    }

    #[test]
    fn one_sends_the_first_item_and_files_it_in_history_once_accepted() {
        let mut f = Fixture::new();
        let mut t = Target::new();
        let a = f.add();
        let b = f.add();
        let issue = started(start(&mut f, &t, PasteMode::One));
        assert_eq!(issue.item, a);
        assert_eq!(
            f.queue.item(a).expect("a").place,
            Place::InFlight(issue.ticket)
        );
        let _copy = delivered(t.send(&issue));
        let written = t.written();
        assert_eq!(written.len(), 1);
        assert_ne!(
            written[0],
            f.original(a).to_string_lossy(),
            "a copy is sent"
        );
        assert!(
            f.queue
                .finish(end(&issue, TicketOutcome::Accepted))
                .is_none()
        );
        assert_eq!(f.queue.queue(), [b]);
        assert_eq!(f.queue.history(), [a]);
        assert!(f.original(a).exists(), "the history keeps the original");
    }

    #[test]
    fn all_takes_the_queue_head_after_each_acceptance() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let b = f.add();
        let c = f.add();
        let first = started(start(&mut f, &t, PasteMode::All));
        assert_eq!(first.item, a);
        assert!(
            f.queue.move_in_queue(c, 0),
            "reordered while a is in flight"
        );
        let second = f
            .queue
            .finish(end(&first, TicketOutcome::Accepted))
            .expect("continues");
        assert_eq!(second.item, c);
        let third = f
            .queue
            .finish(end(&second, TicketOutcome::Accepted))
            .expect("continues");
        assert_eq!(third.item, b);
        assert!(
            f.queue
                .finish(end(&third, TicketOutcome::Accepted))
                .is_none()
        );
        assert_eq!(f.queue.history(), [a, c, b]);
        assert!(f.queue.queue().is_empty());
    }

    /// 거절된 항목은 제자리에 남고 전체 붙여넣기는 성공분까지만 보낸다. 다시 실행하면 그 항목을 보낸다.
    #[test]
    fn a_rejected_item_stays_queued_and_a_new_run_sends_it() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let b = f.add();
        let (_, seq) = f.queue.events_since(0);
        let issue = started(start(&mut f, &t, PasteMode::All));
        let failed = TicketOutcome::Rejected(PasteRejection::SaveFailed);
        assert!(f.queue.finish(end(&issue, failed)).is_none(), "All stops");
        assert_eq!(f.queue.queue(), [a, b]);
        assert_eq!(f.queue.item(a).expect("a").place, Place::Queued);
        assert!(f.queue.history().is_empty());
        assert!(
            f.queue
                .events_since(seq)
                .0
                .contains(&QueueEvent::PasteFailed {
                    id: a,
                    reason: PasteRejection::SaveFailed
                })
        );
        assert_eq!(started(start(&mut f, &t, PasteMode::One)).item, a);
    }

    #[test]
    fn a_second_start_while_running_is_busy_and_an_empty_queue_sends_nothing() {
        let mut f = Fixture::new();
        let t = Target::new();
        assert!(matches!(
            start(&mut f, &t, PasteMode::All),
            StartPaste::Empty
        ));
        f.add();
        let issue = started(start(&mut f, &t, PasteMode::One));
        assert!(matches!(
            start(&mut f, &t, PasteMode::One),
            StartPaste::Busy
        ));
        assert!(matches!(
            start(&mut f, &t, PasteMode::All),
            StartPaste::Busy
        ));
        assert!(
            f.queue
                .finish(end(&issue, TicketOutcome::Accepted))
                .is_none()
        );
        assert!(matches!(
            start(&mut f, &t, PasteMode::One),
            StartPaste::Empty
        ));
    }

    /// 번호표는 어느 거절로 끝나도 다음 실행을 막지 않고, 이미 끝난 번호표의 늦은 결과는 무시한다.
    #[test]
    fn every_end_releases_the_run_and_a_late_end_is_ignored() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        for reason in [
            PasteRejection::TargetRetired,
            PasteRejection::HardOccupied,
            PasteRejection::SaveRejected,
            PasteRejection::SaveFailed,
            PasteRejection::InputClosed,
            PasteRejection::Shutdown,
            PasteRejection::Unsupported,
        ] {
            let issue = started(start(&mut f, &t, PasteMode::One));
            assert!(
                f.queue
                    .finish(end(&issue, TicketOutcome::Rejected(reason)))
                    .is_none()
            );
            assert!(f.queue.running().is_none(), "{reason:?} ends the run");
            assert!(
                f.queue
                    .finish(end(&issue, TicketOutcome::Accepted))
                    .is_none()
            );
            assert_eq!(f.queue.queue(), [a], "{reason:?}: a late end is ignored");
        }
    }

    #[test]
    fn an_item_in_flight_cannot_be_removed_or_moved_to_history() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let issue = started(start(&mut f, &t, PasteMode::One));
        assert_eq!(f.queue.remove(a), Err(ItemOpError::Busy));
        assert_eq!(f.queue.move_to_history(a), Err(ItemOpError::Busy));
        assert_eq!(f.queue.queue(), [a]);
        assert!(f.original(a).exists());
        let failed = TicketOutcome::Rejected(PasteRejection::InputClosed);
        assert!(f.queue.finish(end(&issue, failed)).is_none());
        f.queue.move_to_history(a).expect("free again");
    }

    /// 결과 불명 항목은 제자리에 남고, 위치를 옮겨도 표지가 따라가며, 전체 붙여넣기는 그 항목에서
    /// 멈춘다. 한 장 키로 다시 보내 받아질 때만 표지가 지워진다.
    #[test]
    fn an_unknown_result_stays_marked_until_a_resend_is_accepted() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let issue = started(start(&mut f, &t, PasteMode::One));
        assert!(
            f.queue
                .finish(end(&issue, TicketOutcome::Unknown))
                .is_none()
        );
        assert_eq!(f.queue.queue(), [a]);
        assert!(f.queue.history().is_empty());
        assert!(unknown(&f, a));
        assert!(matches!(start(&mut f, &t, PasteMode::All), StartPaste::Stopped(id) if id == a));

        for outcome in [
            TicketOutcome::Rejected(PasteRejection::SaveRejected),
            TicketOutcome::Unknown,
        ] {
            let resend = started(start(&mut f, &t, PasteMode::One));
            assert_eq!(resend.item, a, "the one key resends");
            assert!(f.queue.finish(end(&resend, outcome)).is_none());
            assert!(unknown(&f, a), "{outcome:?} keeps the mark");
        }

        f.queue.move_to_history(a).expect("moved by hand");
        assert!(unknown(&f, a));
        assert!(f.queue.restore_from_history(a, 0));
        assert!(matches!(start(&mut f, &t, PasteMode::All), StartPaste::Stopped(id) if id == a));

        let resend = started(start(&mut f, &t, PasteMode::One));
        assert!(
            f.queue
                .finish(end(&resend, TicketOutcome::Accepted))
                .is_none()
        );
        assert!(!unknown(&f, a));
        assert_eq!(f.queue.history(), [a]);
    }

    #[test]
    fn all_stops_before_an_unknown_item_it_reaches() {
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let b = f.add();
        let first = started(start(&mut f, &t, PasteMode::One));
        assert_eq!(first.item, a);
        f.queue.move_in_queue(b, 0);
        assert!(
            f.queue
                .finish(end(&first, TicketOutcome::Unknown))
                .is_none()
        );
        // a(결과 불명)는 b 뒤에 있다.
        f.queue.move_in_queue(a, 1);
        let (_, seq) = f.queue.events_since(0);
        let run = started(start(&mut f, &t, PasteMode::All));
        assert_eq!(run.item, b);
        assert!(f.queue.finish(end(&run, TicketOutcome::Accepted)).is_none());
        assert!(
            f.queue
                .events_since(seq)
                .0
                .contains(&QueueEvent::PasteStopped(a))
        );
        assert_eq!(f.queue.queue(), [a]);
    }

    /// 대상 터미널이 바뀌면 남은 항목은 입력도, 저장 요청도 없이 대기열에 남는다.
    #[test]
    fn a_replaced_target_gets_no_input_and_no_save_request() {
        let mut f = Fixture::new();
        let mut t = Target::new();
        let a = f.add();
        let b = f.add();
        let first = started(start(&mut f, &t, PasteMode::All));
        let _copy = delivered(t.send(&first));
        assert_eq!(t.written().len(), 1);
        let second = f
            .queue
            .finish(end(&first, TicketOutcome::Accepted))
            .expect("continues");
        let replacement = Target::terminal(&mut t.engine, t.sid);
        let ended = t.send(&second).expect_err("ended at once");
        assert_eq!(
            ended.outcome,
            TicketOutcome::Rejected(PasteRejection::TargetRetired)
        );
        assert!(
            t.engine
                .borrow_mut()
                .remote
                .client
                .pending_image_saves
                .is_empty()
        );
        assert!(
            replacement.try_recv().is_err(),
            "no input to the new terminal"
        );
        assert!(f.queue.finish(ended).is_none());
        assert_eq!(f.queue.queue(), [b]);
        assert_eq!(f.queue.history(), [a]);
    }

    /// 입력 경로가 닫혀 있으면 받아진 것으로 보지 않는다. 사본은 회수하고 항목은 남는다.
    #[test]
    fn a_closed_input_is_a_rejection_and_the_copy_is_removed() {
        let mut f = Fixture::new();
        let mut t = Target::new();
        let a = f.add();
        f.add();
        drop(std::mem::replace(&mut t.input, mpsc::channel().1));
        let issue = started(start(&mut f, &t, PasteMode::All));
        let (delivery, copy) = t.send(&issue).expect("saved");
        assert_eq!(delivery, PasteDelivery::InputClosed);
        assert!(!copy.0.exists(), "the copy folder was removed");
        let outcome = paste::ticket_outcome(&delivery);
        assert!(
            f.queue.finish(end(&issue, outcome)).is_none(),
            "nothing more is sent"
        );
        assert_eq!(f.queue.item(a).expect("a").place, Place::Queued);
    }

    /// bracketed paste 모드는 항목마다 실제 입력 직전에 읽는다.
    #[test]
    fn the_bracketed_mode_is_read_right_before_each_input() {
        let mut f = Fixture::new();
        let mut t = Target::new();
        f.add();
        f.add();
        let first = started(start(&mut f, &t, PasteMode::All));
        t.set_bracketed(true);
        let _first_copy = delivered(t.send(&first));
        let second = f
            .queue
            .finish(end(&first, TicketOutcome::Accepted))
            .expect("continues");
        t.set_bracketed(false);
        let _second_copy = delivered(t.send(&second));
        let written = t.written();
        assert!(written[0].starts_with("\x1b[200~") && written[0].ends_with("\x1b[201~"));
        assert!(!written[1].contains('\x1b'));
    }

    #[test]
    fn delivery_results_map_to_ticket_outcomes() {
        assert_eq!(
            paste::ticket_outcome(&PasteDelivery::Delivered),
            TicketOutcome::Accepted
        );
        for (delivery, reason) in [
            (PasteDelivery::TargetRetired, PasteRejection::TargetRetired),
            (PasteDelivery::HardOccupied, PasteRejection::HardOccupied),
            (PasteDelivery::Minimized, PasteRejection::Unsupported),
            (PasteDelivery::InputClosed, PasteRejection::InputClosed),
            (PasteDelivery::OriginClosed, PasteRejection::Shutdown),
        ] {
            assert_eq!(
                paste::ticket_outcome(&delivery),
                TicketOutcome::Rejected(reason)
            );
        }
    }

    /// 실행을 시작한 창이 닫힌 뒤 도착한 사본은 터미널에 쓰지 않는다. 번호표는 Shutdown으로 한 번
    /// 끝나고 항목은 대기열에 남는다.
    #[test]
    fn a_copy_arriving_after_the_origin_window_closed_is_not_typed() {
        let mut f = Fixture::new();
        let mut t = Target::new();
        let a = f.add();
        f.add();
        let (_, seq) = f.queue.events_since(0);
        let issue = started(start(&mut f, &t, PasteMode::All));
        assert_eq!(f.queue.running().map(|run| run.2), Some(true));
        drop(std::mem::replace(&mut t.view, std::sync::Arc::new(())));
        assert_eq!(
            f.queue.running().map(|run| run.2),
            Some(false),
            "the settle step sees the closed window"
        );
        let (delivery, copy) = t.send(&issue).expect("saved");
        assert_eq!(delivery, PasteDelivery::OriginClosed);
        assert!(t.written().is_empty(), "nothing typed into the terminal");
        assert!(!copy.0.exists(), "the copy folder was removed");
        let ended = end(&issue, paste::ticket_outcome(&delivery));
        assert_eq!(
            ended.outcome,
            TicketOutcome::Rejected(PasteRejection::Shutdown)
        );
        assert!(f.queue.finish(ended).is_none(), "All does not go on");
        assert!(f.queue.finish(ended).is_none());
        assert!(f.queue.running().is_none());
        assert_eq!(f.queue.item(a).expect("a").place, Place::Queued);
        let failed: Vec<_> = f
            .queue
            .events_since(seq)
            .0
            .into_iter()
            .filter(|event| matches!(event, QueueEvent::PasteFailed { .. }))
            .collect();
        assert_eq!(
            failed,
            [QueueEvent::PasteFailed {
                id: a,
                reason: PasteRejection::Shutdown
            }],
            "the ticket ends once"
        );
    }

    /// 이미지 worker가 사본을 만들기 전에 죽으면 그 번호표가 한 번 돌아와 실행을 풀어 준다.
    #[test]
    fn a_ticket_lost_with_a_dead_image_worker_is_returned_once() {
        use crate::app::files::image_jobs::ImageWorker;
        let mut f = Fixture::new();
        let t = Target::new();
        let a = f.add();
        let issue = started(start(&mut f, &t, PasteMode::One));
        let mut jobs = ImageWorker::<u32>::new(std::sync::Arc::new(|| {}));
        jobs.submit_for(None, 0, || 1).expect("accepted");
        jobs.submit_for(Some(issue.ticket), 0, || panic!("worker dies"))
            .expect("accepted");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut lost = Vec::new();
        let mut done = Vec::new();
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                lost.extend(jobs.take_lost_tickets());
                done.extend(jobs.take_results());
                !lost.is_empty()
            }),
            "the lost ticket did not come back"
        );
        assert_eq!(lost, [issue.ticket]);
        assert_eq!(done, [1], "a finished job is not lost");
        assert!(jobs.take_lost_tickets().is_empty(), "returned once");
        assert_eq!(f.queue.remove(a), Err(ItemOpError::Busy));
        let failed = TicketOutcome::Rejected(PasteRejection::SaveFailed);
        assert!(f.queue.finish(end(&issue, failed)).is_none());
        assert!(matches!(
            start(&mut f, &t, PasteMode::One),
            StartPaste::Started(_)
        ));
    }

    /// 수락 토큰이 없는 mirror 대상에는 대기열 붙여넣기를 시작하지 않는다. 항목은 그대로 대기열에 있다.
    #[test]
    fn a_mirror_without_a_token_is_unsupported_and_sends_nothing() {
        let mut f = Fixture::new();
        let a = f.add();
        let (_state, session, sid, _root) = crate::state::tests::explorer_fixture(true);
        let binding = SurfaceBinding::capture(&session.read(), sid).expect("binding");
        assert!(binding.mirror_workspace().is_some());
        let view = std::sync::Arc::new(());
        assert!(matches!(
            f.queue.begin_paste(
                PasteMode::One,
                session.id,
                binding,
                std::sync::Arc::downgrade(&view),
                None,
            ),
            StartPaste::Unsupported
        ));
        assert!(f.queue.running().is_none());
        assert_eq!(f.queue.item(a).expect("a").place, Place::Queued);
    }

    /// worker가 요청 수신기를 놓았지만 아직 끝나지 않은 틈에 접수가 오면, 그 자리에서 옛 worker를
    /// 회수해 옛 번호표를 한 번 돌려준다. 새 worker의 결과는 새 번호표로 끝난다.
    #[test]
    fn a_ticket_of_a_worker_replaced_while_it_ends_is_returned_once() {
        use crate::app::files::image_jobs::{ImageJobRejected, ImageWorker};
        use std::time::Duration;
        let mut f = Fixture::new();
        let t = Target::new();
        f.add();
        let first = started(start(&mut f, &t, PasteMode::One));
        let mut jobs = ImageWorker::<u32>::new(std::sync::Arc::new(|| {}));
        let (entered, release) = jobs.hold_next_worker_exit();
        jobs.submit_for(Some(first.ticket), 0, || panic!("worker dies"))
            .expect("accepted");
        entered
            .recv_timeout(Duration::from_secs(10))
            .expect("the worker let go of its requests and still runs");
        // 회수는 worker가 끝나기를 기다린다. 그동안 다른 스레드가 풀어 준다.
        let releaser = std::thread::spawn(move || {
            tasty_utils::time::sleep(Duration::from_millis(100));
            release.send(()).expect("the worker waits");
        });
        assert!(matches!(
            jobs.submit_for(None, 0, || 9),
            Err(ImageJobRejected::Spawn(_))
        ));
        assert_eq!(
            jobs.take_lost_tickets(),
            [first.ticket],
            "the failed send reclaims the old worker"
        );
        releaser.join().expect("released");
        assert!(jobs.take_lost_tickets().is_empty(), "returned once");
        let failed = TicketOutcome::Rejected(PasteRejection::SaveFailed);
        assert!(f.queue.finish(end(&first, failed)).is_none());
        let second = started(start(&mut f, &t, PasteMode::One));
        jobs.submit_for(Some(second.ticket), 0, || 2)
            .expect("a new worker");
        assert_eq!(jobs.pending_tickets(), [second.ticket]);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut done = Vec::new();
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                done.extend(jobs.take_results());
                !done.is_empty()
            }),
            "the new job did not finish"
        );
        assert_eq!(done, [2]);
        assert!(
            jobs.pending_tickets().is_empty(),
            "ended with its own ticket"
        );
        assert!(jobs.take_lost_tickets().is_empty());
    }

    /// 창이 열려 있으면 결과의 사유 그대로, 창이나 engine이 끝났으면 Shutdown으로 끝난다.
    /// 터미널에는 아무것도 쓰지 않고 항목은 대기열에 남는다.
    fn a_failure_after_the_window_closed_ends_as_shutdown(
        f: &mut Fixture,
        t: &mut Target,
        issue: &Issue,
        reason: PasteRejection,
    ) {
        assert_eq!(
            f.queue.rejection_for(issue.ticket, reason, |_| true),
            reason,
            "{reason:?} while the window is open"
        );
        assert_eq!(
            f.queue.rejection_for(issue.ticket, reason, |_| false),
            PasteRejection::Shutdown,
            "{reason:?} after the engine ended"
        );
        drop(std::mem::replace(&mut t.view, std::sync::Arc::new(())));
        let decided = f.queue.rejection_for(issue.ticket, reason, |_| true);
        assert_eq!(decided, PasteRejection::Shutdown, "{reason:?}");
        assert!(
            f.queue
                .finish(end(issue, TicketOutcome::Rejected(decided)))
                .is_none()
        );
        assert!(t.written().is_empty(), "{reason:?}: nothing typed");
        assert_eq!(f.queue.item(issue.item).expect("item").place, Place::Queued);
        assert_eq!(f.queue.queue().first(), Some(&issue.item));
    }

    /// 원 창이 닫힌 뒤 도착한 복사 실패, worker 손실, 저장 접수 거절은 모두 Shutdown으로 끝난다.
    #[test]
    fn failures_after_the_origin_window_closed_end_as_shutdown() {
        use crate::app::files::image_jobs::{ImageJobRejected, ImageWorker};
        let mut f = Fixture::new();
        let mut t = Target::new();
        f.add();

        // 복사 실패: 사본을 만들 원본을 읽지 못한다.
        let issue = started(start(&mut f, &t, PasteMode::One));
        let missing = f.dir.path().join_local("missing.png");
        assert!(paste::save_copy("capture.png", &missing).is_err());
        a_failure_after_the_window_closed_ends_as_shutdown(
            &mut f,
            &mut t,
            &issue,
            PasteRejection::SaveFailed,
        );

        // worker 손실: 사본을 만들기 전에 worker가 죽는다.
        let issue = started(start(&mut f, &t, PasteMode::One));
        let mut jobs = ImageWorker::<u32>::new(std::sync::Arc::new(|| {}));
        jobs.submit_for(Some(issue.ticket), 0, || panic!("worker dies"))
            .expect("accepted");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut lost = Vec::new();
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                lost.extend(jobs.take_lost_tickets());
                !lost.is_empty()
            }),
            "the lost ticket did not come back"
        );
        assert_eq!(lost, [issue.ticket]);
        a_failure_after_the_window_closed_ends_as_shutdown(
            &mut f,
            &mut t,
            &issue,
            PasteRejection::SaveFailed,
        );

        // 저장 접수 거절: worker가 요청을 받지 않는다.
        let issue = started(start(&mut f, &t, PasteMode::One));
        let mut refusing = ImageWorker::<u32>::new(std::sync::Arc::new(|| {}));
        refusing.begin_shutdown();
        assert_eq!(
            refusing.submit_for(Some(issue.ticket), 0, || 1),
            Err(ImageJobRejected::ShuttingDown)
        );
        a_failure_after_the_window_closed_ends_as_shutdown(
            &mut f,
            &mut t,
            &issue,
            PasteRejection::SaveRejected,
        );
    }
}
