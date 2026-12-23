//! 올린 항목에 대한 마스터의 답이 주기 통신에 실려 내려오는 길을 여러 노드로 돌려 본다.

use tasty_network_nodes::Replies;

use super::leave::{chain, eventually};
use super::results::quiet;
use super::*;

/// 답을 기다리는 항목을 `me`의 목록에 담는다.
fn ask(node: &NetworkNodes, me: &str, body: Value) {
    node.with_outbox(|outbox| (outbox.push_for_reply(me, "debug", body), true))
        .expect("stored")
        .expect("pushed");
}

/// 마스터가 아닌 노드가 가진 답.
fn replies(node: &NetworkNodes) -> Replies {
    node.with_outbox(|outbox| (outbox.replies.clone(), false))
        .expect("the list")
}

fn arrived(node: &NetworkNodes) -> Vec<u64> {
    let replies = replies(node);
    replies.arrived.iter().map(|reply| reply.seq).collect()
}

fn replies_of_the_master(master: &NetworkNodes) -> Replies {
    master
        .with_inbox(|inbox| (inbox.replies.clone(), false))
        .expect("the list")
}

#[test]
fn the_leaf_and_the_hub_hear_that_the_master_handled_their_items() {
    let net = Net::new();
    let (master, hub, leaf) = chain(&net);
    ask(&leaf, "l", json!(1));
    ask(&hub, "h", json!(2));
    ask(&leaf, "l", json!(3));
    eventually("the leaf hears both", || arrived(&leaf) == [1, 2]);
    eventually("the hub hears its own", || arrived(&hub) == [1]);
    eventually("nothing is left on the way", || {
        let hub = replies(&hub);
        hub.down.is_empty() && hub.routes.is_empty() && replies_of_the_master(&master).is_empty()
    });
}

#[test]
fn a_reply_the_hub_took_reaches_the_leaf_after_the_hub_restarts() {
    let (net, master, hub, leaf) = quiet();
    ask(&leaf, "l", json!(1));
    // 허브가 항목을 가져간 뒤에는 허브만 당기지 않는다.
    hub.start_polling();
    eventually("the hub took the item", || {
        replies(&hub).routes.contains_key("l")
    });
    let hub = net.restart("h");
    master.start_polling();
    eventually("the hub holds the reply", || replies(&hub).down.len() == 1);
    eventually("the master let the reply go", || {
        replies_of_the_master(&master).is_empty()
    });
    assert_eq!(arrived(&leaf), Vec::<u64>::new());

    let hub = net.restart("h");
    assert_eq!(replies(&hub).down.len(), 1);
    hub.start_polling();
    eventually("the leaf hears", || arrived(&leaf) == [1]);
    eventually("the hub let the reply go", || replies(&hub).is_empty());
    // 다시 시작한 leaf에도 남아 있다.
    assert_eq!(arrived(&net.restart("l")), [1]);
}

#[test]
fn a_reply_waits_in_the_master_while_the_hub_is_down() {
    let (net, master, hub, leaf) = quiet();
    ask(&leaf, "l", json!(1));
    hub.start_polling();
    eventually("the hub took the item", || {
        replies(&hub).routes.contains_key("l")
    });
    super::results::Hop::pull(("m", &master), ("h", &hub)).keep_at_the_master(&master);
    hub.stop_polling();
    net.swap("h", Peer::Down);
    master.handle_changes();
    eventually("the master replied", || {
        replies_of_the_master(&master).down.len() == 1
    });

    let master = net.restart("m");
    assert_eq!(replies_of_the_master(&master).down.len(), 1);
    net.swap("h", Peer::Node(hub));
    let hub = net.restart("h");
    master.start_polling();
    hub.start_polling();
    eventually("the leaf hears", || arrived(&leaf) == [1]);
}
