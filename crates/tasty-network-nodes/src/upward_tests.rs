use serde_json::json;

use super::*;

/// 메모리에 둔 저장 자리. `fail`이면 쓰기 직전에 꺼진 것처럼 저장하지 않는다.
#[derive(Default)]
struct Disk<T> {
    stored: T,
    fail: bool,
}

impl<T: Clone> Kept<T> for Disk<T> {
    fn load(&self) -> Result<T, String> {
        Ok(self.stored.clone())
    }

    fn save(&mut self, value: &T) -> Result<(), String> {
        if self.fail {
            return Err("the host went down before the write".into());
        }
        self.stored = value.clone();
        Ok(())
    }
}

fn member(parent: &str) -> Membership {
    Membership {
        master: "m".into(),
        parent: parent.into(),
        depth: 1,
        config_id: "c1".into(),
        below: Vec::new(),
    }
}

fn pull(ack: u64) -> PullRequest {
    PullRequest {
        master: "m".into(),
        config_id: "c1".into(),
        ack,
        replies: Vec::new(),
        status_only: false,
    }
}

/// `parent`가 `outbox`를 한 번 당긴다.
fn pulled(outbox: &mut Outbox, parent: &str, ack: u64, now_ms: u64) -> PullResponse {
    answer(
        outbox,
        Some(&member(parent)),
        "leaf",
        Default::default(),
        parent,
        &pull(ack),
        now_ms,
    )
    .0
}

fn keys(items: &[Carried]) -> Vec<(String, u64)> {
    items
        .iter()
        .map(|item| (item.origin.clone(), item.seq))
        .collect()
}

fn slots(outbox: &Outbox) -> Vec<u64> {
    outbox.items.iter().map(|item| item.carried.slot).collect()
}

fn leaf_with(me: &str, count: usize) -> Outbox {
    let mut outbox = Outbox::default();
    for n in 0..count {
        outbox.push(me, "debug", json!({ "n": n })).expect("pushed");
    }
    outbox
}

/// 받은 항목 하나를 처리한다.
fn handle_next(inbox: &mut Inbox, now_ms: u64) -> Option<Handled> {
    let next = inbox.next_change().cloned()?;
    inbox.finish(&next.origin, next.seq, None, now_ms)
}

fn submission(key: &str) -> Submission {
    Submission {
        key: key.into(),
        workflow: json!({"name": "build", "jobs": []}),
        inputs: json!({"n": 1}),
    }
}

#[test]
fn an_item_stays_until_the_ack_and_a_lost_response_brings_it_again() {
    let mut leaf = leaf_with("l", 1);
    let first = pulled(&mut leaf, "h", 0, 10);
    assert_eq!(keys(&first.items), [("l".to_string(), 1)]);
    assert_eq!(first.next, 1);
    // 응답을 잃은 상위는 앞 ack로 다시 당긴다. 같은 항목이 다시 오고 실어 보낸 횟수가 는다.
    let again = pulled(&mut leaf, "h", 0, 20);
    assert_eq!(again.items, first.items);
    assert_eq!(
        leaf.items[0].sent,
        Some(Sent {
            to: "m".into(),
            count: 2,
            first_ms: 10,
            last_ms: 20
        })
    );
    // ack가 와야 지워진다.
    let after = pulled(&mut leaf, "h", 1, 30);
    assert_eq!((after.items.len(), after.next), (0, 1));
    assert!(leaf.items.is_empty());
}

#[test]
fn only_the_parent_of_the_own_network_gets_items_and_is_heard() {
    let mut leaf = leaf_with("l", 1);
    pulled(&mut leaf, "h", 0, 10);
    let own = member("h");
    for (membership, sender, master) in [
        (Some(&own), "x", "m"),
        (Some(&own), "h", "other"),
        (None, "h", "m"),
    ] {
        let request = PullRequest {
            master: master.into(),
            config_id: "c1".into(),
            ack: 1,
            replies: Vec::new(),
            status_only: false,
        };
        let (response, changed) = answer(
            &mut leaf,
            membership,
            "leaf",
            Default::default(),
            sender,
            &request,
            20,
        );
        assert!(response.items.is_empty(), "{sender} {master}");
        assert_eq!((response.next, changed), (1, false));
        assert_eq!(response.status.role, "leaf");
        assert_eq!(
            response.status.config_id,
            membership.map(|own| own.config_id.clone())
        );
        assert_eq!(
            response.status.master,
            membership.map(|own| own.master.clone())
        );
    }
    // 그 ack들은 듣지 않았다.
    assert_eq!(slots(&leaf), [1]);
    assert_eq!(leaf.items[0].sent.as_ref().map(|sent| sent.count), Some(1));
}

#[test]
fn an_ack_does_not_remove_an_item_that_was_never_carried() {
    let mut leaf = leaf_with("l", 2);
    assert!(!leaf.ack(5));
    assert_eq!(slots(&leaf), [1, 2]);
}

#[test]
fn items_of_two_nodes_with_the_same_seq_get_slots_of_their_own_at_the_hub() {
    let mut hub = Outbox::default();
    let mut a = leaf_with("a", 1);
    let mut b = leaf_with("b", 1);
    hub.take("a", &pulled(&mut a, "h", 0, 1));
    hub.take("b", &pulled(&mut b, "h", 0, 1));
    assert_eq!(slots(&hub), [1, 2]);
    assert_eq!(
        keys(
            &hub.items
                .iter()
                .map(|i| i.carried.clone())
                .collect::<Vec<_>>()
        ),
        [("a".to_string(), 1), ("b".to_string(), 1)]
    );
    assert_eq!(
        (hub.cursor("a"), hub.cursor("b"), hub.cursor("c")),
        (1, 1, 0)
    );
}

#[test]
fn the_first_ack_removes_only_the_first_item_when_two_went_one_response_each() {
    let mut hub = Outbox::default();
    hub.take("a", &pulled(&mut leaf_with("a", 1), "h", 0, 1));
    hub.take("b", &pulled(&mut leaf_with("b", 1), "h", 0, 1));
    // 응답 하나에 항목 하나만 든다.
    let one = hub.items[0].carried.bytes() + 1;
    let (first, next) = hub.page("m", 0, one, 10);
    assert_eq!((keys(&first), next), (vec![("a".to_string(), 1)], 1));
    assert!(hub.ack(next));
    assert_eq!(slots(&hub), [2]);
    let (second, next) = hub.page("m", 1, one, 20);
    assert_eq!((keys(&second), next), (vec![("b".to_string(), 1)], 2));
    assert!(hub.ack(next));
    assert!(hub.items.is_empty());
}

#[test]
fn one_ack_removes_both_items_that_went_in_one_response() {
    let mut hub = Outbox::default();
    hub.take("a", &pulled(&mut leaf_with("a", 1), "h", 0, 1));
    hub.take("b", &pulled(&mut leaf_with("b", 1), "h", 0, 1));
    let response = pulled(&mut hub, "m", 0, 10);
    assert_eq!((response.items.len(), response.next), (2, 2));
    assert!(hub.ack(response.next));
    assert!(hub.items.is_empty());
}

#[test]
fn a_hub_that_goes_down_before_storing_gets_the_item_again_and_after_storing_keeps_it() {
    let mut leaf = leaf_with("l", 1);
    let mut disk = Disk::<Outbox>::default();

    // 저장하기 전에 꺼진다. 다음 ack는 앞 값이라 leaf에 항목이 남는다.
    let response = pulled(&mut leaf, "h", disk.stored.cursor("l"), 1);
    disk.fail = true;
    assert!(keep(&mut disk, |hub: &mut Outbox| hub.take("l", &response)).is_err());
    disk.fail = false;
    assert_eq!(disk.stored.cursor("l"), 0);
    let response = pulled(&mut leaf, "h", disk.stored.cursor("l"), 2);
    assert_eq!(response.items.len(), 1);
    assert_eq!(slots(&leaf), [1]);

    // 저장한 뒤에 꺼진다. 다시 켜진 허브의 목록에 항목이 있고, 다음 ack로 leaf의 항목이 지워진다.
    keep(&mut disk, |hub: &mut Outbox| hub.take("l", &response)).expect("stored");
    let restarted = disk.load().expect("loaded");
    assert_eq!(slots(&restarted), [1]);
    let response = pulled(&mut leaf, "h", restarted.cursor("l"), 3);
    assert!(response.items.is_empty() && leaf.items.is_empty());
}

#[test]
fn a_master_that_goes_down_before_storing_gets_the_item_again_and_after_storing_handles_it() {
    let mut leaf = leaf_with("l", 1);
    let mut disk = Disk::<Inbox>::default();

    let response = pulled(&mut leaf, "m", disk.stored.cursor("l"), 1);
    disk.fail = true;
    assert!(keep(&mut disk, |inbox: &mut Inbox| inbox.take("l", &response)).is_err());
    disk.fail = false;
    assert!(disk.stored.waiting.is_empty());
    let response = pulled(&mut leaf, "m", disk.stored.cursor("l"), 2);
    assert_eq!(response.items.len(), 1);

    // 저장한 뒤 처리하기 전에 꺼진다. 다시 켜진 마스터가 저장된 항목을 처리한다.
    keep(&mut disk, |inbox: &mut Inbox| inbox.take("l", &response)).expect("stored");
    let mut restarted = disk.load().expect("loaded");
    assert_eq!(restarted.waiting.len(), 1);
    let handled = handle_next(&mut restarted, 9).expect("handled");
    assert_eq!((handled.origin.as_str(), handled.seq), ("l", 1));
    assert_eq!(handle_next(&mut restarted, 10), None);
}

#[test]
fn a_master_handles_the_same_origin_and_seq_once() {
    let mut inbox = Inbox::default();
    let mut leaf = leaf_with("l", 1);
    let response = pulled(&mut leaf, "m", 0, 1);
    // 받았지만 아직 처리하지 않은 것이 다시 온다.
    inbox.take("l", &response);
    inbox.take("l", &response);
    assert_eq!(inbox.waiting.len(), 1);
    assert!(handle_next(&mut inbox, 5).is_some());
    // 처리한 뒤에 같은 항목이 다른 길로 다시 온다.
    inbox.take("other-hub", &response);
    assert!(inbox.waiting.is_empty());
    assert_eq!(handle_next(&mut inbox, 6), None);
    assert_eq!(inbox.handled.len(), 1);
}

#[test]
fn more_than_a_frame_goes_up_over_several_pulls_in_slot_order() {
    let mut leaf = Outbox::default();
    let big = "x".repeat(400 * 1024);
    for _ in 0..5 {
        leaf.push("l", "debug", json!(big)).expect("pushed");
    }
    let mut inbox = Inbox::default();
    let mut pulls = 0;
    while !leaf.items.is_empty() {
        let response = pulled(&mut leaf, "m", inbox.cursor("l"), pulls);
        let bytes = serde_json::to_vec(&response).expect("json").len() as u64;
        assert!(bytes <= FRAME_BYTES, "{bytes}");
        assert!(response.items.len() <= 2);
        inbox.take("l", &response);
        pulls += 1;
        assert!(pulls < 10);
    }
    let seqs: Vec<u64> = inbox.waiting.iter().map(|item| item.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 4, 5]);
    // 다섯 항목이 둘, 둘, 하나로 실려 올라가고, 마지막 당기기는 ack만 전한다.
    assert_eq!(pulls, 4);
}

#[test]
fn an_item_that_cannot_ride_alone_in_a_response_is_not_taken() {
    let mut leaf = Outbox::default();
    let too_big = "x".repeat(usize::try_from(ITEM_BYTES).expect("fits"));
    assert!(matches!(
        leaf.push("l", "debug", json!(too_big)),
        Err(PushError::TooLarge { .. })
    ));
    assert_eq!((leaf.last_seq, leaf.last_slot), (0, 0));
    let fits = "x".repeat(usize::try_from(ITEM_BYTES).expect("fits") - 200);
    leaf.push("l", "debug", json!(fits)).expect("pushed");
    let response = pulled(&mut leaf, "m", 0, 1);
    assert_eq!(response.items.len(), 1);
    assert!(serde_json::to_vec(&response).expect("json").len() as u64 <= FRAME_BYTES);
}

#[test]
fn a_node_that_left_tells_why_and_carries_no_items() {
    let mut leaf = leaf_with("l", 1);
    for departed in [Departure::Rejected, Departure::Left, Departure::Released] {
        let notice = Notice {
            departed: Some(departed),
            undelivered: vec!["x".into()],
            ..Notice::default()
        };
        // 소속이 없는 노드다. 벗은 네트워크의 옛 상위가 당긴다.
        let (response, changed) = answer(&mut leaf, None, "hub", notice, "h", &pull(0), 30);
        assert!(response.items.is_empty() && !changed);
        assert_eq!(response.next, 0);
        assert_eq!(response.status.departed, Some(departed));
        assert_eq!(response.status.undelivered, ["x"]);
        assert_eq!(response.status.master, None);
    }
    assert_eq!(leaf.items[0].sent, None);
}

#[test]
fn nodes_below_that_are_silent_or_not_heard_yet_are_told_apart() {
    let notice = Notice {
        silent: vec!["x".into()],
        unheard: vec!["y".into()],
        ..Notice::default()
    };
    let mut hub = leaf_with("h", 0);
    let (response, _) = answer(&mut hub, None, "hub", notice, "m", &pull(0), 30);
    let json = serde_json::to_value(&response.status).expect("json");
    assert_eq!(json["silent"], json!(["x"]));
    assert_eq!(json["unheard"], json!(["y"]));
    let none = serde_json::to_value(Status::default()).expect("json");
    assert_eq!((none.get("silent"), none.get("unheard")), (None, None));
    // 이 값을 모르는 판의 답도 읽는다.
    let old: Status = serde_json::from_value(none).expect("status");
    assert!(old.unheard.is_empty());
}

#[test]
fn the_puller_reads_the_membership_of_the_node_below_from_its_status() {
    let status = |master: Option<&str>, departed| Status {
        role: "leaf".into(),
        master: master.map(str::to_string),
        config_id: master.map(|_| "c1".to_string()),
        departed,
        ..Status::default()
    };
    assert_eq!(status(Some("m"), None).seen_from("m"), Seen::Member);
    // 소속이 없거나 다른 마스터의 네트워크에 속한 노드는 이 네트워크의 소속을 갖고 있지 않다.
    assert_eq!(status(None, None).seen_from("m"), Seen::NoMembership);
    assert_eq!(
        status(Some("other"), None).seen_from("m"),
        Seen::NoMembership
    );
    for (departed, seen) in [
        (Departure::Rejected, Seen::Rejected),
        (Departure::Left, Seen::Left),
        (Departure::Released, Seen::Released),
    ] {
        assert_eq!(status(None, Some(departed)).seen_from("m"), seen);
    }
    let json = serde_json::to_value(status(None, Some(Departure::Left))).unwrap();
    assert_eq!(json["departed"], "left");
    assert_eq!(json.get("undelivered"), None);
    // 평소의 답에는 벗은 까닭이 없다.
    assert_eq!(
        serde_json::to_value(status(Some("m"), None))
            .unwrap()
            .get("departed"),
        None
    );
}

#[test]
fn what_the_master_saw_itself_waits_with_its_own_numbers() {
    let mut inbox = Inbox::default();
    assert_eq!(
        inbox.add_own("m", "below_new_device", json!({"machine": "box"})),
        1
    );
    assert_eq!(
        inbox.add_own("m", "below_new_device", json!({"machine": "other"})),
        2
    );
    assert!(handle_next(&mut inbox, 7).is_some());
    // 처리한 항목의 번호도 다시 쓰지 않는다.
    assert_eq!(inbox.add_own("m", "below_new_device", json!({})), 3);
    assert_eq!(inbox.waiting.len(), 2);
    assert_eq!(inbox.handled[0].seq, 1);
}

/// 마스터가 `master`인 네트워크에서 `ack`를 듣고 실은 항목의 순번.
fn page_for(outbox: &mut Outbox, master: &str, ack: u64) -> (Vec<u64>, u64) {
    outbox.ack(ack);
    let (items, next) = outbox.page(master, ack, PAGE_BYTES, 1);
    (items.iter().map(|item| item.seq).collect(), next)
}

#[test]
fn a_submission_goes_only_to_the_master_it_was_carried_to_first() {
    let mut leaf = Outbox::default();
    leaf.hand_over("l", &submission("k-1")).expect("kept");
    assert_eq!(page_for(&mut leaf, "a", 0), (vec![1], 1));
    // 답을 잃은 채 다른 네트워크로 옮겼다. 그 뒤에 담은 제출과 다른 항목은 새 마스터에 실린다.
    leaf.hand_over("l", &submission("k-2")).expect("kept");
    leaf.push("l", "debug", json!({})).expect("pushed");
    let (carried, next) = page_for(&mut leaf, "b", 0);
    assert_eq!(carried, [2, 3]);
    // 새 마스터의 확인은 건너뛴 제출을 지우지 않는다.
    assert_eq!(page_for(&mut leaf, "b", next).0, Vec::<u64>::new());
    let left: Vec<u64> = leaf.items.iter().map(|item| item.carried.seq).collect();
    assert_eq!(left, [1]);
    // 앞 네트워크로 돌아오면 그 마스터에 다시 실린다.
    assert_eq!(page_for(&mut leaf, "a", 0).0, [1]);
}

#[test]
fn an_item_that_is_not_a_submission_goes_to_the_next_master_after_it_was_carried() {
    let mut leaf = leaf_with("l", 1);
    assert_eq!(page_for(&mut leaf, "a", 0).0, [1]);
    assert_eq!(page_for(&mut leaf, "b", 0).0, [1]);
    assert_eq!(
        leaf.items[0].sent.as_ref().map(|sent| sent.to.as_str()),
        Some("b")
    );
}

/// 허브가 받아 두기만 하고 위로는 올리지 못한 채 다른 네트워크로 옮긴다.
#[test]
fn a_hub_keeps_the_master_that_a_submission_from_below_was_carried_to() {
    let mut leaf = Outbox::default();
    leaf.hand_over("l", &submission("k")).expect("kept");
    let mut hub = Outbox::default();
    hub.take("l", &pulled(&mut leaf, "h", 0, 1));
    hub.push("h", "debug", json!({})).expect("pushed");

    let (carried, next) = hub.page("other", 0, PAGE_BYTES, 2);
    let kinds: Vec<&str> = carried.iter().map(|item| item.kind.as_str()).collect();
    assert_eq!(kinds, ["debug"]);
    hub.ack(next);
    // 처음 실린 마스터의 네트워크에서는 두 칸 위의 허브도 같은 마스터를 안다.
    let (carried, _) = hub.page("m", 0, PAGE_BYTES, 3);
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0].kind, SUBMISSION_KIND);
    assert_eq!(carried[0].master.as_deref(), Some("m"));
}

#[test]
fn the_same_key_is_one_item_only_for_the_same_submission_of_this_node() {
    let mut hub = Outbox::default();
    let (first, added) = hub.hand_over("h", &submission("k")).expect("kept");
    assert!(added);
    let (again, added) = hub.hand_over("h", &submission("k")).expect("kept");
    assert_eq!((again, added), (first, false));
    let mut other = submission("k");
    other.inputs = json!({"n": 2});
    assert_eq!(hub.hand_over("h", &other), Err(HandError::KeyTaken));

    // 하위에서 받은 항목은 키가 같아도 이 노드의 제출이 아니다.
    let mut leaf = Outbox::default();
    leaf.hand_over("l", &submission("from-leaf")).expect("kept");
    hub.take("l", &pulled(&mut leaf, "h", 0, 1));
    let (own, added) = hub.hand_over("h", &submission("from-leaf")).expect("kept");
    assert_eq!((own.origin.as_str(), added), ("h", true));
    assert_eq!(hub.items.len(), 3);
}

/// 실을 때 마스터를 적으면 항목이 커진다. 담을 때 받은 것은 그래도 한 응답에 실린다.
#[test]
fn the_largest_submission_that_is_kept_still_fits_with_its_master() {
    let (me, master) = ("a".repeat(64), "b".repeat(64));
    let of = |length: usize| {
        let mut one = submission("k");
        one.inputs = json!("x".repeat(length));
        one
    };
    let mut fits = usize::try_from(ITEM_BYTES).expect("fits");
    while Outbox::default().hand_over(&me, &of(fits)).is_err() {
        fits -= 1;
    }
    let mut leaf = Outbox::default();
    leaf.hand_over(&me, &of(fits)).expect("kept");
    assert_eq!(leaf.page(&master, 0, PAGE_BYTES, 1).0.len(), 1);
}

#[test]
fn a_waiting_submission_does_not_hold_the_other_items_back() {
    let mut leaf = Outbox::default();
    leaf.hand_over("l", &submission("k")).expect("kept");
    leaf.push("l", "debug", json!({})).expect("pushed");
    let mut inbox = Inbox::default();
    inbox.take("l", &pulled(&mut leaf, "m", 0, 1));
    assert_eq!(handle_next(&mut inbox, 2).map(|item| item.seq), Some(2));
    assert_eq!(handle_next(&mut inbox, 3), None);
    assert_eq!(inbox.about_runs().count(), 1);

    let taken = submission("k").taken(crate::submit::Verdict::RunId("run-1".into()));
    let handled = inbox
        .finish("l", 1, Some(json!(taken)), 4)
        .expect("finished");
    assert_eq!(
        handled.body,
        json!({"key": "k", "workflow": {"name": "build"}, "run_id": "run-1"})
    );
    assert_eq!(inbox.finish("l", 1, None, 5), None);
    assert!(inbox.waiting.is_empty());
}

/// 상태만 듣는 쪽은 항목을 받지 않으므로 실어 보낸 것으로 적지 않는다.
#[test]
fn a_pull_for_the_status_alone_carries_nothing_and_leaves_the_items_free() {
    let mut leaf = Outbox::default();
    let submission = Submission {
        key: "k".into(),
        workflow: json!({"jobs": []}),
        inputs: Value::Null,
    };
    leaf.hand_over("l", &submission).expect("kept");
    let before = leaf.clone();
    let request = PullRequest {
        status_only: true,
        ..pull(9)
    };
    let own = member("h");
    let notice = Default::default();
    let (told, changed) = answer(&mut leaf, Some(&own), "leaf", notice, "h", &request, 1);
    assert_eq!(told.status.master.as_deref(), Some("m"));
    assert_eq!((told.items, told.next, changed), (Vec::new(), 9, false));
    assert_eq!(leaf, before);
    assert_eq!(pulled(&mut leaf, "h", 0, 2).items.len(), 1);
}
