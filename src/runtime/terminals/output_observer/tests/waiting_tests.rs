//! The main loop hands lines over and gets answers back; parsing, opening the file and draining the
//! sink belong to the worker.
use super::*;
use tasty_utils::local_path::LocalPathExt as _;
use tasty_utils::test_wait::holds_by;

fn memory() -> tasty_memory::writer::MemoryAccess {
    tasty_memory::writer::MemoryAccess::inline(Arc::new(std::sync::Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    )))
}

fn file_spec(path: Option<PathBuf>) -> ObserverSpec {
    ObserverSpec {
        surface_id: Some(1),
        parsers: vec!["path".into()],
        kinds: None,
        sink: SinkSpec::File { path },
    }
}

fn soon(ready: impl FnMut() -> bool) -> bool {
    holds_by(
        std::time::Instant::now() + std::time::Duration::from_secs(10),
        ready,
    )
}

fn started(start: &SinkStart) -> Result<(), ObserverError> {
    let mut result = None;
    assert!(soon(|| {
        result = result.take().or_else(|| start.poll());
        result.is_some()
    }));
    result.unwrap()
}

/// The reader end of the FIFO stays closed, so the worker cannot even open its sink. Everything the
/// main loop does must return anyway, and the lines sent meanwhile must be written afterwards.
#[cfg(unix)]
#[test]
fn a_sink_that_cannot_be_opened_yet_holds_only_its_worker() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join_local("sink");
    let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a valid nul-terminated path for the duration of the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);

    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wakes = woken.clone();
    let host = SinkHost {
        wake: Arc::new(move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        }),
        ..memory().into()
    };
    let path = fifo.clone();
    // The loop thread mark makes a wait that came back to this thread fail.
    let (start, end) = std::thread::spawn(move || {
        tasty_utils::loop_thread::mark();
        let mut router = ObserverRouter::new();
        let (id, start) = router.register(file_spec(Some(path)), host).unwrap();
        router.dispatch_text(1, "/owned/first.rs\n/owned/second.rs\n");
        assert!(router.info(id).is_some());
        let end = router.unregister(id).unwrap();
        assert!(!router.wants(1), "the observer is gone at once");
        assert!(router.info(id).is_none());
        (start, end)
    })
    .join()
    .unwrap();
    assert!(start.poll().is_none());
    assert!(!end.is_finished());
    assert_eq!(woken.load(Ordering::SeqCst), 0);

    let written = std::fs::read_to_string(&fifo).unwrap();
    assert_eq!(written.lines().count(), 2, "{written}");
    assert!(written.contains("/owned/second.rs"), "{written}");
    assert!(soon(|| end.is_finished()));
    assert!(matches!(start.poll(), Some(Ok(()))));
    assert!(woken.load(Ordering::SeqCst) >= 2, "start and end both wake");
}

#[test]
fn the_end_is_reported_after_every_accepted_line_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let sink = dir.path().join_local("explicit.jsonl");
    let mut router = ObserverRouter::new();
    let (id, _) = router
        .register(file_spec(Some(sink.clone())), memory())
        .unwrap();
    for i in 0..2_000 {
        router.dispatch_text(1, &format!("/tmp/explicit-{i}\n"));
    }
    let end = router.unregister(id).unwrap();
    assert!(soon(|| end.is_finished()));
    let written = std::fs::read_to_string(&sink).unwrap();
    assert_eq!(written.lines().count(), 2_000);
    assert!(
        written
            .lines()
            .last()
            .unwrap()
            .contains("/tmp/explicit-1999")
    );
}

#[test]
fn a_file_that_cannot_be_opened_reports_the_error_and_leaves_no_observer() {
    let dir = tempfile::tempdir().unwrap();
    let mut router = ObserverRouter::new();
    let (id, start) = router
        .register(file_spec(Some(dir.path().to_path_buf())), memory())
        .unwrap();
    assert!(matches!(started(&start), Err(ObserverError::FileOpen(_))));
    assert!(!router.wants(1));
    assert!(router.info(id).is_none());
    assert!(router.list().is_empty());
    assert!(matches!(
        router.unregister(id),
        Err(ObserverError::NotFound(_))
    ));
}

#[test]
fn the_worker_counts_what_it_parsed_and_the_kind_filter_applies() {
    let dir = tempfile::tempdir().unwrap();
    let mut router = ObserverRouter::new();
    let (id, _) = router
        .register(
            ObserverSpec {
                parsers: vec!["path".into(), "url".into()],
                kinds: Some(vec!["url".into()]),
                ..file_spec(Some(dir.path().join_local("kinds.jsonl")))
            },
            memory(),
        )
        .unwrap();
    router.dispatch_text(1, "/owned/only-a-path.rs\nhttps://owned.invalid/a\n");
    assert!(soon(|| router.info(id).unwrap().total_out == 1));
    let info = router.info(id).unwrap();
    assert_eq!((info.total_in, info.dropped), (1, 0));
    assert!(info.last_event_ms.is_some());
}

/// Lines are refused only past the limit, and a line longer than the limit still passes alone.
#[test]
fn lines_past_the_pending_limit_are_dropped_and_counted_until_the_worker_reads() {
    let (lines, mut feed) = line_feed(vec![lookup("url").unwrap()], None, Default::default());
    let line = |text: String| OutputLine {
        index: 0,
        text: text.into(),
    };
    let half = "x".repeat(line_feed::PENDING_BYTES / 2);
    assert!(lines.send(line(half.clone())).is_ok());
    assert!(matches!(lines.send(line(half)), Err(Refused::Full)));
    assert!(lines.send(line("https://owned.invalid/a".into())).is_ok());
    assert_eq!(feed.recv().unwrap().kind, "url");
    let long = "x".repeat(line_feed::PENDING_BYTES + 1);
    assert!(lines.send(line(long)).is_ok());
    let (lines, feed) = line_feed(Vec::new(), None, Default::default());
    drop(feed);
    assert!(matches!(
        lines.send(line(String::new())),
        Err(Refused::Closed)
    ));
}

/// Output without items may never stop, so looking for the next item ends at its limit even though
/// lines are still waiting.
#[test]
fn looking_for_an_item_ends_at_its_limit_while_lines_are_waiting() {
    use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
    let (lines, mut feed) = line_feed(vec![lookup("url").unwrap()], None, Default::default());
    for text in ["no item", "no item either", "https://owned.invalid/a"] {
        let line = OutputLine {
            index: 0,
            text: text.into(),
        };
        assert!(lines.send(line).is_ok());
    }
    let now = std::time::Instant::now();
    assert_eq!(feed.try_recv(now), Err(TryRecvError::Empty));
    let waited = feed.recv_timeout(std::time::Duration::ZERO);
    assert_eq!(waited, Err(RecvTimeoutError::Timeout));
    let later = now + std::time::Duration::from_secs(60);
    assert_eq!(feed.try_recv(later).unwrap().kind, "url");
}

/// One item, then output without items that lasts as long as the sink is willing to look.
struct EndlessOutput {
    item: Option<tasty_output::ParsedItem>,
    store: Arc<std::sync::Mutex<tasty_memory::MemoryStore>>,
    stored: Arc<std::sync::atomic::AtomicUsize>,
}

impl EndlessOutput {
    fn count_stored(&self) {
        let store = self.store.lock().unwrap();
        let all = tasty_memory::ListOpts::default();
        let records = store.list(&tasty_memory::Scope::Global, &all).unwrap();
        self.stored.store(records.len(), Ordering::SeqCst);
    }
}

impl line_feed::ItemSource for EndlessOutput {
    fn recv(&mut self) -> Result<tasty_output::ParsedItem, std::sync::mpsc::RecvError> {
        self.item.take().ok_or(std::sync::mpsc::RecvError)
    }
    fn recv_timeout(
        &mut self,
        _: std::time::Duration,
    ) -> Result<tasty_output::ParsedItem, std::sync::mpsc::RecvTimeoutError> {
        self.count_stored();
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    }
    fn try_recv(
        &mut self,
        until: std::time::Instant,
    ) -> Result<tasty_output::ParsedItem, std::sync::mpsc::TryRecvError> {
        let left = until.saturating_duration_since(std::time::Instant::now());
        assert!(left <= std::time::Duration::from_secs(1), "{left:?}");
        Err(std::sync::mpsc::TryRecvError::Empty)
    }
}

#[test]
fn an_item_is_stored_while_output_without_items_goes_on() {
    let store = Arc::new(std::sync::Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    ));
    let stored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let output = EndlessOutput {
        item: Some(tasty_output::ParsedItem {
            kind: "url",
            line: 0,
            byte_start: 0,
            byte_end: 0,
            data: serde_json::json!({}),
        }),
        store: store.clone(),
        stored: stored.clone(),
    };
    let access = tasty_memory::writer::MemoryAccess::inline(store);
    memory_sink::run(61, 0, output, access, Default::default());
    assert_eq!(stored.load(Ordering::SeqCst), 1);
}
