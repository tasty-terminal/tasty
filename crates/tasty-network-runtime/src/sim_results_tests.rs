//! 맡긴 workflow의 결과가 주기 통신으로 올라오는 길을 여러 노드로 돌려 본다. 꺼지는 때를 정해야 하는
//! 시험은 주기 통신 스레드 대신 [`Hop`]으로 한 칸씩 당긴다.

use tasty_network_nodes::placement::{Found, Submitted};
use tasty_network_nodes::results::{Progress, Report, WorkflowReports, WorkflowResults};
use tasty_network_nodes::{PULL_METHOD, PullResponse, WorkflowNodes};

use crate::store::{GRAPH_FILE, INBOX_FILE};

use super::leave::{chain, eventually, fast};
use super::membership::no_host;
use super::placement::Programs;
use super::*;

const SHORT: Duration = Duration::from_millis(50);
const LONG: Duration = Duration::from_secs(20);

pub(super) fn report(key: &str, state: &str) -> Report {
    let ended = state == "finished";
    let doc = json!({"state": "succeeded", "outputs": {"o": key}, "output_missing": []});
    Report {
        key: key.into(),
        state: state.into(),
        ended,
        jobs: ended
            .then(|| ("main".to_string(), doc))
            .into_iter()
            .collect(),
        too_large: None,
        slots: Default::default(),
    }
}

fn ended(key: &str) -> Progress {
    Progress::Ended(report(key, "finished"))
}

/// 노드의 목록에 남은 항목 수.
pub(super) fn left(node: &NetworkNodes) -> usize {
    node.pending().expect("pending")["items"]
        .as_array()
        .map_or(0, Vec::len)
}

/// 마스터의 받은 항목 목록 가운데 하나. `waiting`이나 `handled`다.
pub(super) fn received(master: &NetworkNodes, list: &str) -> Vec<Value> {
    master.pending().expect("pending")["received"][list]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// 결과를 다 쓴 `key`를 다시 기다린다. 그 뒤에 결과가 한 번 더 반영되면 여기에 보인다.
fn listen_again(master: &NetworkNodes, node: &str, key: &str) {
    master.done(key).expect("done");
    master.expect(node, key).expect("expected");
}

/// 마스터 → 허브 → leaf. 구성까지 마쳤고 주기 통신은 돌지 않는다.
pub(super) fn quiet() -> (Arc<Net>, NetworkNodes, NetworkNodes, NetworkNodes) {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["h"], fast());
    let hub = net.add_with("h", NetworkRole::Hub, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    Programs::install(&net);
    (net, master, hub, leaf)
}

pub(super) fn entrust(master: &NetworkNodes, node: &str, key: &str) {
    master.expect(node, key).expect("expected");
    let sent = master.submit(node, key, &json!({}));
    assert_eq!(sent, Ok(Submitted::Accepted));
}

/// `upper`가 `lower`를 한 번 당겨 답을 받는다. 아직 저장하지 않았다.
pub(super) struct Hop {
    response: PullResponse,
    below: &'static str,
}

impl Hop {
    pub(super) fn pull(upper: (&str, &NetworkNodes), lower: (&'static str, &NetworkNodes)) -> Self {
        Self::pull_in("m", upper, lower)
    }

    /// 마스터가 `master`인 네트워크에서 당긴다.
    pub(super) fn pull_in(
        master: &str,
        upper: (&str, &NetworkNodes),
        lower: (&'static str, &NetworkNodes),
    ) -> Self {
        let (below, node) = lower;
        let ack = if upper.0 == master {
            upper.1.with_inbox(|inbox| (inbox.cursor(below), false))
        } else {
            upper.1.with_outbox(|outbox| (outbox.cursor(below), false))
        };
        let params = json!({"master": master, "config_id": "c", "ack": ack.expect("cursor")});
        let answer = node
            .answer(upper.0, PULL_METHOD, params, &no_host)
            .expect("pulled");
        Self {
            response: serde_json::from_value(answer).expect("a pull answer"),
            below,
        }
    }

    /// 이번에 받은 것에 순번이 `seq`인 항목이 있는가.
    pub(super) fn carries(&self, seq: u64) -> bool {
        self.response.items.iter().any(|item| item.seq == seq)
    }

    pub(super) fn keep_at_the_hub(&self, hub: &NetworkNodes) {
        hub.with_outbox(|outbox| (outbox.take(self.below, &self.response), true))
            .expect("kept");
    }

    pub(super) fn keep_at_the_master(&self, master: &NetworkNodes) {
        master
            .with_inbox(|inbox| (inbox.take(self.below, &self.response), true))
            .expect("kept");
    }
}

#[test]
fn the_end_of_a_workflow_on_the_leaf_reaches_the_waiting_master_once() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    Programs::install(&net);
    entrust(&master, "l", "k");
    assert_eq!(master.wait("k", SHORT), Ok(Progress::Open(None)));
    // 허브는 넘기기만 해서 맡은 것이 없다.
    assert_eq!(hub.entrusted(), Ok(vec![]));
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));

    assert_eq!(
        leaf.report(report("k", "running"), &BTreeSet::new()),
        Ok(true)
    );
    eventually("the state arrives", || {
        master.progress("k") == Ok(Progress::Open(Some(report("k", "running"))))
    });
    let waiting = {
        let master = master.clone();
        std::thread::spawn(move || master.wait("k", LONG))
    };
    tasty_utils::time::sleep(SHORT);
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(waiting.join().expect("the waiting thread"), Ok(ended("k")));
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(false)
    );
    // 상태와 끝남이 한 번씩 반영됐고, 그 뒤로 더 반영되는 것이 없다.
    listen_again(&master, "l", "k");
    eventually("the lists are empty", || {
        left(&leaf) == 0 && left(&hub) == 0 && received(&master, "waiting").is_empty()
    });
    assert_eq!(master.wait("k", SHORT), Ok(Progress::Open(None)));

    master.done("k").expect("done");
    assert_eq!(master.wait("k", LONG), Ok(Progress::NotExpected));
}

#[test]
fn a_restart_between_the_store_and_the_ack_neither_loses_nor_doubles_the_result() {
    for down in ["l", "h", "m", "none"] {
        // 어느 저장과 확인 사이에 끄는가: leaf → 허브, 허브 → 마스터.
        for at in ["leaf to hub", "hub to master"] {
            let (net, mut master, mut hub, mut leaf) = quiet();
            entrust(&master, "l", "k");
            assert_eq!(
                leaf.report(report("k", "finished"), &BTreeSet::new()),
                Ok(true)
            );
            let mut restart = |here: &str| {
                if here == at && down != "none" {
                    let node = net.restart(down);
                    match down {
                        "l" => leaf = node,
                        "h" => hub = node,
                        _ => master = node,
                    }
                }
                (master.clone(), hub.clone(), leaf.clone())
            };

            let (master, hub, leaf) = {
                // 답을 받았지만 저장하기 전에 꺼진다. 받은 것은 사라진다.
                let (_, hub, leaf) = restart("");
                drop(Hop::pull(("h", &hub), ("l", &leaf)));
                assert_eq!(left(&leaf), 1);
                let (_, hub, leaf) = restart("leaf to hub");
                assert_eq!(left(&leaf), 1, "{down} at {at}");
                // 저장했지만 확인을 보내기 전에 꺼진다.
                Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
                assert_eq!((left(&leaf), left(&hub)), (1, 1));
                restart("leaf to hub")
            };
            assert_eq!((left(&leaf), left(&hub)), (1, 1), "{down} at {at}");
            // 다음 당기기가 확인을 싣고, leaf는 그때 지운다.
            Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
            assert_eq!((left(&leaf), left(&hub)), (0, 1), "{down} at {at}");

            drop(Hop::pull(("m", &master), ("h", &hub)));
            let (master, hub, _) = restart("hub to master");
            assert_eq!(left(&hub), 1, "{down} at {at}");
            Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
            let (master, hub, _) = restart("hub to master");
            assert_eq!(left(&hub), 1, "{down} at {at}");
            master.expect("l", "k").expect("expected again");
            master.handle_changes();
            assert_eq!(master.wait("k", LONG), Ok(ended("k")), "{down} at {at}");
            // 한 번 반영됐고, 남은 당기기에서 더 반영되는 것이 없다.
            listen_again(&master, "l", "k");
            Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
            assert_eq!(left(&hub), 0, "{down} at {at}");
            master.handle_changes();
            eventually("nothing waits", || received(&master, "waiting").is_empty());
            let again = master.progress("k");
            assert_eq!(again, Ok(Progress::Open(None)), "{down} at {at}");
        }
    }
}

#[test]
fn the_item_of_a_leaf_right_below_the_master_stays_until_the_master_has_it() {
    let net = Net::new();
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    assert_eq!(configure(&master)["state"], "completed");
    Programs::install(&net);
    entrust(&master, "l", "k");
    leaf.report(report("k", "finished"), &BTreeSet::new())
        .expect("kept");
    // 마스터가 오래 꺼져 있고 그사이에 leaf가 실행 기록을 지워도 항목은 남는다.
    drop(Hop::pull(("m", &master), ("l", &leaf)));
    let leaf = net.restart("l");
    assert_eq!(left(&leaf), 1);
    let master = net.restart("m");
    Hop::pull(("m", &master), ("l", &leaf)).keep_at_the_master(&master);
    assert_eq!(left(&leaf), 1);
    Hop::pull(("m", &master), ("l", &leaf)).keep_at_the_master(&master);
    assert_eq!(left(&leaf), 0);
    master.handle_changes();
    assert_eq!(master.wait("k", LONG), Ok(ended("k")));
    // 읽은 결과는 다시 시작한 뒤에도 남고, 다 썼다고 한 뒤에는 없다.
    let master = net.restart("m");
    assert_eq!(master.progress("k"), Ok(ended("k")));
    master.done("k").expect("done");
    let master = net.restart("m");
    assert_eq!(master.progress("k"), Ok(Progress::NotExpected));
}

#[test]
fn an_item_of_another_device_or_of_a_replaced_key_is_not_a_result() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    Programs::install(&net);
    // 허브에 맡겼다가 그만두고 leaf에 새 키로 맡긴다.
    entrust(&master, "h", "old");
    master.done("old").expect("done");
    entrust(&master, "l", "new");
    // 같은 키의 제출이 다른 노드에도 닿아 있다.
    assert_eq!(
        master.submit("h", "new", &json!({})),
        Ok(Submitted::Accepted)
    );
    assert_eq!(
        hub.report(report("old", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(
        hub.report(report("new", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    eventually("both items came up and were dropped", || {
        left(&hub) == 0 && received(&master, "waiting").is_empty()
    });
    assert_eq!(master.progress("old"), Ok(Progress::NotExpected));
    assert_eq!(master.progress("new"), Ok(Progress::Open(None)));
    leaf.report(report("new", "finished"), &BTreeSet::new())
        .expect("kept");
    assert_eq!(master.wait("new", LONG), Ok(ended("new")));
}

#[test]
fn only_what_came_through_the_network_and_was_taken_is_entrusted() {
    let (net, master, _hub, leaf) = quiet();
    // 이 머신에서 직접 낸 workflow다.
    assert_eq!(
        leaf.report(report("local", "finished"), &BTreeSet::new()),
        Ok(false)
    );
    assert_eq!(left(&leaf), 0);
    // 자리가 없어 받지 않은 것은 맡은 것이 아니다.
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| Ok(json!({"admission": "busy"}))));
    assert_eq!(master.submit("l", "k", &json!({})), Ok(Submitted::Busy));
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    // 오류는 접수됐는지 모르므로 남기고, 다시 시작한 뒤에도 남는다.
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| {
        Err(json!({"code": -32061, "message": "late"}))
    }));
    assert!(master.submit("l", "k", &json!({})).is_err());
    let leaf = net.restart("l");
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));
    assert_eq!(leaf.forget("k"), Ok(true));
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(false)
    );
}

#[test]
fn a_submission_in_progress_is_not_listed_but_its_end_is_already_kept() {
    let (net, master, _hub, leaf) = quiet();
    let seen = Arc::new(Mutex::new(None));
    let (node, told) = (leaf.clone(), Arc::clone(&seen));
    *lock(&net.program) = Some(Arc::new(move |_, _, _, _| {
        // 제출의 답이 나가기 전에 workflow가 끝난다.
        let listed = node.entrusted();
        *lock(&told) = Some((
            listed,
            node.report(report("k", "finished"), &BTreeSet::new()),
        ));
        Ok(json!({"run_id": "1"}))
    }));
    entrust(&master, "l", "k");
    assert_eq!(*lock(&seen), Some((Ok(vec![]), Ok(true))));
    assert_eq!(left(&leaf), 1);
    assert_eq!(leaf.entrusted(), Ok(vec![]));
}

#[test]
fn a_result_of_the_master_itself_is_heard_without_a_node_above() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    Programs::install(&net);
    entrust(&master, "m", "k");
    assert_eq!(master.find("m", "k"), Ok(Found::Here));
    assert_eq!(master.entrusted(), Ok(vec!["k".to_string()]));
    assert_eq!(
        master.report(report("k", "running"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(
        master.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(master.wait("k", LONG), Ok(ended("k")));
    assert_eq!(master.entrusted(), Ok(vec![]));
    assert_eq!(left(&master), 0);
}

#[test]
fn a_wait_ends_when_the_key_is_given_up() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    master.expect("l", "k").expect("expected");
    let waiting = {
        let master = master.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            (master.wait("k", LONG), started.elapsed())
        })
    };
    tasty_utils::time::sleep(SHORT);
    master.done("k").expect("done");
    let (result, took) = waiting.join().expect("the waiting thread");
    assert_eq!(result, Ok(Progress::NotExpected));
    assert!(took < LONG / 2, "{took:?}");
}

/// leaf → 허브 → `name`인 마스터로 두 번씩 당겨 올릴 수 있는 것을 모두 올리고 확인까지 마친다.
fn carry_up(name: &str, master: &NetworkNodes, hub: &NetworkNodes, leaf: &NetworkNodes) {
    for _ in 0..2 {
        Hop::pull_in(name, ("h", hub), ("l", leaf)).keep_at_the_hub(hub);
    }
    for _ in 0..2 {
        Hop::pull_in(name, (name, master), ("h", hub)).keep_at_the_master(master);
    }
    master.handle_changes();
}

/// 허브와 그 아래가 지금 네트워크를 벗고 `to`의 네트워크에 들어간다.
fn move_to(to: &NetworkNodes, hub: &NetworkNodes, leaf: &NetworkNodes) {
    hub.leave().expect("left");
    eventually("both are out of the network", || {
        [hub, leaf]
            .iter()
            .all(|node| matches!(node.read_membership(), Ok(None)))
    });
    assert_eq!(configure(to)["state"], "completed");
}

#[test]
fn a_result_left_on_a_moved_node_goes_only_to_the_master_that_entrusted_it() {
    for holder in ["l", "h"] {
        let net = Net::new();
        let first = net.add_with("m", NetworkRole::Master, &["h"], fast());
        let second = net.add_with("n", NetworkRole::Master, &["h"], fast());
        let hub = net.add_with("h", NetworkRole::Hub, &["l"], fast());
        let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
        assert_eq!(configure(&first)["state"], "completed");
        Programs::install(&net);
        entrust(&first, "l", "k");
        assert_eq!(
            leaf.report(report("k", "finished"), &BTreeSet::new()),
            Ok(true)
        );
        // 결과를 실어 보냈지만 위에서 저장하지 못한 채 옮긴다.
        if holder == "l" {
            drop(Hop::pull(("h", &hub), ("l", &leaf)));
        } else {
            for _ in 0..2 {
                Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
            }
            drop(Hop::pull(("m", &first), ("h", &hub)));
        }
        let kept = |hub: &NetworkNodes, leaf: &NetworkNodes| (left(leaf), left(hub));
        let where_it_is = if holder == "l" { (1, 0) } else { (0, 1) };
        assert_eq!(kept(&hub, &leaf), where_it_is, "{holder}");

        move_to(&second, &hub, &leaf);
        leaf.push_item("debug", json!({"n": 1})).expect("pushed");
        carry_up("n", &second, &hub, &leaf);
        eventually("the other item is handled", || {
            received(&second, "handled").len() == 1
        });
        assert_eq!(received(&second, "handled")[0]["kind"], "debug", "{holder}");
        assert_eq!(
            received(&second, "waiting"),
            Vec::<Value>::new(),
            "{holder}"
        );
        assert_eq!(kept(&hub, &leaf), where_it_is, "{holder}");

        let (hub, leaf) = (net.restart("h"), net.restart("l"));
        move_to(&first, &hub, &leaf);
        carry_up("m", &first, &hub, &leaf);
        assert_eq!(first.wait("k", LONG), Ok(ended("k")), "{holder}");
        assert_eq!(kept(&hub, &leaf), (0, 0), "{holder}");
    }
}

#[test]
fn the_end_of_a_workflow_on_the_master_counts_after_an_earlier_state_and_a_restart() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    Programs::install(&net);
    entrust(&master, "m", "k");
    assert_eq!(
        master.report(report("k", "running"), &BTreeSet::new()),
        Ok(true)
    );
    let running = Progress::Open(Some(report("k", "running")));
    assert_eq!(master.progress("k"), Ok(running));
    let master = net.restart("m");
    assert_eq!(
        master.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(master.wait("k", LONG), Ok(ended("k")));
}

#[test]
fn the_received_list_does_not_grow_with_the_results_it_handled() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    Programs::install(&net);
    let bytes_after = |keys: std::ops::Range<u32>| {
        for key in keys.map(|n| format!("k{n}")) {
            entrust(&master, "m", &key);
            assert_eq!(
                master.report(report(&key, "running"), &BTreeSet::new()),
                Ok(true)
            );
            assert_eq!(
                master.report(report(&key, "finished"), &BTreeSet::new()),
                Ok(true)
            );
            assert_eq!(master.wait(&key, LONG), Ok(ended(&key)));
            master.done(&key).expect("done");
        }
        let path = master.dir().expect("dir").join_local(INBOX_FILE);
        std::fs::metadata(path).expect("inbox.json").len()
    };
    // 마지막 순번의 자릿수가 같은 두 때를 견준다.
    let few = bytes_after(0..5);
    assert_eq!(bytes_after(5..45), few);
}

#[test]
fn a_result_behind_a_change_that_cannot_be_written_reaches_the_wait_once() {
    for down in [false, true] {
        let (net, master, hub, leaf) = quiet();
        entrust(&master, "l", "k");
        let graph = master.dir().expect("dir").join_local(GRAPH_FILE);
        let good = std::fs::read(&graph).expect("graph");
        std::fs::write(&graph, b"{ not a graph").expect("write");
        // 허브의 목록에서 하위의 변화가 결과보다 앞에 있다.
        let gone = crate::changes::Fact::departed_body("l", "c", &[]);
        hub.push_item("below_left", gone).expect("pushed");
        assert_eq!(
            leaf.report(report("k", "finished"), &BTreeSet::new()),
            Ok(true)
        );
        for _ in 0..2 {
            Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
        }
        assert_eq!(left(&hub), 2);
        let restart = |master: NetworkNodes| if down { net.restart("m") } else { master };

        // 저장하기 전에 꺼지면 받은 것이 없고, 저장한 뒤에 꺼지면 반영된 채로 남는다.
        drop(Hop::pull(("m", &master), ("h", &hub)));
        let master = restart(master);
        assert_eq!(master.progress("k"), Ok(Progress::Open(None)), "{down}");
        Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
        let master = restart(master);
        master.handle_changes();
        assert_eq!(master.wait("k", LONG), Ok(ended("k")), "{down}");
        let waiting = received(&master, "waiting");
        assert_eq!(waiting.len(), 1, "{down}: {waiting:?}");
        assert_eq!(waiting[0]["kind"], "below_left", "{down}");

        listen_again(&master, "l", "k");
        Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
        assert_eq!(left(&hub), 0, "{down}");
        assert_eq!(master.progress("k"), Ok(Progress::Open(None)), "{down}");
        // 막혔던 변화는 그래프를 읽을 수 있게 된 뒤에 처리된다.
        std::fs::write(&graph, good).expect("write");
        eventually("the change is handled", || {
            master.handle_changes();
            received(&master, "waiting").is_empty()
        });
        assert_eq!(received(&master, "handled")[0]["kind"], "below_left");
    }
}

#[test]
fn an_end_with_very_many_small_outputs_reaches_the_master_with_a_mark() {
    let (_net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    let outputs: serde_json::Map<String, Value> = (0..100_000)
        .map(|n| (format!("o{n:06}"), json!(n)))
        .collect();
    let mut large = report("k", "finished");
    large.jobs.insert(
        "main".into(),
        json!({"state": "succeeded", "outputs": outputs}),
    );
    let bytes = json!(large).to_string().len() as u64;
    assert_eq!(leaf.report(large, &BTreeSet::new()), Ok(true));
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    carry_up("m", &master, &hub, &leaf);
    let marked = Report {
        jobs: Default::default(),
        too_large: Some(bytes),
        ..report("k", "finished")
    };
    assert_eq!(master.wait("k", LONG), Ok(Progress::Ended(marked)));
}

/// 켠 뒤의 확인이 실행이 없다고 읽은 다음, 잊기 전에 같은 키의 제출이 접수됐다.
#[test]
fn a_key_submitted_again_during_the_check_after_a_start_is_not_forgotten() {
    let (net, master, _hub, leaf) = quiet();
    // 앞 프로그램은 키만 적고 접수하지 못한 채 꺼졌다.
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| {
        Err(json!({"code": -32061, "message": "late"}))
    }));
    master.expect("l", "k").expect("expected");
    assert!(master.submit("l", "k", &json!({})).is_err());
    let leaf = {
        drop(leaf);
        net.restart("l")
    };
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));

    Programs::install(&net);
    assert_eq!(master.submit("l", "k", &json!({})), Ok(Submitted::Accepted));
    assert_eq!(leaf.forget("k"), Ok(false));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(left(&leaf), 1);
}

/// 잊은 다음에 온 제출은 키를 다시 적는다. 확인을 마친 뒤에는 어느 키도 잊지 않는다.
#[test]
fn a_key_is_written_again_after_it_was_forgotten_and_kept_after_the_check() {
    let (net, master, _hub, leaf) = quiet();
    drop(leaf);
    let leaf = net.restart("l");
    for key in ["k", "other"] {
        leaf.with_outbox(|outbox| {
            outbox.entrusted.insert(key.into(), "m".into());
            ((), true)
        })
        .expect("written before the start");
    }
    assert_eq!(leaf.forget("k"), Ok(true));
    entrust(&master, "l", "k");
    leaf.checked();
    assert_eq!(leaf.forget("other"), Ok(false));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    // 자리가 없어 받지 않은 제출의 키는 확인을 마친 뒤에도 지운다.
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| Ok(json!({"admission": "busy"}))));
    assert_eq!(master.submit("l", "k2", &json!({})), Ok(Submitted::Busy));
    assert_eq!(leaf.entrusted(), Ok(vec!["other".to_string()]));
}

/// 답이 시한을 넘긴 제출의 키는 다시 낸 제출이 자리가 없다는 답을 받아도 남는다. 접수하지 않은 것을 아는 쪽이
/// 확인을 마친 뒤에도 지운다.
#[test]
fn the_key_of_a_submission_refused_too_late_is_removed_by_the_one_that_refused_it() {
    let (net, master, _hub, leaf) = quiet();
    leaf.checked();
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| {
        Err(json!({"code": -32061, "message": "late"}))
    }));
    assert!(master.submit("l", "k", &json!({})).is_err());
    *lock(&net.program) = Some(Arc::new(|_, _, _, _| Ok(json!({"admission": "busy"}))));
    assert_eq!(master.submit("l", "k", &json!({})), Ok(Submitted::Busy));
    assert_eq!(leaf.entrusted(), Ok(vec!["k".to_string()]));
    assert_eq!(leaf.not_taken("k", "r"), Ok(()));
    assert_eq!(leaf.entrusted(), Ok(vec![]));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(false)
    );
}

#[test]
fn a_result_is_on_the_way_until_the_master_lets_it_go() {
    let (_net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    entrust(&master, "l", "other");
    assert_eq!(master.on_the_way("l", "k"), Ok(false));
    leaf.report(report("k", "finished"), &BTreeSet::new())
        .expect("kept");
    assert_eq!(master.on_the_way("l", "k"), Ok(true));
    assert_eq!(master.on_the_way("l", "other"), Ok(false));

    // leaf에서는 지워졌고 허브에만 있다.
    for _ in 0..2 {
        Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    }
    assert_eq!((left(&leaf), left(&hub)), (0, 1));
    assert_eq!(master.on_the_way("l", "k"), Ok(true));

    // 허브에서도 지워졌고 마스터가 받았다.
    for _ in 0..2 {
        Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    }
    assert_eq!(left(&hub), 0);
    assert_eq!(master.on_the_way("l", "k"), Ok(true));
    master.done("k").expect("done");
    assert_eq!(master.on_the_way("l", "k"), Ok(false));
}

/// leaf에 물은 뒤 허브에 묻기 전에 항목이 허브에서 마스터로 올라가도 찾는다.
#[test]
fn a_result_that_moves_up_while_the_nodes_are_asked_is_found() {
    const ASKING: &str = "asking whether a node holds a result";
    let (_net, master, hub, leaf) = quiet();
    entrust(&master, "l", "k");
    leaf.report(report("k", "finished"), &BTreeSet::new())
        .expect("kept");
    for _ in 0..2 {
        Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    }
    let leaf_is_asked = crate::seam::hold(&master, ASKING);
    let asking = {
        let master = master.clone();
        std::thread::spawn(move || master.on_the_way("l", "k"))
    };
    leaf_is_asked.wait_reached();
    let hub_is_asked = crate::seam::hold(&master, ASKING);
    leaf_is_asked.release();
    hub_is_asked.wait_reached();
    for _ in 0..2 {
        Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    }
    assert_eq!((left(&leaf), left(&hub)), (0, 0));
    hub_is_asked.release();
    assert_eq!(asking.join().expect("the asking thread"), Ok(true));
}

#[test]
fn a_node_that_does_not_answer_leaves_the_question_open() {
    let (net, master, _hub, _leaf) = quiet();
    entrust(&master, "l", "k");
    net.swap("l", Peer::Down);
    assert!(master.on_the_way("l", "k").is_err());
    assert!(master.on_the_way("nobody", "k").is_err());
}

#[test]
fn what_the_master_keeps_for_itself_has_no_way_to_ask() {
    let net = Net::new();
    let master = net.add("m", NetworkRole::Master, &[]);
    Programs::install(&net);
    entrust(&master, "m", "k");
    assert_eq!(master.on_the_way("m", "k"), Ok(false));
    master
        .report(report("k", "finished"), &BTreeSet::new())
        .expect("kept");
    assert_eq!(master.on_the_way("m", "k"), Ok(true));
}
