//! 네트워크에서 벗은 노드가 맡은 workflow를 멈추고, 그 확인이 마스터까지 가는 길을 여러 노드로 돌려 본다.

use tasty_network_nodes::WorkflowNodes;
use tasty_network_nodes::results::{Progress, WorkflowReports, WorkflowResults};

use super::leave::{chain, eventually, fast, network, rejecting, state};
use super::membership::membership;
use super::placement::Programs;
use super::results::{entrust, left, received};
use super::*;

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
    let stopping = leaf.resume_stops().expect("read");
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
    block(net, id, crate::store::OUTBOX_FILE)
}

/// 노드의 네트워크 파일 하나를 저장할 수 없게 한다.
fn block(net: &Net, id: &str, file: &str) -> PathBuf {
    let file = lock(&net.homes)[id]
        .path()
        .join_local("network")
        .join_local(file);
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

/// 멈춰야 하는 것으로 적힌 때부터 해제를 보낼 때까지 취소를 막는다. 그래야 해제를 받은 leaf가 스스로 멈추고 알린다.
#[test]
fn an_excluded_leaf_is_released_before_its_run_may_be_cancelled() {
    let (_net, master, _hub, leaf) = entrusted();
    assert!(!master.is_leaving("l"));
    exclude(&master, &["l"]);
    let marked = crate::seam::hold(&master, "left_marked");
    std::thread::scope(|scope| {
        let configured = scope.spawn(|| configure(&master));
        marked.wait_reached();
        assert_eq!(progress(&master), WAITING);
        assert!(master.is_leaving("l") && !master.is_leaving("h"));
        assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));
        marked.release();
        let ended = configured.join().expect("configured");
        assert_eq!(ended["state"], "completed", "{ended}");
    });
    assert!(!master.is_leaving("l"));
    assert_eq!(stops(&leaf), ["k"]);
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
}

fn exclude(master: &NetworkNodes, ids: &[&str]) {
    master.apply(&NetworkSettings {
        exclude: ids.iter().map(|id| (*id).to_string()).collect(),
        ..master.settings()
    });
}

/// 해제는 하나씩 간다. 앞 머신의 답이 통지 기간보다 늦어도, 아직 해제를 보내지 않은 머신의 실행은 포기하지 않는다.
#[test]
fn a_leaf_that_waits_for_its_release_behind_a_slow_one_is_not_given_up() {
    let net = Net::new();
    let nodes = network(
        &net,
        &[
            ("m", NetworkRole::Master, &["a", "b"]),
            ("a", NetworkRole::Leaf, &[]),
            ("b", NetworkRole::Leaf, &[]),
        ],
    );
    let (master, a, b) = (&nodes[0], &nodes[1], &nodes[2]);
    Programs::install(&net);
    // 당기던 하위라야 흐름에서 빠진 뒤에도 더 당긴다.
    eventually("the master pulls the second leaf", || {
        let pulls = master.pulls();
        pulls.get("b").is_some_and(|pull| pull.status.is_some())
    });
    entrust(master, "b", "k");
    exclude(master, &["a", "b"]);
    let marked = crate::seam::hold(master, "left_marked");
    std::thread::scope(|scope| {
        let configured = scope.spawn(|| configure(master));
        marked.wait_reached();
        // 구성 요청은 끝났다. 이 뒤로 가는 해제만 늦다.
        net.swap("a", Peer::Slow(a.clone(), PAST_THE_NOTICE));
        net.swap("b", Peer::Slow(b.clone(), Duration::from_millis(500)));
        marked.release();
        let mut only_b_waits = false;
        while membership(b) != Value::Null {
            assert_eq!(progress(master), WAITING);
            only_b_waits |= master.is_leaving("b") && !master.is_leaving("a");
            tasty_utils::time::sleep(Duration::from_millis(10));
        }
        assert!(only_b_waits, "the first leaf is let go on its own");
        net.swap("b", Peer::Node(b.clone()));
        let ended = configured.join().expect("configured");
        assert_eq!(ended["state"], "completed", "{ended}");
    });
    assert!(!master.is_leaving("b"));
    assert_eq!(stops(b), ["k"]);
    b.run_stopped("k").expect("told");
    the_master_sees(master, &Progress::Stopped);
}

/// 그래프를 저장하는 사이에 맡긴 회차를 적지 못하면 구성은 실패로 답하지만, 저장한 그래프의 해제는 보낸다.
#[test]
fn a_release_that_was_saved_is_sent_even_when_a_later_mark_is_not() {
    let (net, master, _hub, leaf) = entrusted();
    exclude(&master, &["l"]);
    let marked = crate::seam::hold(&master, "left_marked");
    let blocked = std::thread::scope(|scope| {
        let configured = scope.spawn(|| configure(&master));
        marked.wait_reached();
        master.expect("l", "late").expect("expected");
        let blocked = block(&net, "m", crate::store::INBOX_FILE);
        marked.release();
        let ended = configured.join().expect("configured");
        assert_eq!(ended["state"], "failed", "{ended}");
        blocked
    });
    assert_eq!(membership(&leaf), Value::Null);
    assert_eq!(stops(&leaf), ["k"]);
    std::fs::remove_dir(&blocked).expect("cleared");
    leaf.run_stopped("k").expect("told");
    the_master_sees(&master, &Progress::Stopped);
}

/// 흐름에서 빠진 하위는 다른 길로 마스터에 답하고 있을 수 있다.
#[test]
fn a_node_that_is_out_of_the_flow_is_not_told_as_silent() {
    let net = Net::new();
    let (master, hub, _leaf) = chain(&net);
    net.swap("l", Peer::Down);
    eventually("the leaf is silent", || {
        hub.told_below().silent.contains("l")
    });
    net.relist("h", &[]);
    assert_eq!(configure(&master)["state"], "completed");
    eventually("the hub pulls it as one that left", || hub.has_lingering());
    assert!(hub.told_below().silent.is_empty());
}
