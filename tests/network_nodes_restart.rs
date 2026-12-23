//! 맡은 노드나 마스터를 계획해서 끄고 다시 켰을 때 맡긴 task를 이어서 하는지 새로 시작하는지를 실제 호스트
//! 사이에서 확인한다. 종료 기록은 시험이 직접 적고, 끝의 시험 하나만 종료 명령으로 끈다. 도우미는 `network_nodes_common::placed`에 있다.
#![cfg(unix)]

mod attach_common;
mod common;
mod network_nodes_common;

use std::time::Duration;

use network_nodes_common::Node as _;
use network_nodes_common::placed::*;
use network_nodes_common::restartable::Restartable;
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

fn outbox(host: &Restartable) -> Value {
    let text = std::fs::read(network_file(host, "outbox.json")).expect("outbox.json");
    serde_json::from_slice(&text).expect("json")
}

/// 꺼진 호스트에 종료 기록을 남긴다. 적는 것은 그때 맡고 있던 workflow다.
fn record_shutdown(host: &Restartable, resume: bool) {
    let entrusted = outbox(host)["entrusted"].clone();
    assert_eq!(entrusted.as_object().map(serde_json::Map::len), Some(1));
    let record = json!({"resume": resume, "at_ms": 1, "entrusted": entrusted, "expected": {}});
    std::fs::write(network_file(host, "shutdown.json"), record.to_string()).expect("written");
}

/// 판정을 마쳤고 마스터의 확인까지 받았다.
fn judged(host: &Restartable) {
    eventually("the verdict is confirmed", || {
        let left = outbox(host);
        left["verdicts"].is_null()
            && left["items"].as_array().is_some_and(Vec::is_empty)
            && !network_file(host, "shutdown.json").exists()
    });
}

/// 표지를 남기고 껐거나 갑자기 꺼졌으면 앞의 실행을 이어서 지켜보고 또 돌리지 않는다.
#[test]
fn a_leaf_that_goes_on_does_not_run_the_task_again() {
    for marked in [true, false] {
        let mut net = Net::new();
        let work = Work::new();
        let placed = place_watched(&net, &work);
        net.leaf.crash();
        if marked {
            record_shutdown(&net.leaf, true);
        }
        net.boot_leaf();
        judged(&net.leaf);
        // 마스터가 상태를 묻는 간격(3초)을 몇 번 지난다.
        tasty_utils::time::sleep(Duration::from_secs(8));
        work.stays_running();
        assert_eq!(work.runs(), 1, "marked: {marked}");
        assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());
        assert_eq!(placed_state(&net.master, &placed.task), "running");
    }
}

/// 표지 없이 끈 노드는 앞의 실행을 멈추고, 마스터는 멈춘 것이 확인된 뒤에 새 회차를 맡긴다. 멈추면서 생긴 끝은
/// task의 실패가 되지 않는다. 그 머신에만 있는 실행은 그대로 이어진다.
#[test]
fn a_leaf_that_does_not_go_on_stops_the_run_before_the_next_attempt_starts() {
    let mut net = Net::new();
    let (work, own) = (Work::new(), Work::new());
    let placed = place_watched(&net, &work);
    submit_local(&net.leaf, &own);

    net.leaf.crash();
    record_shutdown(&net.leaf, false);
    net.boot_leaf();
    eventually("the task runs again", || work.runs() == 2);
    judged(&net.leaf);
    own.stays_running();
    work.stays_running();
    never_overlapped(&work);

    work.release();
    succeeded(&net.master, &placed);
    let ended = unconfirmed(&net.master, &placed);
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["reason"], "run_stopped");
    assert_eq!(ended[0]["cause"], "stopped");
    assert_eq!(ended[0]["device_id"], net.leaf_id.as_str());
    assert_eq!((work.runs(), own.runs()), (2, 1));
}

/// 꺼진 마스터에 종료 기록을 남긴다. 적는 것은 그때 기다리던 workflow다.
fn record_master_shutdown(host: &Restartable, resume: bool) {
    let text = std::fs::read(network_file(host, "inbox.json")).expect("inbox.json");
    let inbox: Value = serde_json::from_slice(&text).expect("json");
    let expected: serde_json::Map<String, Value> = inbox["expected"]
        .as_object()
        .expect("expected")
        .iter()
        .map(|(key, one)| (key.clone(), one["device_id"].clone()))
        .collect();
    assert_eq!(expected.len(), 1, "{inbox}");
    let record = json!({"resume": resume, "at_ms": 1, "entrusted": {}, "expected": expected});
    std::fs::write(network_file(host, "shutdown.json"), record.to_string()).expect("written");
}

#[test]
fn a_master_that_goes_on_keeps_the_run_of_the_leaf() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    record_master_shutdown(&net.master, true);
    boot(&mut net.master);
    start_runner(&net.master);
    tasty_utils::time::sleep(Duration::from_secs(8));
    work.stays_running();
    work.release();
    net.ran_once(&placed, &work);
}

/// 표지 없이 끈 마스터는 leaf에서 계속 돌던 앞 회차를 멈추고, 멈춘 것을 확인한 뒤에 새 회차를 맡긴다.
#[test]
fn a_master_that_does_not_go_on_stops_the_run_of_the_leaf_first() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    record_master_shutdown(&net.master, false);
    work.stays_running();
    boot(&mut net.master);
    start_runner(&net.master);
    eventually("the task runs again", || work.runs() == 2);
    work.stays_running();
    never_overlapped(&work);
    work.release();
    succeeded(&net.master, &placed);
    let ended = unconfirmed(&net.master, &placed);
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["reason"], "run_stopped");
    assert_eq!(work.runs(), 2);
}

/// 닿지 않는 leaf는 기다리지 않고 새 회차를 연다. 다시 닿으면 앞 실행에 멈추라고 알린다.
#[test]
fn a_run_out_of_reach_is_stopped_once_its_leaf_is_reached_again() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    net.master.crash();
    net.hub.crash();
    record_master_shutdown(&net.master, false);
    boot(&mut net.master);
    start_runner(&net.master);
    eventually("the attempt is given up", || {
        unconfirmed(&net.master, &placed).len() == 1
    });
    let ended = unconfirmed(&net.master, &placed);
    assert_eq!(ended[0]["reason"], "run_unconfirmed", "{ended:?}");
    assert_eq!(ended[0]["cause"], "stop_unconfirmed", "{ended:?}");
    work.stays_running();
    assert_eq!(work.runs(), 1);

    net.boot_hub();
    eventually("the task runs again", || work.runs() == 2);
    let pids = std::fs::read_to_string(work.0.path().join_local("pids")).expect("pids");
    let first: i32 = pids.lines().next().expect("a pid").parse().expect("a pid");
    // SAFETY: 신호 0은 프로세스가 있는지만 본다.
    eventually(
        "the first run stops",
        || unsafe { libc::kill(first, 0) } != 0,
    );
    work.stays_running();
    work.release();
    succeeded(&net.master, &placed);
    assert_eq!(unconfirmed(&net.master, &placed).len(), 1);
    assert_eq!(work.runs(), 2);
}

/// 종료 명령이 남긴 기록으로도 같다. leaf와 마스터를 차례로 껐다 켜, 표지가 있으면 이어서 하고 없으면 앞 실행을
/// 멈춘 뒤 새로 시작한다.
#[test]
fn the_shutdown_command_decides_whether_the_run_goes_on() {
    let mut net = Net::new();
    let work = Work::new();
    let placed = place_watched(&net, &work);
    let shut_down = |host: &mut Restartable, resume: bool| {
        host.call("network.shutdown", json!({"resume": resume}));
        assert!(host.exited().success());
    };
    shut_down(&mut net.leaf, true);
    net.boot_leaf();
    judged(&net.leaf);
    shut_down(&mut net.master, true);
    boot(&mut net.master);
    start_runner(&net.master);
    tasty_utils::time::sleep(Duration::from_secs(8));
    work.stays_running();
    assert_eq!(work.runs(), 1);
    assert_eq!(unconfirmed(&net.master, &placed), Vec::<Value>::new());

    shut_down(&mut net.leaf, false);
    work.stopped();
    net.boot_leaf();
    eventually("the task runs again", || work.runs() == 2);
    judged(&net.leaf);
    shut_down(&mut net.master, false);
    boot(&mut net.master);
    start_runner(&net.master);
    eventually("the task runs once more", || work.runs() == 3);
    never_overlapped(&work);
    work.release();
    succeeded(&net.master, &placed);
    let ended = unconfirmed(&net.master, &placed);
    assert_eq!(ended.len(), 2, "{ended:?}");
    assert!(ended.iter().all(|one| one["reason"] == "run_stopped"));
}
