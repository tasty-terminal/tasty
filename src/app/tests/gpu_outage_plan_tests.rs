//! 창을 다시 열어 볼 시각의 정책.
use super::*;

/// 다음 시도 시각까지 기다려 실패시키고, 기다린 시간을 돌려준다.
fn fail_next(plan: &mut OutagePlan, now: &mut Instant) -> (Duration, bool) {
    let at = plan.next_at().expect("a next attempt");
    let waited = at - *now;
    assert!(!plan.due(at - Duration::from_millis(1)) && plan.due(at));
    *now = at;
    (waited, plan.failed(at))
}

#[test]
fn five_quick_attempts_are_followed_by_one_every_thirty_seconds() {
    let mut now = Instant::now();
    let mut plan = OutagePlan::default();
    assert!(!plan.active() && !plan.due(now));
    assert!(!plan.begin(now));
    let waits: Vec<_> = (0..8).map(|_| fail_next(&mut plan, &mut now)).collect();
    let ms: Vec<_> = waits.iter().map(|(wait, _)| wait.as_millis()).collect();
    assert_eq!(ms, [250, 500, 1000, 2000, 4000, 30000, 30000, 30000]);
    // 창 없이 남게 된 다섯 번째 실패만 알린다.
    let told: Vec<_> = waits.iter().map(|(_, told)| *told).collect();
    assert_eq!(
        told,
        [false, false, false, false, true, false, false, false]
    );
    plan.finished(now);
    assert!(!plan.active());
}

#[test]
fn a_fault_during_an_attempt_counts_as_its_failure() {
    let mut now = Instant::now();
    let mut plan = OutagePlan::default();
    plan.begin(now);
    now += RETRY_DELAYS[0];
    assert!(!plan.begin(now));
    assert_eq!(plan.next_at(), Some(now + RETRY_DELAYS[1]));
}

#[test]
fn the_third_fault_soon_after_reopening_skips_the_quick_attempts() {
    let mut now = Instant::now();
    let mut plan = OutagePlan::default();
    for told in [false, false, false, true, false] {
        assert_eq!(plan.begin(now), told);
        now = plan.next_at().unwrap();
        plan.finished(now);
        now += Duration::from_secs(1);
    }
    assert!(!plan.begin(now));
    assert_eq!(plan.next_at(), Some(now + HEADLESS_INTERVAL));

    // 30초를 버티면 처음부터 센다.
    plan.finished(now);
    now += REPEAT_WINDOW;
    plan.begin(now);
    assert_eq!(plan.next_at(), Some(now + RETRY_DELAYS[0]));
}

#[test]
fn moving_the_next_attempt_is_not_a_failure() {
    let now = Instant::now();
    let mut plan = OutagePlan::default();
    plan.move_next(now);
    assert!(!plan.active());
    plan.begin(now);
    plan.move_next(now);
    assert!(plan.due(now));
    plan.failed(now);
    assert_eq!(plan.next_at(), Some(now + RETRY_DELAYS[1]));
}
