//! 다시 켜진 노드가 맡은 것을 이어 가는지, 벗은 네트워크의 것을 마저 멈추는지, 그 판정이 마스터까지 가고 확인이
//! 내려오는지를 여러 노드로 돌려 본다.

use tasty_network_nodes::StopCause;
use tasty_network_nodes::results::{Progress, WorkflowReports, WorkflowResults};
use tasty_network_nodes::verdicts::Verdicts;

use super::leave::{eventually, rejecting};
use super::results::{Hop, entrust, left, quiet, report};
use super::*;

const STOPPING: Progress = Progress::Stopping { give_up: false };

fn verdicts(node: &NetworkNodes) -> Verdicts {
    node.with_outbox(|outbox| (outbox.verdicts.clone(), false))
        .expect("the list")
}

fn nothing_to_stop(node: &NetworkNodes) {
    assert_eq!(node.resume_stops(), Ok(Vec::new()));
}

/// 어떻게 꺼졌든 벗지 않았으면 맡은 것으로 남고, 마스터에 따로 알릴 것이 없다.
#[test]
fn a_node_that_starts_again_goes_on_with_what_it_took() {
    let (net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    nothing_to_stop(&leaf);
    let leaf = net.restart("l");
    nothing_to_stop(&leaf);
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));
    assert_eq!((left(&leaf), verdicts(&leaf).len()), (0, 0));
    master.start_polling();
    hub.start_polling();
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    eventually("the result arrives", || {
        matches!(master.progress("k"), Ok(Progress::Ended(_)))
    });
}

#[test]
fn a_master_that_starts_again_keeps_waiting() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    entrust(&master, "m", "own");
    let master = net.restart("m");
    nothing_to_stop(&master);
    assert_eq!(master.progress("k"), Ok(Progress::Open(None)));
    assert_eq!(master.progress("own"), Ok(Progress::Open(None)));
    assert_eq!(master.entrusted(), Ok(vec!["own".to_string()]));
}

/// 소속을 지운 직후, 맡은 것을 멈출 것으로 옮겨 적기 전에 꺼졌다.
#[test]
fn a_node_that_went_off_right_after_it_lost_its_membership_stops_what_it_took() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    let own = lock(&net.homes)["l"].path().join_local("network");
    std::fs::remove_file(own.join_local(crate::store::MEMBERSHIP_FILE)).expect("removed");
    let leaf = net.restart("l");
    assert_eq!(leaf.resume_stops(), Ok(vec!["k".to_string()]));
}

/// 거부한 마스터의 소속은 따로 띄운 스레드가 벗는다. 거부를 저장한 뒤 벗기 전에 꺼졌으면 소속 정보가 남아 있다.
#[test]
fn a_node_that_went_off_right_after_it_rejected_its_master_stops_what_it_took() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    let leaf = net.restart("l");
    // 벗는 스레드가 아직 돌지 않은 때를 보려고 설정만 바꾼다.
    let settings = rejecting("m", &leaf.settings());
    leaf.set_settings_only(settings.clone());
    assert_eq!(leaf.resume_stops(), Ok(vec!["k".to_string()]));
    assert_eq!(leaf.entrusted(), Ok(Vec::new()));
    assert!(leaf.departed_from("m"));
    // 뒤늦게 벗어도 멈추는 중인 것은 그대로다.
    leaf.apply(&settings);
    eventually("the membership is gone", || {
        super::membership::membership(&leaf) == Value::Null
    });
    assert_eq!(leaf.runs_to_stop(), ["k"]);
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
    // 벗었다가 멈추기 전에 같은 네트워크에 다시 들어갔다.
    leaf.leave().expect("left");
    assert_eq!(leaf.runs_to_stop(), ["k"]);
    assert_eq!(configure(&master)["state"], "completed");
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

/// 멈췄는지 알 수 없는 실행 하나가 나머지를 막지 않는다.
#[test]
fn a_run_that_cannot_be_confirmed_does_not_hold_back_the_others() {
    let (_net, master, _hub, leaf) = quiet();
    for key in ["broken", "open"] {
        entrust(&master, "l", key);
    }
    leaf.leave().expect("left");
    assert_eq!(leaf.runs_to_stop(), ["broken", "open"]);
    leaf.run_unknown("broken").expect("told");
    assert_eq!(leaf.runs_to_stop(), ["open"]);
}

#[test]
fn a_master_does_not_wait_for_the_stop_on_a_node_that_does_not_answer() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    master
        .must_stop("k", StopCause::ResultLost)
        .expect("written");
    net.swap("h", Peer::Down);
    let master = net.restart("m");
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
fn a_machine_without_a_device_key_has_nothing_to_stop_unless_it_took_work() {
    let home = tempfile::tempdir().expect("home");
    let start = || {
        let below = SimBelow {
            net: Net::new(),
            me: "x".into(),
        };
        NetworkNodes::new(NoKey(home.path().to_path_buf()), Arc::new(below))
    };
    let left = start().resume_stops();
    assert_eq!(left, Ok(Vec::new()));

    let dir = home.path().join_local("network");
    std::fs::create_dir_all(&dir).expect("the network folder");
    let outbox = json!({ "entrusted": { "k": "m" } });
    std::fs::write(dir.join_local("outbox.json"), outbox.to_string()).expect("written");
    let left = start().resume_stops();
    assert_eq!(left.expect_err("not read").reason, "no_device_key");
}
