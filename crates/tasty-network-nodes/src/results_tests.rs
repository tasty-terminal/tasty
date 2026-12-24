use crate::upward::{
    Carried, ITEM_BYTES, Inbox, Outbox, PAGE_BYTES, PullResponse, REPORT_BYTES, Status,
};

use super::*;

fn report(key: &str, ended: bool) -> Report {
    Report {
        key: key.into(),
        state: if ended { "finished" } else { "running" }.into(),
        ended,
        ..Report::default()
    }
}

/// job `main`의 출력마다 `bytes`바이트짜리 문자열을 둔 끝난 상태.
fn with_outputs(outputs: &[(&str, usize)]) -> Report {
    let outputs: serde_json::Map<String, Value> = outputs
        .iter()
        .map(|(name, bytes)| ((*name).to_string(), json!("x".repeat(bytes - 2))))
        .collect();
    let doc = json!({"state": "succeeded", "outputs": outputs,
        "output_missing": [{"name": "gone", "reason": "absent"}]});
    Report {
        jobs: [("main".to_string(), doc)].into(),
        ..report("k", true)
    }
}

fn arrived(origin: &str, seq: u64, report: &Report) -> PullResponse {
    PullResponse {
        status: Status {
            role: "leaf".into(),
            ..Status::default()
        },
        items: vec![Carried {
            origin: origin.into(),
            seq,
            slot: seq,
            kind: WORKFLOW_KIND.into(),
            master: Some("m".into()),
            wants_reply: false,
            body: json!(report),
        }],
        next: seq,
        took_replies: false,
    }
}

/// `origin`이 만든 항목이 마스터에 온다.
fn hear(inbox: &mut Inbox, origin: &str, seq: u64, report: &Report) {
    inbox.take("h", &arrived(origin, seq, report));
}

#[test]
fn the_largest_outputs_are_emptied_first_and_their_size_is_kept() {
    let mut fits = with_outputs(&[("a", 100), ("b", 300)]);
    let whole = fits.clone();
    fits.shrink(bytes_of(&whole), &BTreeSet::new());
    assert_eq!(fits, whole);

    let mut cut = with_outputs(&[("a", 300), ("b", 500), ("c", 300), ("d", 20)]);
    cut.shrink(500, &BTreeSet::new());
    assert!(bytes_of(&cut) <= 500);
    let doc = &cut.jobs["main"];
    assert_eq!(doc["outputs"]["a"], Value::Null);
    assert_eq!(doc["outputs"]["b"], Value::Null);
    assert_eq!(doc["outputs"]["c"], Value::Null);
    assert_eq!(doc["outputs"]["d"], json!("x".repeat(18)));
    assert_eq!(
        doc["output_missing"],
        json!([
            {"name": "gone", "reason": "absent"},
            {"name": "b", "reason": "too_large", "bytes": 500},
            {"name": "a", "reason": "too_large", "bytes": 300},
            {"name": "c", "reason": "too_large", "bytes": 300},
        ])
    );
}

#[test]
fn a_result_above_the_item_limit_is_carried_without_its_large_output() {
    let mut outbox = Outbox::default();
    outbox.entrusted.insert("k".into(), "m".into());
    let large = usize::try_from(ITEM_BYTES).unwrap();
    let kept = outbox.report(
        "l",
        with_outputs(&[("big", large), ("small", 10)]),
        &BTreeSet::new(),
    );
    assert_eq!(kept, Ok(true));
    let carried: Report = serde_json::from_value(outbox.items[0].carried.body.clone()).unwrap();
    assert!(bytes_of(&carried) <= REPORT_BYTES);
    let doc = &carried.jobs["main"];
    assert_eq!(doc["outputs"], json!({"big": null, "small": "xxxxxxxx"}));
    assert_eq!(
        doc["output_missing"][1],
        json!({"name": "big", "reason": "too_large", "bytes": large})
    );
}

#[test]
fn only_an_entrusted_workflow_is_carried_and_nothing_after_its_end() {
    let mut outbox = Outbox::default();
    assert_eq!(
        outbox.report("l", report("k", true), &BTreeSet::new()),
        Ok(false)
    );
    outbox.entrusted.insert("k".into(), "m".into());
    assert_eq!(
        outbox.report("l", report("k", false), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(
        outbox.report("l", report("k", true), &BTreeSet::new()),
        Ok(true)
    );
    assert_eq!(
        outbox.report("l", report("k", true), &BTreeSet::new()),
        Ok(false)
    );
    assert_eq!(outbox.items.len(), 2);
    assert!(outbox.entrusted.is_empty());
}

#[test]
fn the_master_hears_only_the_expected_device_and_key() {
    let mut inbox = Inbox::default();
    assert!(inbox.expect("l", "new"));
    hear(&mut inbox, "other", 1, &report("new", true));
    hear(&mut inbox, "l", 1, &report("old", true));
    assert_eq!(inbox.progress("new"), Progress::Open(None));
    assert_eq!(inbox.progress("old"), Progress::NotExpected);
    // 반영되지 않은 항목은 버려져 어느 목록에도 남지 않는다.
    assert!(inbox.waiting.is_empty() && inbox.handled.is_empty());
    hear(&mut inbox, "l", 2, &report("new", true));
    assert_eq!(inbox.progress("new"), Progress::Ended(report("new", true)));
}

#[test]
fn a_late_or_repeated_item_changes_nothing() {
    let mut inbox = Inbox::default();
    inbox.expect("l", "k");
    let second = Report {
        state: "second".into(),
        ..report("k", false)
    };
    hear(&mut inbox, "l", 5, &second);
    hear(&mut inbox, "l", 4, &report("k", false));
    assert_eq!(inbox.progress("k"), Progress::Open(Some(second)));
    let end = with_outputs(&[("a", 10)]);
    hear(&mut inbox, "l", 6, &end);
    hear(&mut inbox, "l", 7, &report("k", true));
    assert_eq!(inbox.progress("k"), Progress::Ended(end.clone()));
    // 같은 머신을 다시 기다려도 온 것이 남고, 다른 머신으로 옮기면 새로 기다린다.
    assert!(!inbox.expect("l", "k"));
    assert_eq!(inbox.progress("k"), Progress::Ended(end));
    assert!(inbox.expect("other", "k"));
    assert_eq!(inbox.progress("k"), Progress::Open(None));
}

/// 마스터 `master`의 네트워크에서 `ack`로 당긴 답에 실린 항목의 (종류, 순번)과 `next`.
fn page(outbox: &mut Outbox, master: &str, ack: u64) -> (Vec<(String, u64)>, u64) {
    outbox.ack(ack);
    let (items, next) = outbox.page(master, ack, PAGE_BYTES, 1);
    (
        items
            .into_iter()
            .map(|item| (item.kind, item.seq))
            .collect(),
        next,
    )
}

#[test]
fn an_item_of_another_master_is_passed_over_and_no_ack_removes_it() {
    let state = |seq| (WORKFLOW_KIND.to_string(), seq);
    let debug = |seq| ("debug".to_string(), seq);
    let mut outbox = Outbox::default();
    outbox.entrusted.insert("k".into(), "m".into());
    assert_eq!(
        outbox.report("l", report("k", false), &BTreeSet::new()),
        Ok(true)
    );
    // 앞 네트워크에서 실어 보냈지만 확인받지 못했다.
    assert_eq!(page(&mut outbox, "m", 0), (vec![state(1)], 1));
    assert_eq!(
        outbox.report("l", report("k", true), &BTreeSet::new()),
        Ok(true)
    );

    // 새 네트워크에서는 싣지 않는다. 실을 것이 없으면 목록도 바뀌지 않는다.
    let before = outbox.clone();
    assert_eq!(page(&mut outbox, "n", 0), (vec![], 0));
    assert_eq!(outbox, before);
    // 뒤의 항목은 실리고, 그 확인은 그 항목만 지운다.
    outbox.push("l", "debug", json!({})).unwrap();
    let (items, next) = page(&mut outbox, "n", 0);
    assert_eq!(items, [debug(3)]);
    outbox.push("l", "debug", json!({})).unwrap();
    let (items, next) = page(&mut outbox, "n", next);
    assert_eq!(items, [debug(4)]);
    assert_eq!(page(&mut outbox, "n", next), (vec![], next));
    assert_eq!(outbox.items.len(), 2);

    // 같은 상위가 앞 마스터의 네트워크에서 당긴다. 새 네트워크에서 쓰던 확인이 와도 남은 것이 순서대로 실린다.
    let (items, last) = page(&mut outbox, "m", next);
    assert_eq!(items, [state(1), state(2)]);
    // 그 답을 잃어 앞 확인으로 다시 당겨도 같다.
    assert_eq!(page(&mut outbox, "m", next), (items, last));
    assert_eq!(page(&mut outbox, "m", last), (vec![], last));
    assert!(outbox.items.is_empty());
}

#[test]
fn an_end_the_master_made_itself_counts_after_an_earlier_state() {
    let mut inbox = Inbox::default();
    inbox.expect("m", "k");
    assert_eq!(
        inbox.add_own("m", WORKFLOW_KIND, json!(report("k", false))),
        1
    );
    assert_eq!(
        inbox.progress("k"),
        Progress::Open(Some(report("k", false)))
    );
    // 저장했다가 다시 읽어도 순번이 이어진다.
    let stored = serde_json::to_string(&inbox).unwrap();
    let mut inbox: Inbox = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        inbox.add_own("m", WORKFLOW_KIND, json!(report("k", true))),
        2
    );
    assert_eq!(inbox.progress("k"), Progress::Ended(report("k", true)));
}

#[test]
fn an_end_too_large_without_its_outputs_keeps_its_state_and_the_original_size() {
    let mut outputs = serde_json::Map::new();
    for n in 0..100_000 {
        outputs.insert(format!("o{n:06}"), json!(n));
    }
    let doc = json!({"state": "succeeded", "outputs": outputs});
    let whole = Report {
        jobs: [("main".to_string(), doc)].into(),
        ..report("k", true)
    };
    let mut outbox = Outbox::default();
    outbox.entrusted.insert("k".into(), "m".into());
    assert_eq!(
        outbox.report("l", whole.clone(), &BTreeSet::new()),
        Ok(true)
    );
    assert!(outbox.entrusted.is_empty());
    let carried: Report = serde_json::from_value(outbox.items[0].carried.body.clone()).unwrap();
    let marked = Report {
        too_large: Some(bytes_of(&whole)),
        ..report("k", true)
    };
    assert_eq!(carried, marked);
}

#[test]
fn a_cut_report_never_passes_the_limit_and_keeps_its_jobs_while_they_fit() {
    let mut whole = with_outputs(&[("a", 300), ("b", 200)]);
    let doc = json!({"state": "succeeded", "outputs": {"c": "x".repeat(250)}});
    whole.jobs.insert("other".into(), doc);
    let mut emptied = whole.clone();
    for limit in (100..bytes_of(&whole)).rev() {
        let mut cut = whole.clone();
        cut.shrink(limit, &BTreeSet::new());
        assert!(bytes_of(&cut) <= limit, "{limit}");
        if cut.too_large.is_none() {
            emptied = cut;
        } else {
            // 출력을 다 비운 것이 들지 않을 때만 통째로 비운다.
            assert!(cut.jobs.is_empty() && bytes_of(&emptied) > limit, "{limit}");
        }
    }
    assert_eq!(emptied.jobs["other"]["outputs"]["c"], Value::Null);
}

#[test]
fn an_end_behind_an_item_that_waits_is_heard_when_it_is_stored() {
    let mut inbox = Inbox::default();
    inbox.expect("l", "k");
    let mut response = arrived("l", 2, &report("k", true));
    let blocked = Carried {
        seq: 1,
        slot: 1,
        kind: "below_left".into(),
        master: None,
        ..response.items[0].clone()
    };
    response.items.insert(0, blocked.clone());
    inbox.take("h", &response);
    assert_eq!(inbox.progress("k"), Progress::Ended(report("k", true)));
    assert_eq!(inbox.waiting, [blocked]);
}

fn ended_slot(state: &str, bytes: usize) -> Value {
    json!({"state": state, "attempt_id": "t#1", "output": {"value": "x".repeat(bytes)},
        "error": {"kind": "k", "message": "m"}})
}

/// 자리마다의 상태도 싣는다. 줄일 때는 아무도 읽지 않는 자리의 출력, job의 출력, 읽는 자리의 출력 순서다.
#[test]
fn the_outputs_of_tasks_nobody_reads_go_first_and_those_that_are_read_go_last() {
    let mut whole = with_outputs(&[("a", 900)]);
    let slots = [("read", 1000), ("small", 100), ("unread", 300)];
    whole.slots = slots
        .map(|(id, bytes)| (id.to_string(), ended_slot("succeeded", bytes)))
        .into();
    let needed = BTreeSet::from(["read".to_string()]);
    let left = |limit: u64| {
        let mut cut = whole.clone();
        cut.shrink(limit, &needed);
        assert!(bytes_of(&cut) <= limit, "{limit}");
        for slot in cut.slots.values() {
            assert_eq!(
                (&slot["state"], &slot["attempt_id"]),
                (&json!("succeeded"), &json!("t#1"))
            );
            assert_eq!(slot["error"]["message"], "m");
        }
        let mut left: Vec<&str> = cut
            .slots
            .iter()
            .filter(|(_, slot)| !slot["output"].is_null())
            .map(|(id, _)| id.as_str())
            .collect();
        if !cut.jobs.is_empty() && !cut.jobs["main"]["outputs"]["a"].is_null() {
            left.push("job");
        }
        (left.join(" "), cut.too_large)
    };
    let all = bytes_of(&whole);
    let kept = |ids: &str| (ids.to_string(), None);
    assert_eq!(left(all), kept("read small unread job"));
    assert_eq!(left(all - 1), kept("read small job"));
    assert_eq!(left(all - 400), kept("read job"));
    assert_eq!(left(all - 600), kept("read"));
    assert_eq!(left(all - 1600), kept(""));
    assert_eq!(left(200), (String::new(), Some(all)));
}

#[test]
fn an_older_state_of_the_tasks_that_was_not_sent_yet_is_replaced() {
    let mut outbox = Outbox::default();
    for key in ["k", "other"] {
        outbox.entrusted.insert(key.into(), "m".into());
    }
    let with = |key: &str, state: &str, ended: bool| Report {
        slots: [("a".to_string(), ended_slot(state, 1))].into(),
        ..report(key, ended)
    };
    let mut put = |report: Report| {
        assert_eq!(outbox.report("l", report, &BTreeSet::new()), Ok(true));
        let items = outbox.items.iter().map(|item| {
            let body = &item.carried.body;
            let state = body["slots"]["a"]["state"].as_str().unwrap_or("-");
            format!("{}={state}", body["key"].as_str().unwrap())
        });
        let items = items.collect::<Vec<_>>().join(" ");
        // 보낸 것은 `ack`가 올 때까지 남는다.
        if items == "k=- k=second other=first" {
            outbox.page("m", 0, PAGE_BYTES, 1);
        }
        items
    };
    assert_eq!(put(report("k", false)), "k=-");
    assert_eq!(put(with("k", "first", false)), "k=- k=first");
    assert_eq!(put(with("k", "second", false)), "k=- k=second");
    assert_eq!(
        put(with("other", "first", false)),
        "k=- k=second other=first"
    );
    assert_eq!(
        put(with("k", "third", false)),
        "k=- k=second other=first k=third"
    );
    assert_eq!(
        put(with("k", "ended", true)),
        "k=- k=second other=first k=ended"
    );
}

#[test]
fn values_are_split_into_parts_that_fit_without_losing_an_output() {
    let slot = |bytes: usize| json!({"state": "succeeded", "output": "x".repeat(bytes)});
    let all: BTreeMap<String, Value> = (0..7)
        .map(|at| (format!("t{at}"), slot(10 * at + 1)))
        .collect();
    let size = |part: &BTreeMap<String, Value>| serde_json::to_vec(part).unwrap().len() as u64;
    let largest = size(&[("t6".to_string(), all["t6"].clone())].into());
    for limit in largest..=size(&all) {
        let parts = split_slots(all.clone(), limit);
        assert!(parts.iter().all(|part| size(part) <= limit));
        // 앞 부분에 들 수 있던 것을 새 부분으로 넘기지 않는다.
        for pair in parts.windows(2) {
            let mut joined = pair[0].clone();
            joined.extend(pair[1].clone().into_iter().take(1));
            assert!(size(&joined) > limit);
        }
        let joined: BTreeMap<String, Value> = parts.into_iter().flatten().collect();
        assert_eq!(joined, all);
    }
    assert_eq!(split_slots(all.clone(), size(&all)).len(), 1);
    assert!(split_slots(BTreeMap::new(), 10).is_empty());

    // 하나만으로 넘는 값은 상태만 남는다.
    let small = slot(1);
    let mixed = [("a", slot(500)), ("b", small.clone())];
    let mixed = mixed.map(|(id, slot)| (id.to_string(), slot)).into();
    let parts: BTreeMap<String, Value> = split_slots(mixed, 100).into_iter().flatten().collect();
    assert_eq!(parts["a"], json!({"state": "succeeded"}));
    assert_eq!(parts["b"], small);
}

/// 실패한 명령의 출력은 상한을 넘으면 가장 먼저 비운다. 상태와 종료 코드, 출력 값은 남는다.
#[test]
fn the_streams_of_failed_tasks_go_before_any_output() {
    let stream = |bytes: usize| json!({"text": "\u{1b}".repeat(bytes), "truncated": false, "dropped_bytes": 0});
    let failed = |out: usize, err: usize| {
        json!({"state": "failed", "exit_code": 3,
            STREAMS: {"stdout": stream(out), "stderr": stream(err)}})
    };
    let whole = Report {
        slots: [
            ("a".to_string(), failed(300, 100)),
            ("b".to_string(), failed(200, 0)),
            (
                "good".to_string(),
                json!({"state": "succeeded", "output": "x".repeat(50)}),
            ),
        ]
        .into(),
        ..report("k", false)
    };
    let all = bytes_of(&whole);
    let left = |limit: u64| {
        let mut cut = whole.clone();
        cut.shrink(limit, &BTreeSet::new());
        assert!(bytes_of(&cut) <= limit, "{limit}");
        let mut alone = whole.slots.clone();
        let room = bytes_of(&whole) - bytes_of(&whole.slots);
        assert!(shrink_slots(&mut alone, &BTreeSet::new(), limit - room));
        assert_eq!(alone, cut.slots);
        assert_eq!(cut.too_large, None);
        for id in ["a", "b"] {
            let slot = &cut.slots[id];
            assert_eq!(
                (&slot["state"], &slot["exit_code"]),
                (&json!("failed"), &json!(3))
            );
        }
        assert_eq!(cut.slots["good"], whole.slots["good"]);
        cut.slots
    };
    assert_eq!(left(all), whole.slots);
    let one = left(all - 1);
    let gone = |bytes: u64| json!({"text": "", "truncated": true, "dropped_bytes": bytes});
    assert_eq!(
        one["a"][STREAMS],
        json!({"stdout": gone(300), "stderr": stream(100)})
    );
    assert_eq!(one["b"], whole.slots["b"]);
    let most = left(all - 6 * 600 + 200);
    assert_eq!(
        most["a"][STREAMS],
        json!({"stdout": gone(300), "stderr": gone(100)})
    );
    // 비운 표시도 들지 않으면 칸째 뺀다.
    let none = left(all - 6 * 600 - 100);
    assert!(none.values().all(|slot| slot.get(STREAMS).is_none()));
}
