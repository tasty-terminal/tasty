//! 넘긴 제출의 뒷일(질의, 로컬 실행, 로컬 실행의 기록)을 여러 노드로 돌려 본다.

use tasty_network_nodes::handed::{LocalRunRecord, RunRecords};
use tasty_network_nodes::results::WorkflowReports;
use tasty_network_nodes::submit::{HandError, Submission, Submissions, Verdict};

use crate::store::ANSWERS_DIR;

use super::leave::{chain, eventually, fast};
use super::placement::Programs;
use super::results::{Hop, left, quiet, received, report};
use super::*;

fn submission(key: &str) -> Submission {
    Submission {
        key: key.into(),
        workflow: json!({"name": "build", "jobs": []}),
        inputs: json!({"n": 1}),
    }
}

fn hand_over(node: &NetworkNodes, key: &str) -> u64 {
    node.hand_over(submission(key)).expect("handed over").seq
}

fn refused(answer: Result<Value, crate::Refusal>) -> &'static str {
    answer.expect_err("a refusal").reason
}

/// 넘긴 제출 `seq`의 모습. 묻지 않고 목록에서 읽는다.
fn shown(node: &NetworkNodes, seq: u64) -> Value {
    let all = node.handed_over().expect("the list");
    let items = all["items"].as_array().expect("items").iter();
    let mut found = items.filter(|item| item["seq"] == seq);
    found.next().expect("the item").clone()
}

/// 노드의 실행 기록을 흉내 낸다. 만든 로컬 실행의 id는 `local-1`이다.
#[derive(Default)]
struct Records {
    /// 실행을 만들어 달라고 받은 요청 키.
    started: Mutex<Vec<String>>,
    /// 실행을 만들지 않고 하는 답.
    start_answer: Mutex<Option<Result<Verdict, String>>>,
    kept: Mutex<Vec<(String, LocalRunRecord)>>,
    busy: Mutex<bool>,
}

impl Records {
    fn at(node: &NetworkNodes) -> Arc<Self> {
        let records = Arc::new(Self::default());
        node.set_run_records(records.clone());
        records
    }

    fn started(&self) -> Vec<String> {
        lock(&self.started).clone()
    }
}

impl RunRecords for Records {
    fn start(&self, submission: &Submission) -> Result<Verdict, String> {
        if let Some(answer) = lock(&self.start_answer).clone() {
            return answer;
        }
        lock(&self.started).push(submission.key.clone());
        Ok(Verdict::RunId("local-1".into()))
    }

    fn keep(&self, ran_on: &str, record: &LocalRunRecord) -> Result<Verdict, String> {
        if *lock(&self.busy) {
            return Err("the store is busy".into());
        }
        let mut kept = lock(&self.kept);
        let same =
            |(_, one): &(String, LocalRunRecord)| one.submission.key == record.submission.key;
        if !kept.iter().any(same) {
            kept.push((ran_on.to_string(), record.clone()));
        }
        Ok(Verdict::RunId("moved".into()))
    }
}

#[test]
fn a_question_goes_up_two_hops_and_the_answer_comes_back() {
    let net = Net::new();
    let (master, _hub, leaf) = chain(&net);
    Programs::install(&net);
    let seq = hand_over(&leaf, "k");
    eventually("the master took the submission", || {
        received(&master, "handled").len() == 1 && shown(&leaf, seq)["state"] == "taken"
    });
    assert_eq!(shown(&leaf, seq)["question"], Value::Null);

    let asked = leaf.ask_handed_over(seq).expect("asked");
    let question = &asked["question"];
    let took = |name: &str| question[name].as_u64().expect("a time");
    // 두 칸을 올라갔다 내려온다.
    assert_eq!(took("expected_at_ms") - took("asked_at_ms"), 400);
    eventually("the answer arrives", || {
        shown(&leaf, seq)["answer"]["state"] == "running"
    });
    let answer = leaf.ask_handed_over(seq).expect("shown")["answer"].clone();
    assert_eq!(answer["run_id"], "m-1");
    assert_eq!(answer["jobs"], json!({"task": {"state": null}}));
    // 질의는 처리한 항목으로 남지 않는다.
    assert_eq!(received(&master, "handled").len(), 1);
}

#[test]
fn an_answer_the_hub_took_reaches_the_leaf_after_the_hub_restarts() {
    let (net, master, hub, leaf) = quiet();
    let seq = hand_over(&leaf, "k");
    hub.start_polling();
    eventually("the hub took the submission", || left(&leaf) == 0);
    leaf.ask_handed_over(seq).expect("asked");
    eventually("the hub took the question", || {
        let taken = hub.with_outbox(|outbox| (outbox.replies.routes.contains_key("l"), false));
        taken.expect("the list")
    });
    let hub = net.restart("h");
    master.start_polling();
    let held = |hub: &NetworkNodes| {
        hub.with_outbox(|outbox| (outbox.replies.down.len(), false))
            .expect("the list")
    };
    eventually("the hub holds the answer", || held(&hub) == 1);
    assert_eq!(shown(&leaf, seq)["answer"], Value::Null);

    let hub = net.restart("h");
    assert_eq!(held(&hub), 1);
    hub.start_polling();
    eventually("the leaf hears", || {
        shown(&leaf, seq)["answer"]["state"] == "running"
    });
    // 답은 다시 시작한 뒤에도 남는다.
    let leaf = net.restart("l");
    let answer = leaf.ask_handed_over(seq).expect("shown")["answer"].clone();
    assert_eq!(answer["run_id"], "m-1");
}

#[test]
fn a_submission_kept_outside_a_network_runs_here_and_never_goes_up() {
    let net = Net::new();
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    let records = Records::at(&leaf);
    let seq = hand_over(&leaf, "k");
    let run = leaf.run_here(None, seq).expect("a local run");
    assert_eq!(
        (&run["state"], &run["local"]["run_id"]),
        (&json!("local"), &json!("local-1"))
    );
    assert_eq!(left(&leaf), 0);
    let taken = leaf.local_run("k").expect("the list").expect("a local run");
    assert_eq!(taken.run_id.as_deref(), Some("local-1"));
    assert_eq!(Submissions::entrusted(&leaf, "k"), Ok(false));
    // 가르는 사이에 바뀐 제출은 담지 않는다.
    let again = leaf.hand_over(submission("k"));
    assert!(matches!(again, Err(HandError::Unavailable(_))), "{again:?}");
    assert_eq!(left(&leaf), 0);
    // 다시 해도 실행은 하나다.
    leaf.run_here(Some("l"), seq).expect("the same run");
    assert_eq!(records.started(), ["k"]);

    let leaf = net.restart("l");
    let master = net.add_with("m", NetworkRole::Master, &["l"], fast());
    assert_eq!(configure(&master)["state"], "completed");
    assert_eq!(WorkflowReports::entrusted(&leaf), Ok(vec!["k".to_string()]));
    let running = |leaf: &NetworkNodes| {
        let hop = Hop::pull(("m", &master), ("l", leaf));
        hop.keep_at_the_master(&master);
        leaf.pending().expect("pending")["items"].clone()
    };
    assert_eq!(running(&leaf), json!([]));
    assert_eq!(
        leaf.report(report("k", "finished"), &BTreeSet::new()),
        Ok(true)
    );
    assert!(shown(&leaf, seq)["local"]["ended_at_ms"].is_u64());
    assert_eq!(WorkflowReports::entrusted(&leaf), Ok(vec![]));
    // 끝난 것도 스스로 올라가지 않는다.
    assert_eq!(running(&leaf), json!([]));
    assert!(received(&master, "waiting").is_empty());
}

#[test]
fn a_node_that_became_the_master_runs_what_it_holds_only_by_command() {
    let net = Net::new();
    Programs::install(&net);
    let node = net.add_with("l", NetworkRole::Leaf, &[], fast());
    let records = Records::at(&node);
    let seq = hand_over(&node, "k");
    node.apply(&NetworkSettings {
        role: NetworkRole::Master,
        ..fast()
    });
    node.start_polling();
    tasty_utils::time::sleep(Duration::from_millis(500));
    assert!(records.started().is_empty());
    assert_eq!(left(&node), 1);
    let run = node.run_here(None, seq).expect("a local run");
    assert_eq!(run["local"]["run_id"], "local-1");
    // 그 실행은 이미 마스터의 기록에 있다.
    assert_eq!(
        refused(node.record_local_run("local-1", json!({}))),
        "is_master"
    );
}

#[test]
fn a_submission_that_went_up_or_came_from_below_does_not_run_here() {
    let (_net, _master, hub, leaf) = quiet();
    let records = [Records::at(&leaf), Records::at(&hub)];
    let seq = hand_over(&leaf, "k");
    // 실어 보냈지만 받았는지 모른다.
    let hop = Hop::pull(("h", &hub), ("l", &leaf));
    assert_eq!(refused(leaf.run_here(None, seq)), "already_sent");
    hop.keep_at_the_hub(&hub);
    assert_eq!(refused(hub.run_here(Some("l"), seq)), "not_from_here");
    Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    assert_eq!(left(&leaf), 0);
    assert_eq!(refused(leaf.run_here(None, seq)), "already_sent");
    assert_eq!(refused(leaf.run_here(None, seq + 1)), "no_such_item");
    assert_eq!(refused(leaf.ask_handed_over(seq + 1)), "no_such_item");
    assert!(records.iter().all(|records| records.started().is_empty()));
    assert_eq!(left(&hub), 1);
}

#[test]
fn a_pull_and_a_local_run_at_the_same_time_take_the_submission_once() {
    let (_net, _master, hub, leaf) = quiet();
    let records = Records::at(&leaf);
    let mut ran = 0;
    for n in 0..40 {
        let seq = hand_over(&leaf, &format!("k{n}"));
        let start = Arc::new(std::sync::Barrier::new(2));
        let local = {
            let (leaf, start) = (leaf.clone(), Arc::clone(&start));
            std::thread::spawn(move || {
                start.wait();
                leaf.run_here(None, seq)
            })
        };
        start.wait();
        let hop = Hop::pull(("h", &hub), ("l", &leaf));
        let local = local.join().expect("the local run");
        let went_up = hop.carries(seq);
        assert_ne!(went_up, local.is_ok(), "{n}: {local:?}");
        if !went_up {
            ran += 1;
        }
        hop.keep_at_the_hub(&hub);
        Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
        assert_eq!(left(&leaf), 0);
    }
    assert_eq!((left(&hub), records.started().len()), (40 - ran, ran));
}

#[test]
fn a_local_run_that_could_not_start_starts_after_the_restart() {
    let net = Net::new();
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    let seq = hand_over(&leaf, "k");
    // 실행 기록에 닿을 자리가 아직 없다.
    let run = leaf.run_here(None, seq).expect("taken off the list");
    assert_eq!(
        (&run["state"], &run["local"]["run_id"]),
        (&json!("local"), &Value::Null)
    );
    drop(leaf);
    let leaf = net.restart("l");
    let records = Records::at(&leaf);
    eventually("the run is made", || {
        shown(&leaf, seq)["local"]["run_id"] == "local-1"
    });

    // 거절은 되풀이하지 않는다. 같은 명령이 다시 해 본다.
    let seq = hand_over(&leaf, "other");
    *lock(&records.start_answer) = Some(Ok(Verdict::Refused("no such pool".into())));
    assert_eq!(refused(leaf.run_here(None, seq)), "local_run_refused");
    assert_eq!(shown(&leaf, seq)["local"]["refused"], "no such pool");
    *lock(&records.start_answer) = None;
    let run = leaf.run_here(None, seq).expect("a local run");
    assert_eq!(run["local"]["refused"], Value::Null);
    assert_eq!(run["local"]["run_id"], "local-1");
}

/// 물은 시각을 `ms`만큼 앞당긴다.
fn age_questions(node: &NetworkNodes, seq: u64, ms: u64) {
    let aged = node.with_outbox(|outbox| {
        let one = outbox.handed.get_mut(&seq).expect("listed");
        one.asked.iter_mut().for_each(|asked| asked.at_ms -= ms);
        ((), true)
    });
    aged.expect("stored");
}

fn questions(node: &NetworkNodes, seq: u64) -> usize {
    let count = node.with_outbox(|outbox| (outbox.handed[&seq].asked.len(), false));
    count.expect("the list")
}

/// 마스터의 간격이 길면 답은 예상 시각보다 늦게 온다. 그동안 되풀이해 물어도 오던 답을 받는다.
#[test]
fn asking_again_and_again_does_not_lose_the_answer_on_its_way() {
    let (_net, master, hub, leaf) = quiet();
    let seq = hand_over(&leaf, "k");
    hub.start_polling();
    eventually("the hub took the submission", || left(&leaf) == 0);
    let asked = leaf.ask_handed_over(seq).expect("asked");
    let question = |name: &str| asked["question"][name].as_u64().expect("a time");
    let round = question("expected_at_ms") - question("asked_at_ms");
    eventually("the hub took the question", || left(&leaf) == 0);
    for _ in 0..3 {
        age_questions(&leaf, seq, round);
        leaf.ask_handed_over(seq).expect("shown");
        assert_eq!((questions(&leaf, seq), left(&leaf)), (1, 0));
    }

    // 아주 오래 오지 않으면 새로 묻고 앞의 것도 기다린다.
    age_questions(&leaf, seq, 10 * 60 * 1000);
    leaf.ask_handed_over(seq).expect("asked again");
    assert_eq!(questions(&leaf, seq), 2);
    master.start_polling();
    eventually("the answers arrive", || questions(&leaf, seq) == 0);
    assert_eq!(shown(&leaf, seq)["answer"]["state"], "running");
    let replies = leaf.with_outbox(|outbox| (outbox.replies.clone(), false));
    assert!(replies.expect("the list").is_empty());
}

#[test]
fn a_submission_sent_before_is_not_run_here_under_a_new_number() {
    let (_net, _master, hub, leaf) = quiet();
    let records = Records::at(&leaf);
    hand_over(&leaf, "k");
    for _ in 0..2 {
        Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    }
    assert_eq!(left(&leaf), 0);
    let again = hand_over(&leaf, "k");
    assert_eq!(refused(leaf.run_here(None, again)), "already_sent");
    assert_eq!((records.started().len(), left(&leaf)), (0, 1));
}

/// 접수를 정하다 꺼져 남은 실행은 켠 뒤에 받지 않은 것으로 알려진다.
#[test]
fn a_local_run_that_was_not_admitted_can_be_tried_again() {
    let net = Net::new();
    let leaf = net.add_with("l", NetworkRole::Leaf, &[], fast());
    let records = Records::at(&leaf);
    let seq = hand_over(&leaf, "k");
    leaf.run_here(None, seq).expect("a local run");
    let running = || WorkflowReports::entrusted(&leaf).expect("the list").len();
    // 앞서 거둔 실행의 늦은 알림은 지금 실행을 건드리지 않는다.
    assert_eq!(leaf.not_taken("k", "local-0"), Ok(()));
    assert_eq!(running(), 1);

    assert_eq!(leaf.not_taken("k", "local-1"), Ok(()));
    assert_eq!(running(), 0);
    let local = shown(&leaf, seq)["local"].clone();
    assert_eq!(local["run_id"], Value::Null);
    assert!(local["refused"].is_string(), "{local}");
    let run = leaf.run_here(None, seq).expect("a local run");
    assert_eq!(run["local"]["run_id"], "local-1");
    assert_eq!((records.started().len(), running()), (2, 1));
}

#[test]
fn the_record_of_a_local_run_becomes_one_run_of_the_master() {
    let (net, master, hub, leaf) = quiet();
    let records = Records::at(&master);
    Records::at(&leaf);
    let seq = hand_over(&leaf, "k");
    leaf.run_here(None, seq).expect("a local run");
    // `local`이라고 적은 workflow의 실행은 이 목록에 없다.
    assert_eq!(
        refused(leaf.record_local_run("r9", json!({}))),
        "not_a_local_run"
    );

    let run = json!({"jobs": {"main": 1}});
    let first = leaf
        .record_local_run("local-1", run.clone())
        .expect("listed");
    assert_eq!(
        leaf.record_local_run("local-1", run.clone()),
        Ok(first.clone())
    );
    assert_eq!(left(&leaf), 1);

    *lock(&records.busy) = true;
    Hop::pull(("h", &hub), ("l", &leaf)).keep_at_the_hub(&hub);
    Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    let handle = |master: &NetworkNodes| {
        master.handle_submissions();
        eventually("the thread ended", || !master.taking_submissions());
    };
    handle(&master);
    assert_eq!(received(&master, "waiting").len(), 1);
    *lock(&records.busy) = false;

    // 실행으로 적은 뒤 처리한 것으로 적기 전에 꺼진다.
    let gate = crate::seam::hold(&master, "a record became a run");
    master.handle_submissions();
    gate.wait_reached();
    let again = net.restart("m");
    again.set_run_records(records.clone());
    assert_eq!(received(&again, "waiting").len(), 1);
    handle(&again);
    gate.release();
    assert_eq!(received(&again, "handled")[0]["body"]["run_id"], "moved");

    let kept = lock(&records.kept);
    assert_eq!(kept.len(), 1);
    let (ran_on, record) = &kept[0];
    assert_eq!(ran_on, "l");
    assert_eq!(record.submission, submission("k"));
    assert_eq!(
        (&record.run, json!(record.recorded_at_ms)),
        (&run, first["recorded_at_ms"].clone())
    );
}

#[test]
fn the_answers_of_forgotten_submissions_are_deleted() {
    let net = Net::new();
    let (_master, _hub, leaf) = chain(&net);
    Programs::install(&net);
    let seq = hand_over(&leaf, "k");
    eventually("it went up", || shown(&leaf, seq)["state"] == "taken");
    leaf.ask_handed_over(seq).expect("asked");
    eventually("the answer arrives", || {
        shown(&leaf, seq)["answer"].is_object()
    });
    let file = leaf.dir().expect("dir").join_local(ANSWERS_DIR);
    let file = file.join_local(format!("{seq}.json"));
    assert!(file.exists());
    let aged = leaf.with_outbox(|outbox| {
        let heard = outbox.handed.get_mut(&seq).expect("listed").heard.as_mut();
        let heard = heard.expect("an answer");
        (heard.at_ms, heard.ended) = (1, true);
        ((), true)
    });
    aged.expect("stored");
    leaf.forget_closed();
    assert!(!file.exists());
    assert_eq!(leaf.handed_over().expect("the list"), json!({"items": []}));
}
