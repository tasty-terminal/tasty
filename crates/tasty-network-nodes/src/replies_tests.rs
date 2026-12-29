use serde_json::json;

use super::*;
use crate::membership::Membership;
use crate::upward::{FRAME_BYTES, Inbox, Outbox, PullRequest, PullResponse, answer};

fn member(parent: &str) -> Membership {
    Membership {
        master: "m".into(),
        parent: parent.into(),
        depth: 1,
        config_id: "c1".into(),
        below: Vec::new(),
    }
}

/// `parent`가 `below`를 한 번 당긴다. 응답은 아직 저장하지 않았다.
fn pull(below: &mut Outbox, parent: &str, ack: u64, replies: Vec<Reply>) -> PullResponse {
    let request = PullRequest {
        master: "m".into(),
        config_id: "c1".into(),
        ack,
        replies,
        status_only: false,
        left_results: false,
    };
    let own = member(parent);
    answer(
        below,
        Some(&own),
        "leaf",
        Default::default(),
        parent,
        &request,
        1,
    )
    .0
}

/// 허브 `h`가 leaf `l`을 당겨 저장한다. 내려보낸 답의 수를 돌려준다.
fn hub_pulls(hub: &mut Outbox, leaf: &mut Outbox) -> usize {
    let sent = hub.replies.page("l", REPLIES_BYTES);
    let response = pull(leaf, "h", hub.cursor("l"), sent.clone());
    hub.take("l", &response);
    if response.took_replies {
        hub.replies.delivered("l", &sent);
    }
    sent.len()
}

/// 마스터가 허브 `h`를 당겨 저장한다.
fn master_pulls(master: &mut Inbox, hub: &mut Outbox) -> usize {
    let sent = master.replies.page("h", REPLIES_BYTES);
    let response = pull(hub, "m", master.cursor("h"), sent.clone());
    master.take("h", &response);
    if response.took_replies {
        master.replies.delivered("h", &sent);
    }
    sent.len()
}

/// leaf의 항목 하나가 마스터의 받은 항목 목록까지 올라간 상태.
fn asked() -> (Inbox, Outbox, Outbox) {
    let (mut master, mut hub, mut leaf) = (Inbox::default(), Outbox::default(), Outbox::default());
    leaf.push_for_reply("l", "ask", json!("how is it"))
        .expect("pushed");
    hub_pulls(&mut hub, &mut leaf);
    master_pulls(&mut master, &mut hub);
    (master, hub, leaf)
}

/// 꺼졌다 켜진 노드가 읽는 값.
fn stored<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
    serde_json::from_slice(&serde_json::to_vec(value).expect("written")).expect("read")
}

fn bodies(leaf: &Outbox) -> Vec<Value> {
    leaf.replies
        .arrived
        .iter()
        .map(|reply| reply.body.clone())
        .collect()
}

#[test]
fn a_reply_goes_down_the_way_the_item_came_and_leaves_nothing_behind() {
    let (mut master, mut hub, mut leaf) = asked();
    assert_eq!(master.replies.reply("l", 1, json!("fine")), Ok(true));
    assert!(master.finish("l", 1, None, 5).is_some());
    // 답을 두었으므로 처리했다는 확인을 따로 두지 않는다.
    assert_eq!(master.replies.down.len(), 1);

    assert_eq!(master_pulls(&mut master, &mut hub), 1);
    assert!(master.replies.is_empty(), "{:?}", master.replies);
    assert_eq!(hub.replies.down[0].via, "l");
    assert!(bodies(&leaf).is_empty());

    assert_eq!(hub_pulls(&mut hub, &mut leaf), 1);
    assert!(hub.replies.is_empty(), "{:?}", hub.replies);
    assert_eq!(bodies(&leaf), [json!("fine")]);
    assert!(leaf.replies.routes.is_empty());
}

#[test]
fn an_item_that_wants_a_reply_gets_a_confirmation_when_it_is_handled() {
    let (mut master, _, _) = asked();
    assert!(master.replies.down.is_empty());
    master.finish("l", 1, None, 5);
    assert_eq!(master.replies.down[0].reply.body, Value::Null);

    // 답을 기다리지 않는 항목에는 답이 없다.
    let mut leaf = Outbox::default();
    leaf.push("l", "debug", json!(1)).expect("pushed");
    let mut master = Inbox::default();
    master.take("l", &pull(&mut leaf, "m", 0, vec![]));
    assert!(master.finish("l", 1, None, 5).is_some());
    assert!(master.replies.is_empty());
    assert_eq!(master.replies.reply("l", 1, json!("late")), Ok(false));
}

#[test]
fn a_reply_is_sent_again_until_the_node_below_says_it_kept_it() {
    let (mut master, mut hub, mut leaf) = asked();
    master.finish("l", 1, None, 5);
    let sent = master.replies.page("h", REPLIES_BYTES);

    // 허브가 저장하지 못하고 꺼졌다. 마스터에는 답이 남는다.
    let mut lost = stored(&hub);
    assert!(pull(&mut lost, "m", 1, sent.clone()).took_replies);
    assert_eq!(master.replies.page("h", REPLIES_BYTES), sent);

    // 허브는 저장했지만 그 답을 마스터가 받지 못했다. 다시 온 답은 버린다.
    assert!(pull(&mut hub, "m", 1, sent.clone()).took_replies);
    assert!(pull(&mut hub, "m", 1, sent.clone()).took_replies);
    assert_eq!(hub.replies.down.len(), 1);
    // leaf까지 내려간 뒤에 다시 와도 같다.
    hub_pulls(&mut hub, &mut leaf);
    master_pulls(&mut master, &mut hub);
    hub_pulls(&mut hub, &mut leaf);
    assert_eq!(bodies(&leaf), [Value::Null]);
    assert!(master.replies.is_empty() && hub.replies.is_empty());
}

#[test]
fn a_node_that_restarts_with_a_reply_in_its_hands_sends_it_on() {
    let (mut master, mut hub, mut leaf) = asked();
    // 처리와 답은 한 번에 저장된다.
    master.finish("l", 1, None, 5);
    let mut master = stored(&master);
    master_pulls(&mut master, &mut stored(&hub));
    master_pulls(&mut stored(&master), &mut hub);
    assert_eq!(hub.replies.down.len(), 0);

    let (mut master, mut hub, _) = asked();
    master.finish("l", 1, None, 5);
    master_pulls(&mut master, &mut hub);
    let mut hub = stored(&hub);
    hub_pulls(&mut hub, &mut leaf);
    assert_eq!(bodies(&stored(&leaf)), [Value::Null]);
}

#[test]
fn a_machine_that_does_not_listen_leaves_the_reply_with_the_sender() {
    let (_, _, mut leaf) = asked();
    let reply = Reply {
        origin: "l".into(),
        seq: 1,
        body: json!("fine"),
    };
    // 상위가 아닌 머신이 당긴다.
    let request = PullRequest {
        master: "m".into(),
        config_id: "c1".into(),
        ack: 0,
        replies: vec![reply],
        status_only: false,
        left_results: false,
    };
    let own = member("h");
    let (response, changed) = answer(
        &mut leaf,
        Some(&own),
        "leaf",
        Default::default(),
        "x",
        &request,
        1,
    );
    assert_eq!((response.took_replies, changed), (false, false));
    assert!(leaf.replies.arrived.is_empty());
}

#[test]
fn large_and_small_replies_go_over_several_pulls_in_order_while_items_keep_coming() {
    let mut leaf = Outbox::default();
    let mut master = Inbox::default();
    let sizes = [400, 1, 700, 500, 1, 1000];
    for size in sizes {
        leaf.push_for_reply("l", "ask", json!(size))
            .expect("pushed");
    }
    master.take("l", &pull(&mut leaf, "m", 0, vec![]));
    for (size, seq) in sizes.into_iter().zip(1..) {
        let body = json!("x".repeat(size * 1024));
        assert_eq!(master.replies.reply("l", seq, body), Ok(true));
        master.finish("l", seq, None, 5);
    }
    let mut pages = Vec::new();
    while !master.replies.down.is_empty() {
        leaf.push("l", "debug", json!(pages.len())).expect("pushed");
        let sent = master.replies.page("l", REPLIES_BYTES);
        let request = PullRequest {
            master: "m".into(),
            config_id: "c1".into(),
            ack: master.cursor("l"),
            replies: sent.clone(),
            status_only: false,
            left_results: false,
        };
        let bytes = serde_json::to_vec(&request).expect("json").len() as u64;
        assert!(bytes < FRAME_BYTES, "{bytes}");
        let response = pull(&mut leaf, "m", request.ack, request.replies);
        assert_eq!(response.items.len(), 1);
        master.take("l", &response);
        master.replies.delivered("l", &sent);
        pages.push(sent.len());
    }
    assert_eq!(pages, [2, 1, 2, 1]);
    let seqs: Vec<u64> = leaf.replies.arrived.iter().map(|one| one.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_reply_that_cannot_ride_alone_is_refused_and_a_smaller_one_may_follow() {
    let (mut master, _, _) = asked();
    let quotes_and_names = 40;
    let largest = usize::try_from(REPLY_BYTES).expect("fits") - quotes_and_names;
    let too_big = json!("x".repeat(largest + quotes_and_names));
    assert!(matches!(
        master.replies.reply("l", 1, too_big),
        Err(PushError::TooLarge { .. })
    ));
    assert_eq!(
        master.replies.reply("l", 1, json!("x".repeat(largest))),
        Ok(true)
    );
    assert_eq!(master.replies.page("h", REPLIES_BYTES).len(), 1);
}

#[test]
fn a_reply_turns_to_the_node_that_carried_the_item_again() {
    // 마스터가 답하기 전에 같은 항목이 다른 하위로 다시 왔다.
    let (mut master, _, _) = asked();
    let mut leaf = Outbox::default();
    leaf.push_for_reply("l", "ask", json!("how is it"))
        .expect("pushed");
    let again = pull(&mut leaf, "other", 0, vec![]);
    master.take("other", &again);
    assert_eq!(master.waiting.len(), 1);
    master.finish("l", 1, None, 5);
    assert!(master.replies.page("h", REPLIES_BYTES).is_empty());
    assert_eq!(master.replies.page("other", REPLIES_BYTES).len(), 1);

    // 답을 둔 뒤, 아직 내려보내지 못했을 때 또 왔다. 처리도 답도 하나다.
    master.take("h", &again);
    assert!(master.waiting.is_empty() && master.replies.routes.is_empty());
    assert_eq!(master.replies.down.len(), 1);
    assert_eq!(master.replies.page("h", REPLIES_BYTES).len(), 1);
}

#[test]
fn a_reply_turned_while_it_was_on_the_way_is_kept_for_the_new_way() {
    let (mut master, _, _) = asked();
    master.finish("l", 1, None, 5);
    let sent = master.replies.page("h", REPLIES_BYTES);
    assert!(master.replies.turn("l", 1, "other"));
    master.replies.delivered("h", &sent);
    assert_eq!(master.replies.page("other", REPLIES_BYTES), sent);
}
