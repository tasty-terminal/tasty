//! 네트워크에서 벗은 노드가 맡은 workflow를 멈추고, 그 확인이 마스터까지 가는 길을 여러 노드로 돌려 본다.

use tasty_network_nodes::WorkflowNodes;
use tasty_network_nodes::results::{Progress, WorkflowReports, WorkflowResults};

use super::leave::{chain, eventually, fast, rejecting, state};
use super::membership::membership;
use super::placement::Programs;
use super::results::{entrust, left, received};
use super::*;
use crate::RunSeen;

/// 통지 기간([`fast`])보다 넉넉히 긴 시간.
const PAST_THE_NOTICE: Duration = Duration::from_millis(2500);

const WAITING: Progress = Progress::Stopping { give_up: false };
const GIVEN_UP: Progress = Progress::Stopping { give_up: true };

/// 마스터 → 허브 → leaf 로 주기 통신이 돌고, leaf가 `k`를 맡았다.
fn entrusted() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    Programs::install(&net);
    entrust(&master, "l", "k");
    (net, master, hub, leaf)
}

fn stops(node: &NetworkNodes) -> Vec<String> {
    node.wait_for_runs_to_stop(Duration::from_secs(20))
}

fn verdicts(node: &NetworkNodes) -> usize {
    node.with_outbox(|outbox| (outbox.verdicts.len(), false))
        .expect("the list")
}

fn progress(master: &NetworkNodes) -> Progress {
    master.progress("k").expect("progress")
}

fn the_master_sees(master: &NetworkNodes, wanted: &Progress) {
    eventually(&format!("the master sees {wanted:?}"), || {
        progress(master) == *wanted
    });
}

#[test]
fn a_leaf_that_leaves_answers_until_its_runs_have_stopped_and_the_master_waits() {
    let (_net, master, _hub, leaf) = entrusted();
    leaf.leave().expect("left");
    assert_eq!(stops(&leaf), ["k"]);
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    the_master_sees(&master, &WAITING);
    // 통지 기간이 지나도 멈추는 동안에는 까닭을 계속 알리고, 마스터는 기다린다.
    tasty_utils::time::sleep(PAST_THE_NOTICE);
    assert_eq!(state(&master, "l"), "left");
    assert_eq!(progress(&master), WAITING);
    assert_eq!(stops(&leaf), ["k"]);

    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    // 기간이 끝나면 노드는 그 네트워크의 것을 남기지 않는다.
    eventually("the leaf forgets", || verdicts(&leaf) == 0);
    assert_eq!(left(&leaf), 0);
    assert_eq!(leaf.runs_to_stop(), Vec::<String>::new());
}

#[test]
fn a_leaf_that_rejects_its_master_stops_what_that_master_entrusted() {
    let (_net, master, _hub, leaf) = entrusted();
    leaf.apply(&rejecting("m", &leaf.settings()));
    assert_eq!(stops(&leaf), ["k"]);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
}

#[test]
fn a_hub_that_leaves_passes_on_the_stops_of_the_nodes_below_it() {
    let (_net, master, hub, leaf) = entrusted();
    hub.leave().expect("left");
    assert_eq!(stops(&leaf), ["k"]);
    assert_eq!(membership(&leaf), Value::Null);
    the_master_sees(&master, &WAITING);
    tasty_utils::time::sleep(PAST_THE_NOTICE);
    assert_eq!(progress(&master), WAITING);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    eventually("the leaf forgets", || verdicts(&leaf) == 0);
}

#[test]
fn a_leaf_the_release_did_not_reach_is_not_taken_as_stopped() {
    let (net, master, hub, leaf) = entrusted();
    net.swap("l", Peer::Down);
    hub.leave().expect("left");
    // 해제가 닿지 않은 leaf는 맡은 것을 계속 돌린다. 마스터는 기간이 지나면 확인 없이 놓을 수 있지만 멈췄다고
    // 보지 않는다.
    the_master_sees(&master, &GIVEN_UP);
    assert_eq!(leaf.runs_to_stop(), Vec::<String>::new());
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));

    // 확인 없이 놓은 것은 멈추라고 계속 알릴 것에 남는다.
    master.done("k").expect("done");
    let pair = ("l".to_string(), "k".to_string());
    assert_eq!(master.stops_left(), Ok(vec![pair]));
    master.confirm_stop("l", "k").expect("confirmed");
    assert_eq!(master.stops_left(), Ok(vec![]));
}

#[test]
fn a_leaf_that_joined_another_network_still_tells_the_old_one() {
    let (net, master, _hub, leaf) = entrusted();
    leaf.leave().expect("left");
    assert_eq!(stops(&leaf), ["k"]);
    let other = net.add_with("o", NetworkRole::Master, &["l"], fast());
    other.start_polling();
    assert_eq!(configure(&other)["state"], "completed");
    assert_eq!(membership(&leaf)["master"], "o");
    assert_eq!(stops(&leaf), ["k"]);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    eventually("the leaf forgets", || verdicts(&leaf) == 0);
    assert_eq!(left(&leaf), 0);
    // 새 마스터에게는 올리지 않았다.
    assert_eq!(received(&other, "handled"), Vec::<Value>::new());
    assert_eq!(received(&other, "waiting"), Vec::<Value>::new());
    assert_eq!(membership(&leaf)["master"], "o");
}

#[test]
fn a_leaf_that_joins_the_same_network_again_tells_it_as_a_member() {
    let (_net, master, _hub, leaf) = entrusted();
    leaf.leave().expect("left");
    assert_eq!(stops(&leaf), ["k"]);
    the_master_sees(&master, &WAITING);
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(membership(&leaf)["master"], "m");
    assert_eq!(progress(&master), WAITING);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    eventually("the verdict is confirmed", || verdicts(&leaf) == 0);
}

#[test]
fn a_node_that_was_off_while_it_left_finishes_the_stop_after_it_starts() {
    let (net, master, _hub, leaf) = entrusted();
    leaf.leave().expect("left");
    assert_eq!(stops(&leaf), ["k"]);
    the_master_sees(&master, &WAITING);
    let leaf = net.restart("l");
    let stopping = leaf.judge_restart(&|_| Ok(RunSeen::Open)).expect("judged");
    assert_eq!(stopping, ["k"]);
    leaf.start_polling();
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    eventually("the leaf forgets", || verdicts(&leaf) == 0);
}

#[test]
fn a_leave_while_a_submission_is_taken_stops_it_once_it_is_in() {
    let (net, master, _hub, leaf) = entrusted();
    let program = lock(&net.program).clone().expect("a program");
    let leaving = leaf.clone();
    *lock(&net.program) = Some(Arc::new(move |node, method, params, key| {
        if method == "agent.workflow_submit" && key == Some("late") {
            leaving.leave().map_err(|refusal| refusal.error())?;
            // 처리가 끝나지 않은 제출은 아직 멈출 수 없다.
            assert_eq!(leaving.runs_to_stop(), ["k"]);
        }
        program(node, method, params, key)
    }));
    master.expect("l", "late").expect("expected");
    drop(master.submit("l", "late", &json!({})));
    assert_eq!(leaf.runs_to_stop(), ["k", "late"]);
}

/// "위로 올릴 목록"을 저장할 수 없게 한다. 돌려준 폴더를 지우면 다시 저장된다.
fn block_the_list(net: &Net, id: &str) -> PathBuf {
    let file = lock(&net.homes)[id]
        .path()
        .join_local("network")
        .join_local(crate::store::OUTBOX_FILE);
    std::fs::remove_file(&file).expect("the list");
    std::fs::create_dir(&file).expect("a folder in the way");
    file
}

#[test]
fn a_leave_that_could_not_be_saved_stops_the_runs_once_it_can() {
    let (net, master, _hub, leaf) = entrusted();
    let blocked = block_the_list(&net, "l");
    leaf.leave().expect("left");
    assert_eq!(leaf.runs_to_stop(), Vec::<String>::new());
    // 옮겨 적을 때까지는 멈추는 중이라고 답하므로 마스터가 놓지 않는다.
    the_master_sees(&master, &WAITING);
    tasty_utils::time::sleep(PAST_THE_NOTICE);
    assert_eq!(state(&master, "l"), "left");
    assert_eq!(progress(&master), WAITING);

    std::fs::remove_dir(&blocked).expect("cleared");
    assert_eq!(stops(&leaf), ["k"]);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
    eventually("the leaf forgets", || verdicts(&leaf) == 0);
}

#[test]
fn what_is_taken_after_joining_again_is_not_stopped_with_what_was_left() {
    let (net, master, _hub, leaf) = super::results::quiet();
    entrust(&master, "l", "old");
    let blocked = block_the_list(&net, "l");
    leaf.leave().expect("left");
    std::fs::remove_dir(&blocked).expect("cleared");
    assert_eq!(configure(&master)["state"], "completed");
    entrust(&master, "l", "new");
    assert_eq!(leaf.runs_to_stop(), ["old"]);
    assert_eq!(leaf.entrusted(), Ok(vec!["new".to_string()]));
}

/// 흐름에서 빠진 하위는 다른 길로 마스터에 답하고 있을 수 있다.
#[test]
fn a_node_that_is_out_of_the_flow_is_not_told_as_silent() {
    let net = Net::new();
    let (master, hub, _leaf) = chain(&net);
    net.swap("l", Peer::Down);
    eventually("the leaf is silent", || hub.told_below().1 == ["l"]);
    net.relist("h", &[]);
    assert_eq!(configure(&master)["state"], "completed");
    eventually("the hub pulls it as one that left", || hub.has_lingering());
    assert_eq!(hub.told_below().1, Vec::<String>::new());
}
