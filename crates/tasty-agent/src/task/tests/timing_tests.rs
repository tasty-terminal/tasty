use super::*;

/// 시작 0, 끝난 실행 구간이 `spans` 인 끝난 실행.
fn ended(end: u64, spans: &[(u64, u64)]) -> Activity {
    Activity {
        phase: Cow::Borrowed("succeeded"),
        start: 0,
        end: Some(end),
        running: None,
        executed: spans.iter().map(|(l, r)| r - l).sum(),
        unknown_from: None,
        spans: spans.to_vec(),
        created: None,
    }
}

fn parts(t: Timing) -> (u64, u64, u64) {
    assert_eq!(
        t.elapsed_ms,
        t.executing_ms + t.waiting_ms + t.unmeasured_ms
    );
    (t.executing_ms, t.waiting_ms, t.unmeasured_ms)
}

#[test]
fn overlapping_runs_are_counted_once() {
    let runs = [
        ended(40, &[(5, 25), (30, 33)]),
        ended(80, &[(20, 40), (45, 80)]),
    ];
    assert_eq!(parts(Activity::combined(&runs, 0, 100)), (70, 30, 0));
    // 대조: 실행마다 재어 더하면 겹친 만큼 많다.
    let sum: u64 = runs.iter().map(|a| a.timing(100).executing_ms).sum();
    assert_eq!(sum, 78);
    // 범위 밖은 세지 않는다.
    assert_eq!(parts(Activity::combined(&runs, 10, 50)), (35, 5, 0));
    assert_eq!(parts(Activity::combined(&[], 10, 50)), (0, 40, 0));
    assert_eq!(parts(Activity::combined(&runs, 50, 10)), (0, 0, 0));
}

#[test]
fn a_run_still_going_counts_until_the_given_end() {
    let going = Activity {
        end: None,
        running: Some(60),
        ..ended(0, &[(10, 20)])
    };
    assert_eq!(parts(Activity::combined([&going], 0, 100)), (50, 50, 0));
}

#[test]
fn time_without_a_record_is_unmeasured_unless_another_run_was_executing() {
    let unknown = Activity {
        unknown_from: Some(10),
        ..ended(50, &[])
    };
    let retried = Activity {
        start: 70,
        created: Some(60),
        ..ended(90, &[(80, 90)])
    };
    let folded = Activity {
        executed: 15,
        ..ended(120, &[(110, 120)])
    };
    assert_eq!(parts(Activity::combined([&unknown], 0, 50)), (0, 10, 40));
    let busy = ended(30, &[(10, 30)]);
    assert_eq!(
        parts(Activity::combined([&unknown, &busy], 0, 50)),
        (20, 10, 20)
    );
    assert_eq!(parts(Activity::combined([&retried], 50, 100)), (10, 30, 10));
    assert_eq!(parts(Activity::combined([&folded], 0, 120)), (10, 0, 110));
}

#[test]
fn the_spans_survive_the_trip_to_another_machine() {
    let run = ended(40, &[(5, 25)]);
    let wire = serde_json::to_string(&run).unwrap();
    assert_eq!(serde_json::from_str::<Activity>(&wire).unwrap(), run);
}

#[test]
fn a_clock_hands_its_spans_and_the_time_before_a_retry_to_the_activity() {
    let mut clock = Clock::new(100);
    clock.change(true, 110);
    clock.change(false, 130);
    clock.change(true, 150);
    let task: Task = {
        let mut task = crate::task::runs::run_of(
            "tr-timed",
            serde_json::json!({"kind": "run", "command": ["true"]}),
            serde_json::json!({}),
        );
        task.created_at = 40;
        task.attempt = Some(crate::task::attempt::next_attempt(&task, 100));
        task.attempt.as_mut().unwrap().clock = Some(clock);
        task
    };
    let activity = task.activity();
    assert_eq!(
        parts(Activity::combined([&activity], 40, 160)),
        (30, 30, 60)
    );
}
