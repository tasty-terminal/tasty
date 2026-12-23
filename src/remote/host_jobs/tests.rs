//! 줄의 순서·독립·상한과 연결이 끊긴 뒤의 처리. 막는 쪽은 시험이 [`Hold`]로 쥔다.

use super::*;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tasty_ipc::stream::{StreamFrame, StreamTag};
use tasty_ipc::stream_hub::SinkReceiver;

const LIMIT: Duration = Duration::from_secs(30);

fn connect(hub: &StreamHub) -> (StreamClientId, SinkReceiver) {
    let client = hub.alloc_id();
    (client, hub.register(client))
}

/// 결과를 글자 그대로 회신하는 조회.
fn ask(
    jobs: &HostJobs,
    hub: &StreamHub,
    client: StreamClientId,
    work: impl FnOnce() -> Result<String, String> + Send + 'static,
) {
    jobs.query(hub, client, work, move |hub, result| {
        let text = result.unwrap_or_else(|reason| format!("refused: {reason}"));
        let _sent = hub.push(
            client,
            StreamFrame::new(StreamTag::Control, text.into_bytes()),
        );
    });
}

fn reply(sink: &SinkReceiver) -> String {
    let frame = sink.recv_timeout(LIMIT).expect("a reply");
    String::from_utf8(frame.payload).expect("text")
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_connection_gets_its_replies_in_the_order_it_asked() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (client, sink) = connect(&hub);
    let hold = jobs.hold_queries(client);
    for n in 0..20 {
        ask(&jobs, &hub, client, move || Ok(n.to_string()));
    }
    assert!(sink.try_recv().is_err(), "a reply passed the held query");
    drop(hold);
    let replies: Vec<_> = (0..20).map(|_| reply(&sink)).collect();
    assert_eq!(replies, (0..20).map(|n| n.to_string()).collect::<Vec<_>>());
}

#[test]
fn a_stuck_connection_holds_back_neither_others_nor_transfers() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (stuck, stuck_sink) = connect(&hub);
    let (other, other_sink) = connect(&hub);
    let hold = jobs.hold_queries(stuck);
    ask(&jobs, &hub, stuck, || Ok("late".into()));
    ask(&jobs, &hub, other, || Ok("other".into()));
    assert_eq!(reply(&other_sink), "other");
    let (done, transferred) = mpsc::channel();
    jobs.transfer(move || done.send(()).expect("the test waits"))
        .expect("accepted");
    transferred.recv_timeout(LIMIT).expect("the transfer ran");
    assert!(stuck_sink.try_recv().is_err());
    drop(hold);
    assert_eq!(reply(&stuck_sink), "late");
}

/// 상한을 넘은 조회는 기다리지 않고 사유를 받는다. 앞서 접수한 조회의 회신은 그대로 온다.
#[test]
fn a_full_queue_refuses_at_once() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (client, sink) = connect(&hub);
    let hold = jobs.hold_queries(client);
    for _ in 0..QUEUE_CAP {
        // 회신 없이 끝난다. 허브의 송신 상한과 섞이지 않게 한다.
        jobs.query(&hub, client, || Ok(()), |_, _| {});
    }
    ask(&jobs, &hub, client, || Ok("ran".into()));
    assert_eq!(reply(&sink), format!("refused: {}", Rejected::Busy));
    drop(hold);
    wait_until("the queue never drained", || {
        jobs.lock().queues.is_empty() && jobs.lock().running.is_empty()
    });
    ask(&jobs, &hub, client, || Ok("ran".into()));
    assert_eq!(reply(&sink), "ran");
}

/// worker 상한만큼의 연결이 걸려도 접수는 기다리지 않고, 자리가 나면 이어서 실행한다.
#[test]
fn stuck_connections_never_start_more_workers_than_the_cap() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let mut holds: Vec<_> = (0..WORKER_CAP)
        .map(|_| jobs.hold_queries(connect(&hub).0))
        .collect();
    let (client, sink) = connect(&hub);
    ask(&jobs, &hub, client, || Ok("ran".into()));
    assert_eq!(jobs.lock().workers, WORKER_CAP);
    assert!(sink.try_recv().is_err());
    holds.pop();
    assert_eq!(reply(&sink), "ran");
}

/// 끊긴 연결의 조회는 차례가 와도 실행하지 않는다. 접수한 전송은 실행한다.
#[test]
fn a_gone_connection_drops_its_queries_but_not_its_transfers() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (client, _sink) = connect(&hub);
    let (queries, transfers) = (jobs.hold_queries(client), jobs.hold_transfers());
    let (ran, seen) = mpsc::channel();
    let query = ran.clone();
    ask(&jobs, &hub, client, move || {
        query.send("query").expect("the test listens");
        Ok(String::new())
    });
    jobs.transfer(move || ran.send("transfer").expect("the test listens"))
        .expect("accepted");
    hub.unregister(client);
    drop((queries, transfers));
    // 두 작업이 송신 쪽을 모두 놓으면 끝난다.
    assert_eq!(seen.iter().collect::<Vec<_>>(), ["transfer"]);
}

#[test]
fn a_panicking_job_does_not_stop_its_queue() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (client, sink) = connect(&hub);
    ask(&jobs, &hub, client, || panic!("injected"));
    ask(&jobs, &hub, client, || Ok("next".into()));
    assert_eq!(reply(&sink), "next");
}

/// 종료는 접수한 전송이 끝나기를 기다리고 조회는 기다리지 않는다.
#[test]
fn shutdown_waits_for_transfers_only() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let (client, sink) = connect(&hub);
    let _stuck = jobs.hold_queries(client);
    let hold = jobs.hold_transfers();
    let (done, finished) = mpsc::channel();
    jobs.transfer(move || done.send(()).expect("the test waits"))
        .expect("accepted");
    assert_eq!(jobs.poll_shutdown(), 2);
    assert_eq!(jobs.transfer(|| {}), Err(Rejected::ShuttingDown));
    ask(&jobs, &hub, client, || Ok("ran".into()));
    assert_eq!(reply(&sink), format!("refused: {}", Rejected::ShuttingDown));
    drop(hold);
    finished.recv_timeout(LIMIT).expect("the transfer ran");
    wait_until("the transfer stays counted", || jobs.poll_shutdown() == 0);
}

/// 끊긴 연결의 기다리던 조회는 worker가 모두 걸려 있어도 바로 사라진다. 실행 중인 조회와 다른 줄은 그대로다.
#[test]
fn forgetting_a_connection_drops_its_waiting_queries_at_once() {
    let (jobs, hub) = (HostJobs::default(), StreamHub::new());
    let [running, waiting, other] = [(); 3].map(|()| connect(&hub));
    let hold = jobs.hold_queries(running.0);
    let mut others: Vec<_> = (1..WORKER_CAP)
        .map(|_| jobs.hold_queries(connect(&hub).0))
        .collect();
    let (kept, held) = mpsc::channel::<()>();
    for client in [running.0, waiting.0] {
        let kept = kept.clone();
        ask(&jobs, &hub, client, move || {
            drop(kept);
            Ok("ran".into())
        });
    }
    drop(kept);
    ask(&jobs, &hub, other.0, || Ok("other".into()));
    for client in [running.0, waiting.0] {
        hub.unregister(client);
        jobs.forget_client(client);
    }
    assert_eq!(held.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    assert_eq!(jobs.lock().ready, [Queue::Queries(other.0)]);
    others.pop();
    assert_eq!(reply(&other.1), "other");
    drop((hold, others));
    wait_until("a queue stays behind", || {
        let state = jobs.lock();
        state.queues.is_empty() && state.running.is_empty() && state.workers == 0
    });
}
