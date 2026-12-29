use serde_json::Value;

use super::*;
use crate::membership::Membership;
use crate::replies::{REPLIES_BYTES, Reply};
use crate::results::{Progress, Report};
use crate::upward::{Inbox, PullRequest, PullResponse, answer};

/// leaf `l`이 마스터 `m`에게서 `k`를 맡았다.
fn entrusted() -> Outbox {
    let mut leaf = Outbox::default();
    leaf.entrusted.insert("k".into(), "m".into());
    leaf
}

/// `m`이 `l`에 맡긴 `k`를 기다린다.
fn waiting() -> Inbox {
    let mut master = Inbox::default();
    assert!(master.expect("l", "k"));
    master
}

/// `parent`가 leaf를 한 번 당긴다.
fn pull(leaf: &mut Outbox, parent: &str, ack: u64, replies: Vec<Reply>) -> PullResponse {
    let own = Membership {
        master: "m".into(),
        parent: parent.into(),
        depth: 1,
        config_id: "c".into(),
        below: Vec::new(),
    };
    let request = PullRequest {
        master: "m".into(),
        config_id: "c".into(),
        ack,
        replies,
        status_only: false,
        left_results: false,
    };
    answer(
        leaf,
        Some(&own),
        "leaf",
        Default::default(),
        parent,
        &request,
        1,
    )
    .0
}

fn master_pulls(master: &mut Inbox, leaf: &mut Outbox) {
    let sent = master.replies.page("l", REPLIES_BYTES);
    let response = pull(leaf, "m", master.cursor("l"), sent.clone());
    master.take("l", &response);
    if response.took_replies {
        master.replies.delivered("l", &sent);
    }
}

fn seq(leaf: &Outbox) -> Option<u64> {
    leaf.verdicts["k"].seq
}

#[test]
fn a_restart_is_carried_only_after_the_stop_is_confirmed() {
    let (mut master, mut leaf) = (waiting(), entrusted());
    assert!(leaf.start_over("k"));
    assert!(!leaf.start_over("k"));
    // 멈춘 끝은 올리지 않는다.
    assert!(leaf.entrusted.is_empty());
    assert_eq!(leaf.stopping(), ["k"]);
    assert!(!leaf.carry_verdicts("l"));
    master_pulls(&mut master, &mut leaf);
    assert_eq!(master.progress("k"), Progress::Open(None));

    assert!(leaf.stopped("l", "k"));
    assert!(!leaf.stopped("l", "k"));
    assert!(leaf.stopping().is_empty());
    assert!(leaf.holds("m", "k") && !leaf.holds("other", "k"));
    master_pulls(&mut master, &mut leaf);
    assert_eq!(master.progress("k"), Progress::Stopped);
    // 판정은 마스터의 확인이 올 때까지 남고, 확인을 실은 답과 함께 사라진다.
    assert_eq!(leaf.verdicts.len(), 1);
    master_pulls(&mut master, &mut leaf);
    assert!(leaf.items.is_empty() && leaf.verdicts.is_empty() && leaf.replies.is_empty());
    assert!(master.replies.is_empty() && master.waiting.is_empty() && master.handled.is_empty());
}

#[test]
fn a_verdict_that_left_the_list_is_carried_again_with_the_same_number() {
    let mut leaf = entrusted();
    leaf.start_over("k");
    leaf.stopped("l", "k");
    assert!(!leaf.carry_verdicts("l"));
    // 위의 허브가 받아 간 뒤 이탈했다.
    let taken = pull(&mut leaf, "h", 0, Vec::new());
    pull(&mut leaf, "h", taken.next, Vec::new());
    assert!(leaf.items.is_empty());
    let first = seq(&leaf);
    leaf.push("l", "debug", Value::Null).expect("pushed");
    assert!(leaf.carry_verdicts("l"));
    assert_eq!(seq(&leaf), first);
    let again = &leaf.items.last().expect("carried").carried;
    assert_eq!(
        (Some(again.seq), again.kind.as_str()),
        (first, VERDICT_KIND)
    );
}

#[test]
fn a_verdict_that_comes_twice_is_followed_once_and_confirmed_twice() {
    let (mut master, mut leaf) = (waiting(), entrusted());
    leaf.start_over("k");
    leaf.stopped("l", "k");
    let taken = pull(&mut leaf, "m", 0, Vec::new());
    for _ in 0..2 {
        master.take("l", &taken);
        assert_eq!(master.progress("k"), Progress::Stopped);
        let sent = master.replies.page("l", REPLIES_BYTES);
        assert_eq!(sent.len(), 1);
        master.replies.delivered("l", &sent);
    }
}

#[test]
fn a_verdict_of_an_old_key_or_another_device_changes_nothing_but_is_confirmed() {
    let mut leaf = entrusted();
    leaf.start_over("k");
    leaf.stopped("l", "k");
    let taken = pull(&mut leaf, "m", 0, Vec::new());
    for (node, key) in [("l", "k:2"), ("x", "k")] {
        let mut master = Inbox::default();
        master.expect(node, key);
        master.take("l", &taken);
        assert_eq!(master.progress(key), Progress::Open(None));
        assert_eq!(master.replies.down.len(), 1);
    }
}

#[test]
fn a_result_that_came_first_is_not_replaced_by_a_verdict() {
    let mut master = waiting();
    let done = Report {
        key: "k".into(),
        state: "finished".into(),
        ended: true,
        ..Report::default()
    };
    let expected = master.expected.get_mut("k").expect("waited for");
    assert!(expected.hear("l", 1, done.clone()));
    assert!(!expected.stopped("l", 2));
    assert_eq!(master.progress("k"), Progress::Ended(done));
}

#[test]
fn verdicts_for_a_network_are_removed_with_their_items_once_nothing_more_is_told() {
    let mut leaf = entrusted();
    leaf.entrusted.insert("other".into(), "n".into());
    for key in ["k", "other"] {
        leaf.start_over(key);
        leaf.stopped("l", key);
    }
    leaf.push("l", "debug", Value::Null).expect("pushed");
    leaf.entrusted.insert("stopping".into(), "m".into());
    leaf.start_over("stopping");
    assert!(leaf.forget_verdicts("m"));
    assert!(!leaf.forget_verdicts("m"));
    // 멈추는 중인 것은 마저 멈춰야 하므로 남는다.
    assert_eq!(
        leaf.verdicts.keys().collect::<Vec<_>>(),
        ["other", "stopping"]
    );
    assert_eq!(leaf.items.len(), 2);
}
