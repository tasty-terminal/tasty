use super::*;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tasty_output::ParsedItem;
use tasty_utils::test_wait::holds_by_every;

fn delayed() -> (ObserverRouter, mpsc::Sender<()>, mpsc::Receiver<()>) {
    let (release, wait) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let join = thread::spawn(move || {
        wait.recv().unwrap();
        done.send(()).unwrap();
    });
    let mut router = ObserverRouter::new();
    router.retired.add(1, join, Default::default(), 0);
    (router, release, finished)
}

fn joined(router: &mut ObserverRouter) -> ShutdownProgress {
    // poll_shutdown 은 이미 끝난 sink worker 만 join 하므로 기한 뒤 관측 읽기에서도 부른다.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut progress = None;
    assert!(
        holds_by_every(deadline, Duration::from_millis(1), |_| {
            let polled = router.poll_shutdown();
            let joined = polled.pending == 0;
            progress = Some(polled);
            joined
        }),
        "worker never joined"
    );
    progress.expect("checked above")
}

#[test]
fn a_delayed_sink_stays_owned_until_its_actual_nonblocking_join() {
    let (mut router, release, done) = delayed();
    assert_eq!(router.poll_shutdown().pending, 1);
    assert_eq!(router.poll_shutdown().joined, 0);
    assert_eq!(router.retired.len(), 1);
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(2)).unwrap();
    let progress = joined(&mut router);
    assert_eq!(progress.joined, 1);
    assert!(progress.clean());
    assert_eq!(router.poll_shutdown(), progress);
}

#[test]
fn an_observer_worker_panic_is_joined_but_not_clean_completion() {
    let mut router = ObserverRouter::new();
    router.retired.add(
        2,
        thread::spawn(|| panic!("owned observer worker fault")),
        Default::default(),
        0,
    );
    let progress = joined(&mut router);
    assert_eq!(progress.joined, 1);
    assert_eq!(progress.panicked, 1);
    assert!(!progress.clean());
    assert_eq!(router.poll_shutdown(), progress);
}

#[test]
fn timeout_keeps_the_handle_and_drop_does_not_restart_an_unbounded_wait() {
    let (mut router, release, done) = delayed();
    let start = Instant::now();
    let mut drain = crate::app::shutdown::writer_drain::WriterDrain::default();
    assert!(drain.keep_waiting(router.poll_shutdown().pending, start, "owned timeout"));
    assert!(!drain.keep_waiting(
        router.poll_shutdown().pending,
        start + crate::app::shutdown::writer_drain::WRITER_DRAIN_TIMEOUT,
        "owned timeout",
    ));
    router.fence_submissions();
    assert_eq!(router.retired.len(), 1);
    assert_eq!(router.poll_shutdown().joined, 0);
    let (dropped, seen) = mpsc::channel();
    let owner = thread::spawn(move || {
        drop(router);
        dropped.send(()).unwrap();
    });
    let observation = seen.recv_timeout(Duration::from_secs(1));
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(2)).unwrap();
    owner.join().unwrap();
    assert!(observation.is_ok(), "Drop blocked on an unfinished sink");
}

#[test]
fn fenced_memory_sink_cannot_submit_after_writer_drain_begins() {
    let store: Arc<Mutex<dyn tasty_memory::MemoryStorage>> = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    ));
    let tally = Arc::new(memory_sink::SinkTally::default());
    tally.close_submissions();
    let (send, receive) = mpsc::sync_channel(1);
    send.send(ParsedItem {
        kind: "path",
        line: 0,
        byte_start: 0,
        byte_end: 1,
        data: json!({"path":"owned"}),
    })
    .unwrap();
    drop(send);
    memory_sink::run(
        7,
        0,
        receive,
        tasty_memory::writer::MemoryAccess::inline(store.clone()),
        tally.clone(),
    );
    assert_eq!(
        tally
            .submit_rejected
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert_eq!(
        store
            .lock()
            .unwrap()
            .count(&tasty_memory::Scope::Global, None)
            .unwrap(),
        0
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_file_sink_is_not_reported_as_clean_just_because_it_joined() {
    let mut router = ObserverRouter::new();
    let store: Arc<Mutex<dyn tasty_memory::MemoryStorage>> = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    ));
    router
        .register(
            ObserverSpec {
                surface_id: Some(3),
                parsers: vec!["url".into()],
                kinds: None,
                sink: SinkSpec::File {
                    path: Some("/dev/full".into()),
                },
            },
            tasty_memory::writer::MemoryAccess::inline(store),
        )
        .unwrap();
    router.dispatch_text(3, "https://owned.invalid/observer\n");
    let progress = joined(&mut router);
    assert_eq!(progress.joined, 1);
    assert_eq!(progress.failed, 1);
    assert!(!progress.clean());
}

/// The app keeps running when an engine goes away. Its router must not wait for the store, and the
/// app must still own the accepted work until it is stored.
#[test]
fn dropping_a_router_leaves_accepted_work_to_the_app_without_waiting() {
    use tasty_memory::writer::{ChangeFeed, MemoryAccess, WriterStore};
    use tasty_utils::batch_writer::{Limits, SystemClock};
    let store: Arc<Mutex<dyn tasty_memory::MemoryStorage>> = Arc::new(Mutex::new(
        tasty_memory::MemoryStore::open_in_memory().unwrap(),
    ));
    let changes = Arc::new(ChangeFeed::default());
    let mut writer = tasty_memory::writer::spawn(
        WriterStore::shared(store.clone()),
        changes.clone(),
        Limits::default(),
        Arc::new(SystemClock),
        Arc::new(|| {}),
    )
    .unwrap();
    let locked = store.lock().unwrap();
    let closed = ClosedSinks::default();
    let mut router = ObserverRouter::new();
    let (id, _) = router
        .register(
            ObserverSpec {
                surface_id: Some(3),
                parsers: vec!["path".into()],
                kinds: None,
                sink: SinkSpec::Memory { max_records: 1 },
            },
            SinkHost {
                closed: closed.clone(),
                ..MemoryAccess::writer(writer.handle(), changes).into()
            },
        )
        .unwrap();
    router.dispatch_text(3, "/owned/first.rs\n/owned/second.rs\n");
    let deadline = Instant::now() + Duration::from_secs(3);
    assert!(holds_by_every(deadline, Duration::from_millis(1), |_| {
        writer.stats().admitted != 0
    }));
    // The store stays locked here, so a Drop that waited would never return.
    drop(router);
    assert_eq!(closed.poll_shutdown().pending, 1);
    drop(locked);
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(holds_by_every(deadline, Duration::from_millis(1), |_| {
        closed.poll_shutdown().pending == 0
    }));
    let progress = closed.poll_shutdown();
    assert_eq!(progress.joined, 1);
    assert!(progress.clean(), "{progress:?}");
    let records = store
        .lock()
        .unwrap()
        .list(
            &tasty_memory::Scope::Global,
            &tasty_memory::ListOpts {
                prefix: Some(format!("tasty.observer.{id}.")),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        records.len(),
        1,
        "post-commit retention delete must also finish"
    );
    writer.begin_shutdown();
    // writer 종료 poll 은 끝난 worker 를 join 만 해 기한 뒤 관측 읽기에서도 부른다.
    let deadline = Instant::now() + Duration::from_secs(3);
    assert!(holds_by_every(deadline, Duration::from_millis(1), |_| {
        writer.poll_shutdown() == 0
    }));
}
