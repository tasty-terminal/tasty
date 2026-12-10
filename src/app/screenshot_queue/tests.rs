use super::{
    CaptureBusy, CaptureRejected, ItemId, OwnedCaptureFile, Place, QueueEvent, ScreenshotQueue,
    SessionId,
};
use std::path::{Path, PathBuf};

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
        let mut queue = ScreenshotQueue::open(Some(dir.path().join("queue")), true);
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
        let path = self.dir.path().join(format!("shot-{}.png", self.made));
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
        count_files(&self.dir.path().join("queue"))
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
    let id = f.queue.admit_capture(f.session, file).expect("admitted");
    assert!(!source.exists(), "the worker file was moved");
    let original = f.original(id);
    assert!(original.starts_with(f.dir.path().join("queue")));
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
    let blocker = dir.path().join("queue");
    std::fs::write(&blocker, b"not a folder").expect("blocker");
    let mut queue = ScreenshotQueue::open(Some(blocker), false);
    let session = queue.begin_capture_session(window()).expect("session");
    let source = dir.path().join("shot.png");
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
    assert!(f.queue.move_to_history(a));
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
        assert!(f.queue.move_to_history(*id));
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
        assert!(f.queue.move_to_history(*id));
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
    assert!(f.queue.remove(id));
    assert!(!original.exists());
    assert!(!f.queue.remove(id));
}

#[test]
fn ending_the_store_removes_its_files_but_not_single_captures() {
    let mut f = Fixture::new();
    f.add();
    let kept = f.add();
    assert!(f.queue.move_to_history(kept));
    let single = f.dir.path().join("screenshot-1.png");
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
    let root = dir.path().join("queue");
    std::fs::create_dir_all(root.join("nested")).expect("folders");
    std::fs::write(root.join("capture-1.png"), b"png").expect("leftover");
    drop(ScreenshotQueue::open(Some(root.clone()), false));
    assert_eq!(count_files(&root), 1, "no sweep without the home lock");
    drop(ScreenshotQueue::open(Some(root.clone()), true));
    assert_eq!(count_files(&root), 0);
    assert!(root.join("nested").is_dir(), "folders are left alone");
}

/// 같은 폴더를 쓰는 다른 저장소(다른 프로세스)의 파일은 이름이 겹치지 않고, 끝날 때도 지우지 않는다.
#[test]
fn files_of_another_store_in_the_same_folder_are_left_alone() {
    let mut f = Fixture::new();
    let mine = f.add();
    let root = f.dir.path().join("queue");
    let mut other = ScreenshotQueue::open(Some(root.clone()), false);
    let session = other.begin_capture_session(window()).expect("session");
    let source = f.dir.path().join("theirs.png");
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
    let leftover = root.join("capture-1-0-0-1.png");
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
    let target = dir.path().join("screenshots");
    std::fs::create_dir_all(&target).expect("folder");
    std::fs::write(target.join("screenshot-1.png"), b"png").expect("single capture");
    let root = dir.path().join("queue");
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
    assert!(f.queue.remove(id));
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
