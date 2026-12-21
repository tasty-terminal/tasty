use super::*;

fn held() -> EditKeyHold<&'static str> {
    let mut hold = EditKeyHold::new("press", EditKey::Paste, true);
    hold.queue_item(LineItem::Event("release", std::time::Instant::now()));
    hold.queue_item(LineItem::Event("next", std::time::Instant::now()));
    hold
}

/// 동작했으면 원래 키를 버리고, 뒤에 온 이벤트는 받은 순서대로 돌려준다.
#[test]
fn acted_consumes_the_key_and_keeps_the_queue_order() {
    let release = held().resolve(Outcome::Acted);
    assert!(release.replay.is_none());
    assert_eq!(release.queued_events(), vec!["release", "next"]);
}

/// 줄 선 이벤트는 받은 때의 도착 시각을 들고 풀린다. 재생이 늦어도 그 시각은 그대로다.
#[test]
fn the_queue_keeps_each_arrival_time() {
    let start = std::time::Instant::now();
    let later = start + std::time::Duration::from_millis(30);
    let mut hold = EditKeyHold::new("press", EditKey::Paste, true);
    hold.queue_item(LineItem::Event("release", start));
    hold.queue_item(LineItem::Event("next", later));
    let release = hold.resolve(Outcome::NotActed);
    assert_eq!(release.replay, Some(("press", EditKey::Paste)));
    assert_eq!(
        release.queued_arrivals(),
        vec![("release", start), ("next", later)]
    );
}

/// 동작하지 않았으면 원래 키를 한 번, 뒤 이벤트보다 먼저 재생한다.
#[test]
fn not_acted_replays_the_key_once_before_the_queue() {
    let release = held().resolve(Outcome::NotActed);
    assert_eq!(release.replay, Some(("press", EditKey::Paste)));
    assert_eq!(release.queued_events(), vec!["release", "next"]);
}

/// 시간 초과는 실행하지 않았음이 보장될 때만 재생하고, 대상이 사라지면 재생하지 않는다.
#[test]
fn timeout_and_lost_target_follow_the_rule() {
    assert!(held().resolve(Outcome::TimedOut).replay.is_some());
    let mut consume = EditKeyHold::new("press", EditKey::Copy, false);
    consume.queue_item(LineItem::Event("next", std::time::Instant::now()));
    let release = consume.resolve(Outcome::TimedOut);
    assert!(release.replay.is_none());
    assert_eq!(release.queued_events(), vec!["next"]);
    let release = held().resolve(Outcome::TargetGone);
    assert!(release.replay.is_none());
    assert_eq!(release.queued_events(), vec!["release", "next"]);
}
