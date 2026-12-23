//! 주 스레드가 부르는 자리가 네트워크 상태 파일과 느린 잠금에 닿지 않는지 본다. 주 스레드로 표시한
//! 스레드가 파일이나 그 잠금에 닿으면 debug 빌드는 그 자리에서 멈춘다.

use crate::view::{lock_io, mark_main_thread};

use super::*;

/// 주 스레드가 부르는 것 전부. 걸린 시간을 돌려준다.
fn main_thread_calls(master: &NetworkNodes, hub: &NetworkNodes) -> Duration {
    let started = Instant::now();
    assert_eq!(
        hub.membership().expect("membership")["membership"]["parent"],
        "m"
    );
    assert!(hub.pending().expect("pending")["items"].is_array());
    assert!(master.pending().expect("pending")["received"].is_object());
    assert_eq!(
        master.show(false).expect("graph")["nodes"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(master.show(true).expect("failed graph"), Value::Null);
    // 설정 적용과 주기 통신 켜기.
    hub.apply(&hub.settings());
    hub.start_polling();
    master.apply(&master.settings());
    master.start_polling();
    assert!(master.exclude_change_allowed().is_ok());
    started.elapsed()
}

#[test]
fn the_main_thread_gets_its_answers_while_the_network_side_holds_its_locks_and_waits() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &["h"]);
    let hub = net.add("h", NetworkRole::Hub, &["l"]);
    let leaf = net.add("l", NetworkRole::Leaf, &[]);
    assert_eq!(configure(&master)["state"], "completed");

    // 네트워크 쪽이 소속 파일과 목록의 잠금을 쥐고 있다.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (free_tx, free_rx) = std::sync::mpsc::channel::<()>();
    let holder = {
        let (master, hub) = (master.clone(), hub.clone());
        std::thread::spawn(move || {
            let _membership = lock_io(&hub.inner.membership_file);
            let _outbox = lock_io(&hub.inner.upward.outbox);
            let _inbox = lock_io(&master.inner.upward.inbox);
            let _peers = lock_io(&master.inner.peers_file);
            held_tx.send(()).expect("held");
            // 주 스레드 쪽이 끝났다고 알릴 때까지 쥔다.
            free_rx
                .recv_timeout(Duration::from_secs(20))
                .expect("freed in time");
        })
    };
    held_rx.recv().expect("the locks are held");
    // 하위가 답하지 않는 동안이다: leaf가 구성 요청에 늦게 답한다.
    net.set("l", Peer::Slow(leaf, Duration::from_secs(2)));

    let main = {
        let (master, hub) = (master.clone(), hub.clone());
        std::thread::spawn(move || {
            mark_main_thread();
            let mut took = main_thread_calls(&master, &hub);
            let started = Instant::now();
            let begun = master
                .start_configure(10_000, DEFAULT_MAX_RESPONSE_BYTES, None)
                .expect("started");
            assert_eq!(begun["state"], "running");
            assert_eq!(
                master.configure_status(None).expect("status")["state"],
                "running"
            );
            let busy = master
                .start_labels_refresh(None)
                .expect_err("one job at a time");
            assert_eq!(busy.reason, "configure_running");
            took += started.elapsed();
            // 구성이 하위를 기다리는 동안에도 같다.
            took + main_thread_calls(&master, &hub)
        })
    };
    let took = main
        .join()
        .expect("the main thread reached a file or a slow lock");
    assert!(took < Duration::from_millis(500), "the calls took {took:?}");
    free_tx.send(()).expect("freed");
    holder.join().expect("holder");
    assert_eq!(ended(&master)["state"], "completed");
}

#[test]
fn a_read_before_the_state_is_loaded_is_refused_and_does_not_wait() {
    let home = tempfile::tempdir().expect("home");
    let net = Net::new();
    let node = NetworkNodes::new(
        SimHost {
            net: Arc::clone(&net),
            id: "n".into(),
            home: home.path().to_path_buf(),
        },
        Arc::new(SimBelow {
            net,
            me: "n".into(),
        }),
    );
    // 읽기가 끝나기 전이면 거절이고, 끝난 뒤에는 답한다. 어느 쪽이든 기다리지 않는다.
    match node.membership() {
        Ok(shown) => assert_eq!(shown["membership"], Value::Null),
        Err(refusal) => assert_eq!(refusal.reason, "state_loading"),
    }
    node.wait_loaded();
    assert_eq!(
        node.membership().expect("loaded")["membership"],
        Value::Null
    );
}
