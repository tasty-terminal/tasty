use serde_json::json;

use super::*;
use crate::Membership;
use crate::upward::{FRAME_BYTES, Item, PullRequest, answer};

const WEEK: u64 = 7;

fn submission(key: &str) -> Submission {
    Submission {
        key: key.into(),
        workflow: json!({"name": "build", "jobs": []}),
        inputs: json!({"n": 1}),
    }
}

/// `me`가 제출 하나를 넘긴 목록. 항목의 순번도 준다.
fn handed(me: &str, key: &str) -> (Outbox, u64) {
    let mut outbox = Outbox::default();
    let (item, _) = outbox.hand_over(me, &submission(key)).expect("listed");
    outbox.list_handed(&item, &submission(key), 10);
    (outbox, item.seq)
}

/// 마스터 `m`이 `ack`까지 받았다고 하며 당긴다. 이번에 실은 항목을 준다.
fn pull(outbox: &mut Outbox, ack: u64, now_ms: u64) -> Vec<Carried> {
    let own = Membership {
        master: "m".into(),
        parent: "m".into(),
        depth: 1,
        config_id: "c".into(),
        below: Vec::new(),
    };
    let request = PullRequest {
        master: "m".into(),
        config_id: "c".into(),
        ack,
        replies: Vec::new(),
        status_only: false,
        left_results: false,
    };
    let notice = Default::default();
    let pulled = answer(outbox, Some(&own), "leaf", notice, "m", &request, now_ms);
    pulled.0.items
}

/// 마스터 `m`이 목록의 항목을 모두 가져간다.
fn take_all(outbox: &mut Outbox, now_ms: u64) {
    let items = pull(outbox, 0, now_ms);
    let last = items.last().expect("an item").slot;
    assert!(pull(outbox, last, now_ms).is_empty());
}

fn items(outbox: &Outbox) -> Vec<&Item> {
    outbox.items.iter().collect()
}

#[test]
fn a_submission_never_sent_leaves_the_list_and_becomes_a_local_run() {
    let (mut outbox, seq) = handed("l", "k");
    assert_eq!(outbox.take_local("l", "l", seq, 20), Ok("k".to_string()));
    assert!(items(&outbox).is_empty());
    let run = outbox.local_run("k").expect("a local run");
    assert_eq!(run.submission, Some(submission("k")));
    assert!(run.to_start() && !run.running());
    assert_eq!(outbox.to_start_here().count(), 1);

    // 거절된 뒤 다시 하면 까닭만 지운다. 등록한 시각은 그대로다.
    outbox.local_run_mut("k").expect("a local run").refused = Some("no such pool".into());
    assert_eq!(outbox.to_start_here().count(), 0);
    assert_eq!(outbox.take_local("l", "l", seq, 30), Ok("k".to_string()));
    let run = outbox.local_run("k").expect("a local run");
    assert_eq!((run.at_ms, run.to_start()), (20, true));
}

#[test]
fn a_submission_that_was_sent_or_came_from_below_is_not_run_here() {
    let (mut outbox, seq) = handed("l", "k");
    assert_eq!(
        outbox.take_local("l", "l", seq + 1, 20),
        Err(NotLocal::NoSuchItem)
    );
    let sent = pull(&mut outbox, 0, 15);
    assert_eq!(sent.len(), 1);
    // 보냈고 상위가 가져갔다고 하기 전과 뒤.
    assert_eq!(
        outbox.take_local("l", "l", seq, 20),
        Err(NotLocal::AlreadySent)
    );
    pull(&mut outbox, sent[0].slot, 16);
    assert!(items(&outbox).is_empty());
    assert_eq!(
        outbox.take_local("l", "l", seq, 20),
        Err(NotLocal::AlreadySent)
    );

    let (below, seq) = handed("l", "k");
    let mut hub = Outbox::default();
    hub.add(below.items[0].carried.clone());
    assert_eq!(hub.take_local("h", "l", seq, 20), Err(NotLocal::FromBelow));
    assert_eq!(items(&hub).len(), 1);
}

#[test]
fn a_question_goes_to_the_master_that_took_the_submission_once_at_a_time() {
    let (mut outbox, seq) = handed("l", "k");
    assert!(!outbox.ask("l", seq, 20, 100), "nobody has it yet");
    take_all(&mut outbox, 15);
    assert_eq!(outbox.handed[&seq].master.as_deref(), Some("m"));

    assert!(outbox.ask("l", seq, 20, 100));
    let query = outbox.items[0].carried.clone();
    assert_eq!(query.kind, QUERY_KIND);
    assert_eq!(query.body, json!({"key": "k"}));
    // 다른 마스터에게는 실리지 않는다.
    assert!(outbox.page("other", 0, FRAME_BYTES, 21).0.is_empty());
    assert!(!outbox.ask("l", seq, 500, 100), "it is still in the list");
    take_all(&mut outbox, 25);
    assert!(!outbox.ask("l", seq, 119, 100), "the answer may still come");
    assert!(outbox.ask("l", seq, 120, 100));
    let asked = outbox.handed[&seq].asked.last().expect("asked").seq;
    assert!(asked > query.seq);
    // 앞의 질의의 답도 계속 기다린다.
    assert!(outbox.replies.expects("l", query.seq));
    assert!(outbox.replies.expects("l", asked));
}

/// 제출 하나를 두 번 물은 목록과 그 제출, 두 질의의 순번.
fn asked_twice() -> (Outbox, u64, [u64; 2]) {
    let (mut outbox, seq) = handed("l", "k");
    take_all(&mut outbox, 15);
    assert!(outbox.ask("l", seq, 20, 100));
    take_all(&mut outbox, 25);
    assert!(outbox.ask("l", seq, 120, 100));
    let asked: Vec<u64> = outbox.handed[&seq]
        .asked
        .iter()
        .map(|one| one.seq)
        .collect();
    (outbox, seq, asked.try_into().expect("two questions"))
}

fn reply(seq: u64, state: &str) -> Reply {
    Reply {
        origin: "l".into(),
        seq,
        body: json!({"key": "k", "state": state}),
    }
}

fn heard(state: &str) -> Option<Heard> {
    Some(Heard {
        at_ms: 130,
        state: state.into(),
        ended: state == "finished",
    })
}

#[test]
fn the_answer_to_the_earlier_question_is_taken_and_the_later_one_still_waits() {
    let (mut outbox, seq, [first, second]) = asked_twice();
    assert!(outbox.replies.accept(reply(first, "open")));
    assert_eq!(outbox.answers_to_keep(), [(seq, reply(first, "open"))]);
    outbox.answer_kept(seq, &reply(first, "open"), heard("open"));
    let one = &outbox.handed[&seq];
    assert_eq!(one.heard, heard("open"));
    assert_eq!(one.asked.len(), 1);
    assert!(outbox.replies.expects("l", second));

    assert!(outbox.replies.accept(reply(second, "finished")));
    outbox.answer_kept(seq, &reply(second, "finished"), heard("finished"));
    let one = &outbox.handed[&seq];
    assert_eq!((one.asked.len(), &one.heard), (0, &heard("finished")));
    assert!(outbox.replies.is_empty());
}

#[test]
fn an_answer_nobody_waits_for_any_more_does_not_stay() {
    // 나중에 물은 것의 답이 앞의 답과 함께 와 있다.
    let (mut outbox, seq, [first, second]) = asked_twice();
    for one in [second, first] {
        assert!(outbox.replies.accept(reply(one, "open")));
    }
    assert_eq!(outbox.answers_to_keep(), [(seq, reply(second, "open"))]);
    outbox.answer_kept(seq, &reply(second, "open"), heard("open"));
    assert!(outbox.handed[&seq].asked.is_empty());
    assert_eq!(outbox.replies.arrived, []);

    // 끝났다고 들었으면 나중에 물은 것의 답도 받지 않는다.
    let (mut outbox, seq, [first, second]) = asked_twice();
    assert!(outbox.replies.accept(reply(first, "finished")));
    outbox.answer_kept(seq, &reply(first, "finished"), heard("finished"));
    assert!(outbox.handed[&seq].asked.is_empty());
    assert!(!outbox.replies.accept(reply(second, "not_found")));
    assert!(outbox.replies.is_empty());
}

#[test]
fn a_submission_whose_key_was_already_sent_is_not_run_here() {
    let (mut outbox, first) = handed("l", "k");
    take_all(&mut outbox, 15);
    // 목록에서 빠진 뒤 같은 키로 다시 냈다.
    let again = |outbox: &mut Outbox, key: &str| {
        let (item, added) = outbox.hand_over("l", &submission(key)).expect("listed");
        assert!(added);
        outbox.list_handed(&item, &submission(key), 20);
        item.seq
    };
    let second = again(&mut outbox, "k");
    assert_ne!(first, second);
    assert_eq!(
        outbox.take_local("l", "l", second, 30),
        Err(NotLocal::AlreadySent)
    );
    assert_eq!(items(&outbox).len(), 1);
    // 대조: 다른 키의 제출은 바꿀 수 있다.
    let other = again(&mut outbox, "other");
    assert!(outbox.take_local("l", "l", other, 30).is_ok());
}

#[test]
fn an_answer_is_matched_to_its_submission_and_only_its_summary_stays() {
    let (mut outbox, seq) = handed("l", "k");
    take_all(&mut outbox, 15);
    assert!(outbox.ask("l", seq, 20, 100));
    let asked = outbox.handed[&seq].asked[0];
    let reply = Reply {
        origin: "l".into(),
        seq: asked.seq,
        body: json!({"key": "k", "state": "waiting"}),
    };
    assert!(outbox.answers_to_keep().is_empty());
    outbox.replies.arrived.push(reply.clone());
    assert_eq!(outbox.answers_to_keep(), [(seq, reply.clone())]);
    let heard = Heard {
        at_ms: 40,
        state: "waiting".into(),
        ended: false,
    };
    outbox.answer_kept(seq, &reply, Some(heard.clone()));
    assert!(outbox.answers_to_keep().is_empty());
    let one = &outbox.handed[&seq];
    assert_eq!((one.asked.len(), one.heard.as_ref()), (0, Some(&heard)));
}

#[test]
fn the_record_of_a_local_run_is_listed_once() {
    let (mut outbox, seq) = handed("l", "k");
    let run = json!({"jobs": {}});
    assert_eq!(
        outbox.record_local("l", "r1", run.clone(), 30),
        Err(NotRecorded::NotALocalRun)
    );
    outbox.take_local("l", "l", seq, 20).expect("a local run");
    outbox.local_run_mut("k").expect("a local run").run_id = Some("r1".into());
    assert_eq!(outbox.running_here().collect::<Vec<_>>(), ["k"]);

    let big = json!("x".repeat(2 << 20));
    assert!(matches!(
        outbox.record_local("l", "r1", big, 30),
        Err(NotRecorded::TooLarge { .. })
    ));
    assert_eq!(outbox.record_local("l", "r1", run.clone(), 30), Ok(30));
    assert_eq!(outbox.record_local("l", "r1", run.clone(), 40), Ok(30));
    let listed = items(&outbox);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].carried.kind, LOCAL_RUN_KIND);
    let record: LocalRunRecord =
        serde_json::from_value(listed[0].carried.body.clone()).expect("a record");
    assert_eq!(
        record,
        LocalRunRecord {
            submission: submission("k"),
            recorded_at_ms: 30,
            run
        }
    );
    assert_eq!(outbox.running_here().count(), 0);
}

#[test]
fn only_what_ended_long_ago_is_forgotten() {
    let (mut outbox, seq) = handed("l", "k");
    assert!(outbox.forget_closed(1000, WEEK).is_empty());
    let ended = |ended| {
        Some(Heard {
            at_ms: 100,
            state: "finished".into(),
            ended,
        })
    };
    outbox.handed.get_mut(&seq).expect("listed").heard = ended(false);
    assert!(outbox.forget_closed(1000, WEEK).is_empty());
    outbox.handed.get_mut(&seq).expect("listed").heard = ended(true);
    assert!(outbox.forget_closed(106, WEEK).is_empty());
    assert_eq!(outbox.forget_closed(107, WEEK), [seq]);
    assert!(outbox.handed.is_empty());
}

fn arrived(seq: u64, kind: &str, body: Value) -> Carried {
    Carried {
        origin: "l".into(),
        seq,
        kind: kind.into(),
        body,
        slot: seq,
        master: None,
        wants_reply: false,
    }
}

#[test]
fn a_master_without_the_run_says_what_it_knows() {
    let mut inbox = Inbox::default();
    let state = |inbox: &Inbox| inbox.answer_without_a_run("k").report.state;
    assert_eq!(state(&inbox), "not_found");
    inbox
        .waiting
        .push(arrived(1, SUBMISSION_KIND, json!(submission("k"))));
    assert_eq!(state(&inbox), "waiting");
    let taken = submission("k").taken(Verdict::Refused("no such pool".into()));
    inbox.finish("l", 1, Some(json!(taken)), 50);
    let answer = inbox.answer_without_a_run("k");
    assert_eq!(answer.report.state, "refused");
    assert_eq!(answer.refused.as_deref(), Some("no such pool"));
}

#[test]
fn an_answered_question_is_not_kept_and_a_large_answer_is_cut() {
    let mut inbox = Inbox::default();
    inbox.replies.expect("l", 3, Some("h"));
    inbox
        .waiting
        .push(arrived(3, QUERY_KIND, json!({"key": "k"})));
    let mut answer = Answer::without_a_run("k", "finished");
    let outputs = json!({"small": 1, "big": "x".repeat(2 << 20)});
    answer.report.jobs.insert(
        "main".into(),
        json!({"state": "succeeded", "outputs": outputs, "output_missing": []}),
    );
    assert!(inbox.answer_query("l", 3, Some(answer.clone())));
    assert!(!inbox.answer_query("l", 3, Some(answer)));
    assert!(inbox.waiting.is_empty() && inbox.handled.is_empty());
    let sent = inbox.replies.page("h", 4 << 20);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].body["jobs"]["main"]["outputs"]["small"], 1);
    assert!(serde_json::to_vec(&sent[0]).expect("bytes").len() as u64 <= REPLY_BYTES);
}
