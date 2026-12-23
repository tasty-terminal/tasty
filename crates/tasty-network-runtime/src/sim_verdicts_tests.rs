//! 다시 켜진 노드의 판정이 마스터까지 가고 확인이 내려오는 길을 여러 노드로 돌려 본다.

use tasty_network_nodes::StopCause;
use tasty_network_nodes::results::{Progress, WorkflowReports, WorkflowResults};
use tasty_network_nodes::verdicts::{Decision, Verdicts};

use super::leave::eventually;
use super::results::{Hop, entrust, left, quiet, report};
use super::shutdown::cancelled;
use super::*;
use crate::RunSeen;

fn verdicts(node: &NetworkNodes) -> Verdicts {
    node.with_outbox(|outbox| (outbox.verdicts.clone(), false))
        .expect("the list")
}

/// 실행이 모두 끝나지 않은 노드로 판정한다.
fn judge(node: &NetworkNodes) -> Vec<String> {
    node.judge_restart(&|_| Ok(RunSeen::Open)).expect("judged")
}

#[test]
fn a_node_without_a_record_goes_on_with_everything_and_forgets_after_the_confirmation() {
    let (net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    assert_eq!(judge(&leaf), Vec::<String>::new());
    let leaf = net.restart("l");
    // 다시 켜져도 같은 판정이다.
    judge(&leaf);
    assert_eq!(left(&leaf), 1);
    assert_eq!(verdicts(&leaf)["k"].decision, Decision::Resume);
    master.start_polling();
    hub.start_polling();
    eventually("the verdict is confirmed", || verdicts(&leaf).is_empty());
    assert_eq!(master.progress("k"), Ok(Progress::Open(None)));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    eventually("the result arrives", || {
        matches!(master.progress("k"), Ok(Progress::Ended(_)))
    });
}

#[test]
fn an_unmarked_shutdown_stops_the_run_and_tells_the_master_once_it_is_settled() {
    let (net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    leaf.record_shutdown(false).expect("recorded");
    let leaf = net.restart("l");
    assert_eq!(judge(&leaf), ["k"]);
    assert_eq!(leaf.shutdown_record(), Ok(None));
    // 멈추면서 생긴 끝은 판정 뒤에도 올라가지 않는다.
    assert_eq!(leaf.report(cancelled("k"), &BTreeSet::new()), Ok(false));
    // 정리를 확인하기 전에 한 번 더 꺼졌다. 갑자기 꺼진 것이 앞의 판정을 바꾸지 않는다.
    let leaf = net.restart("l");
    assert_eq!(judge(&leaf), ["k"]);
    // 앞 프로세스로 열린 채널이 남지 않게 다시 켠 뒤에 당긴다.
    master.start_polling();
    hub.start_polling();
    assert_eq!(left(&leaf), 0);
    assert_eq!(master.progress("k"), Ok(Progress::Open(None)));

    leaf.run_stopped("k").expect("told");
    eventually("the master hears", || {
        master.progress("k") == Ok(Progress::Stopped)
    });
    eventually("the verdict is confirmed", || verdicts(&leaf).is_empty());
}

#[test]
fn only_the_listed_runs_that_did_not_end_are_judged() {
    let (net, master, _hub, leaf) = quiet();
    for key in ["absent", "cancelled", "ended", "open"] {
        entrust(&master, "l", key);
    }
    leaf.record_shutdown(false).expect("recorded");
    let leaf = net.restart("l");
    entrust(&master, "l", "unlisted");
    let seen = |key: &str| {
        Ok(match key {
            "absent" => RunSeen::Absent,
            "cancelled" => RunSeen::Cancelled,
            "ended" => RunSeen::Ended,
            _ => RunSeen::Open,
        })
    };
    assert_eq!(
        leaf.judge_restart(&seen),
        Ok(vec!["cancelled".into(), "open".into()])
    );
    let still = ["absent", "ended", "unlisted"].map(str::to_string).to_vec();
    assert_eq!(leaf.entrusted(), Ok(still));
}

#[test]
fn runs_that_cannot_be_read_leave_the_record_for_the_next_try() {
    let (net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "k");
    leaf.record_shutdown(false).expect("recorded");
    let leaf = net.restart("l");
    let failed = leaf.judge_restart(&|_| Err("busy".into()));
    assert_eq!(failed.expect_err("not judged").reason, "runs_unreadable");
    // 판정하기 전에 다시 끄면 표지를 남겨도 앞의 종료가 멈춘 것은 이어서 할 수 없다.
    assert!(!leaf.record_shutdown(true).expect("recorded").resume);
    assert_eq!(judge(&leaf), ["k"]);
}

#[test]
fn a_verdict_the_hub_took_with_it_reaches_the_master_through_the_new_way() {
    let net = Net::new();
    let settings = super::leave::fast;
    let master = net.add_with("m", NetworkRole::Master, &["a"], settings());
    let a = net.add_with("a", NetworkRole::Hub, &["l"], settings());
    let b = net.add_with("b", NetworkRole::Hub, &["l"], settings());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], settings());
    super::placement::Programs::install(&net);
    assert_eq!(configure(&master)["state"], "completed");
    entrust(&master, "l", "k");
    leaf.record_shutdown(false).expect("recorded");
    assert_eq!(judge(&leaf), ["k"]);
    leaf.run_stopped("k").expect("told");
    let first = verdicts(&leaf)["k"].seq;
    // 앞 허브가 판정을 저장하고, 마스터에 올리기 전에 사라졌다.
    Hop::pull(("a", &a), ("l", &leaf)).keep_at_the_hub(&a);
    drop(Hop::pull(("a", &a), ("l", &leaf)));
    assert_eq!(left(&leaf), 0);
    net.swap("a", Peer::Down);

    lock(&net.lists).insert("m".into(), vec!["b".into()]);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(left(&leaf), 1);
    assert_eq!(verdicts(&leaf)["k"].seq, first);
    master.start_polling();
    b.start_polling();
    eventually("the master hears", || {
        master.progress("k") == Ok(Progress::Stopped)
    });
    eventually("the verdict is confirmed", || verdicts(&leaf).is_empty());
}

#[test]
fn a_node_that_leaves_stops_what_it_had_decided_to_go_on_with() {
    let (_net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "k");
    judge(&leaf);
    assert_eq!(verdicts(&leaf)["k"].decision, Decision::Resume);
    leaf.leave().expect("left");
    assert_eq!(verdicts(&leaf)["k"].decision, Decision::Restart);
    assert_eq!(left(&leaf), 0);
    assert_eq!(leaf.runs_to_stop(), ["k"]);
}

#[test]
fn the_master_judges_what_it_entrusted_to_itself() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    super::placement::Programs::install(&net);
    entrust(&master, "m", "k");
    // 이어서 하는 것은 알릴 곳이 없다.
    judge(&master);
    assert!(verdicts(&master).is_empty());
    master.record_shutdown(false).expect("recorded");
    assert_eq!(judge(&master), ["k"]);
    assert_eq!(master.progress("k"), Ok(Progress::Open(None)));
    master.run_stopped("k").expect("told");
    assert_eq!(master.progress("k"), Ok(Progress::Stopped));
    assert!(verdicts(&master).is_empty());
    master.done("k").expect("done");
    assert_eq!(master.progress("k"), Ok(Progress::NotExpected));
}

const STOPPING: Progress = Progress::Stopping { give_up: false };

#[test]
fn a_master_that_does_not_go_on_stops_what_it_waited_for_on_other_nodes() {
    let (net, master, hub, leaf) = quiet();
    let carry = |master: &NetworkNodes| {
        Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
        Hop::pull(("m", master), ("h", &hub)).keep_at_the_master(master);
    };
    for key in ["open", "over", "later"] {
        entrust(&master, "l", key);
    }
    master.record_shutdown(false).expect("recorded");
    let master = net.restart("m");
    // 종료 기록에 없는 회차는 그대로 기다린다.
    master.expect("l", "new").expect("expected");
    assert_eq!(
        leaf.report(report("over", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    carry(&master);
    assert_eq!(judge(&master), Vec::<String>::new());
    assert_eq!(master.shutdown_record(), Ok(None));
    assert_eq!(master.progress("open"), Ok(STOPPING));
    assert_eq!(master.progress("new"), Ok(Progress::Open(None)));
    assert!(matches!(master.progress("over"), Ok(Progress::Ended(_))));

    // 다시 꺼졌다 켜져도 남는다. 멈추면서 생긴 끝은 결과가 아니다.
    let master = net.restart("m");
    judge(&master);
    assert_eq!(master.progress("open"), Ok(STOPPING));
    assert_eq!(leaf.report(cancelled("open"), &BTreeSet::new()), Ok(true));
    carry(&master);
    assert_eq!(master.progress("open"), Ok(STOPPING));
    master.confirm_stop("l", "open").expect("confirmed");
    assert_eq!(master.progress("open"), Ok(Progress::Stopped));
    assert_eq!(master.progress("later"), Ok(STOPPING));
}

#[test]
fn a_master_that_goes_on_or_was_cut_off_keeps_waiting() {
    for marked in [true, false] {
        let (net, master, _hub, _leaf) = quiet();
        entrust(&master, "l", "k");
        if marked {
            master.record_shutdown(true).expect("recorded");
        }
        let master = net.restart("m");
        judge(&master);
        assert_eq!(master.progress("k"), Ok(Progress::Open(None)));
        assert_eq!(master.shutdown_record(), Ok(None));
    }
}

#[test]
fn a_restarted_master_does_not_wait_for_a_node_that_does_not_answer() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    master.record_shutdown(false).expect("recorded");
    net.swap("h", Peer::Down);
    let master = net.restart("m");
    judge(&master);
    assert_eq!(master.progress("k"), Ok(STOPPING));
    master.start_polling();
    eventually("the master gives up", || {
        master.progress("k") == Ok(Progress::Stopping { give_up: true })
    });
    master.done("k").expect("done");
    let left = ("l".to_string(), "k".to_string());
    assert_eq!(master.stops_left(), Ok(vec![left]));
}

/// 함께 맡긴 task 하나의 결과를 모르면 그 회차만 멈춘다. 까닭은 다시 켜져도 남고, 멈춘 뒤에도 읽는다. 이 머신이
/// 맡은 것은 언제나 닿으므로 확인을 포기하지 않는다.
#[test]
fn a_run_whose_outcome_is_not_known_is_stopped_and_keeps_the_reason() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    entrust(&master, "l", "other");
    master.expect("m", "own").expect("expected");
    assert_eq!(master.stop_cause("k"), Ok(None));
    let lost = StopCause::ResultLost;
    master.must_stop("k", lost).expect("written");
    // 먼저 적은 까닭이 남는다.
    let unknown = StopCause::StartUnknown;
    master.must_stop("k", unknown).expect("written");
    master.must_stop("own", unknown).expect("written");
    let master = net.restart("m");
    judge(&master);
    assert_eq!(master.progress("k"), Ok(STOPPING));
    assert_eq!(master.progress("own"), Ok(STOPPING));
    assert_eq!(master.progress("other"), Ok(Progress::Open(None)));
    assert_eq!(master.stop_cause("own"), Ok(Some(unknown)));
    assert_eq!(master.stop_cause("other"), Ok(None));
    master.confirm_stop("l", "k").expect("confirmed");
    assert_eq!(master.progress("k"), Ok(Progress::Stopped));
    assert_eq!(master.stop_cause("k"), Ok(Some(lost)));
    master.done("k").expect("done");
    assert_eq!(master.stop_cause("k"), Ok(None));
}

/// 앞 종료를 판정하는 사이에 다시 끄면, 새로 남긴 기록은 다음에 켜질 때 판정한다.
#[test]
fn a_shutdown_recorded_while_the_last_one_is_judged_is_kept() {
    let (net, master, _hub, leaf) = quiet();
    entrust(&master, "l", "k");
    leaf.record_shutdown(true).expect("recorded");
    let leaf = net.restart("l");
    let judged = leaf.judge_restart(&|_| {
        leaf.record_shutdown(false).expect("recorded again");
        Ok(RunSeen::Open)
    });
    assert_eq!(judged, Ok(Vec::new()));
    let kept = leaf.shutdown_record().expect("readable").expect("a record");
    assert!(!kept.resume);
    let leaf = net.restart("l");
    assert_eq!(judge(&leaf), ["k"]);
    assert_eq!(leaf.shutdown_record(), Ok(None));
}

#[test]
fn an_unreadable_run_does_not_hold_back_the_others() {
    let (net, master, _hub, leaf) = quiet();
    for key in ["broken", "open"] {
        entrust(&master, "l", key);
    }
    let seen = |key: &str| {
        Ok(match key {
            "broken" => RunSeen::Unreadable,
            _ => RunSeen::Open,
        })
    };
    // 이어서 하면 정할 것이 없고 맡은 것으로 남는다.
    assert_eq!(leaf.judge_restart(&seen), Ok(Vec::new()));
    assert!(!verdicts(&leaf).contains_key("broken"));
    leaf.record_shutdown(false).expect("recorded");
    let leaf = net.restart("l");
    let stopping = leaf.judge_restart(&seen);
    assert_eq!(stopping, Ok(vec!["broken".into(), "open".into()]));
    leaf.run_unknown("broken").expect("told");
    assert_eq!(leaf.runs_to_stop(), ["open"]);
}

/// 기기 키를 쓰지 못하는 머신.
struct NoKey(PathBuf);

impl Host for NoKey {
    fn device_id(&self) -> Result<String, String> {
        Err("the device key is broken".into())
    }

    fn data_home(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }

    fn version(&self) -> String {
        "1.0.0".into()
    }

    fn call(
        &self,
        _: &str,
        _: Value,
        _: Option<&str>,
        _: Duration,
    ) -> Result<Value, crate::HostError> {
        Err(crate::HostError::NoAnswer("no requests here".into()))
    }
}

#[test]
fn a_machine_without_a_device_key_has_nothing_to_judge_unless_it_took_work() {
    let home = tempfile::tempdir().expect("home");
    let start = || {
        let below = SimBelow {
            net: Net::new(),
            me: "x".into(),
        };
        NetworkNodes::new(NoKey(home.path().to_path_buf()), Arc::new(below))
    };
    let judged = start().judge_restart(&|_| Ok(RunSeen::Open));
    assert_eq!(judged, Ok(Vec::new()));

    let dir = home.path().join_local("network");
    std::fs::create_dir_all(&dir).expect("the network folder");
    let outbox = json!({ "entrusted": { "k": "m" } });
    std::fs::write(dir.join_local("outbox.json"), outbox.to_string()).expect("written");
    let judged = start().judge_restart(&|_| Ok(RunSeen::Open));
    assert_eq!(judged.expect_err("not judged").reason, "no_device_key");
}
