use serde_json::Value;

use super::*;
use crate::results::{Progress, Report};
use crate::upward::{Carried, PullResponse};
use crate::verdicts::Judged;

fn run(device_id: &str, key: &str) -> StoppedRun {
    StoppedRun {
        device_id: device_id.into(),
        key: key.into(),
    }
}

/// 마스터가 `l`에 맡긴 `k`를 멈춰야 한다.
fn stopping() -> Inbox {
    let mut master = Inbox::default();
    master.expect("l", "k");
    assert!(master.must_stop(StopCause::Left, |_, device| device == "l"));
    assert!(!master.must_stop(StopCause::ResultLost, |_, _| true));
    master
}

/// 자리 `a`가 `cause`로 취소되고 `b`는 스스로 끝난 보고.
fn cancelled(key: &str, cause: Option<&str>) -> Report {
    let doc = json!({"state": "cancelled", "outputs": {}, "output_missing": []});
    let mut a = json!({"state": "cancelled"});
    if let Some(cause) = cause {
        a["cancel_cause"] = json!(cause);
    }
    let b = json!({"state": "succeeded"});
    Report {
        key: key.into(),
        state: "finished".into(),
        ended: true,
        jobs: [("main".to_string(), doc)].into(),
        slots: [("a".to_string(), a), ("b".to_string(), b)].into(),
        ..Report::default()
    }
}

/// 하위 `h`가 올린 항목 하나를 마스터가 받는다.
fn arrives(master: &mut Inbox, origin: &str, seq: u64, kind: &str, body: Value) {
    let item = Carried {
        origin: origin.into(),
        seq,
        slot: seq,
        kind: kind.into(),
        master: None,
        wants_reply: false,
        body,
    };
    let response: PullResponse = serde_json::from_value(json!({
        "status": {"role": "hub"}, "items": [item], "next": seq,
    }))
    .expect("a pull answer");
    master.take("h", &response);
}

#[test]
fn leaving_moves_what_that_network_entrusted_to_the_runs_to_stop() {
    let mut leaf = Outbox::default();
    for (key, master) in [("a", "m"), ("b", "m"), ("other", "n")] {
        leaf.entrusted.insert(key.into(), master.into());
    }
    assert!(leaf.leave("m"));
    assert!(!leaf.leave("m"));
    assert_eq!(leaf.stopping(), ["a", "b"]);
    assert_eq!(leaf.entrusted.keys().collect::<Vec<_>>(), ["other"]);
    assert!(leaf.is_stopping("m") && !leaf.is_stopping("n"));
    assert!(leaf.stopped_runs("l", "m").is_empty());

    assert!(leaf.stopped("l", "a"));
    assert_eq!(leaf.stopped_runs("l", "m"), [run("l", "a")]);
    assert!(leaf.stopped_runs("l", "n").is_empty());
    assert!(leaf.is_stopping("m"));
    assert!(leaf.stopped("l", "b"));
    assert!(!leaf.is_stopping("m"));
}

#[test]
fn a_stop_is_heard_only_from_the_device_that_took_the_run() {
    let mut master = stopping();
    assert_eq!(master.progress("k"), Progress::Stopping { give_up: false });
    arrives(&mut master, "h", 1, STOPPED_KIND, json!(run("other", "k")));
    assert_eq!(master.progress("k"), Progress::Stopping { give_up: false });
    arrives(&mut master, "h", 2, STOPPED_KIND, json!(run("l", "k")));
    assert_eq!(master.progress("k"), Progress::Stopped);
    assert!(master.let_go("k"));
    assert!(master.stops.is_empty() && !master.let_go("k"));
}

/// 멈추면서 생긴 끝은 결과가 아니다. 멈추기 전에 스스로 끝난 것은 사용자가 자리를 취소했어도 결과다.
#[test]
fn an_end_made_by_the_stop_is_not_a_result() {
    let kind = crate::results::WORKFLOW_KIND;
    for cause in [Some("requested"), None] {
        let mut master = stopping();
        let stopped = cancelled("k", Some("stopped"));
        arrives(&mut master, "l", 1, kind, json!(stopped));
        assert_eq!(master.progress("k"), Progress::Stopping { give_up: false });
        let done = cancelled("k", cause);
        arrives(&mut master, "l", 2, kind, json!(done));
        assert_eq!(master.progress("k"), Progress::Ended(done));
        assert!(!master.confirm_stop("l", "k"));
    }
}

#[test]
fn only_an_ended_run_with_a_task_cancelled_by_a_stop_was_stopped() {
    let stopped = cancelled("k", Some("stopped"));
    assert!(stopped.was_stopped());
    let open = Report {
        ended: false,
        ..stopped.clone()
    };
    assert!(!open.was_stopped());
    assert!(!cancelled("k", Some("requested")).was_stopped());
    assert!(!cancelled("k", None).was_stopped());
}

#[test]
fn a_run_let_go_without_a_confirmation_is_kept_until_one_comes() {
    let judged = json!(Judged { key: "k".into() });
    for (kind, origin, body) in [
        (STOPPED_KIND, "h", json!(run("l", "k"))),
        (crate::verdicts::VERDICT_KIND, "l", judged),
    ] {
        let mut master = stopping();
        assert!(master.let_go("k"));
        assert_eq!(master.progress("k"), Progress::NotExpected);
        assert_eq!(master.stops["k"], "l");
        arrives(&mut master, origin, 1, kind, body);
        assert!(master.stops.is_empty(), "{kind}");
    }
}

#[test]
fn the_items_of_a_stop_go_to_the_master_that_entrusted_the_run() {
    let mut hub = Outbox::default();
    hub.carry_stopped("h", "m", &run("l", "k")).expect("fits");
    let item = &hub.items[0].carried;
    assert_eq!(
        (item.kind.as_str(), item.master.as_deref()),
        (STOPPED_KIND, Some("m"))
    );
    assert_eq!(item.body, json!({"device_id": "l", "key": "k"}));
}
