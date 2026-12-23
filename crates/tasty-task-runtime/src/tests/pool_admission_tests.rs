//! 터미널이 쥔 요소를 이름 하나로 확보하고, 실행이 받아 가거나 되돌리는 동안의 배정과 파일의 일치. 호스트가 멈춘
//! 것은 같은 폴더를 읽는 새 관리자로 만든다.

use super::*;

const TASK: &str = "tr-build";
const HOLDER: &str = "asked-1";

fn plan_task() -> Owner {
    Owner::task(1, TASK, "tree")
}

fn at_slots(element: &PoolElement) -> HeldRef {
    HeldRef {
        pool: "slots".into(),
        id: element.id.clone(),
    }
}

/// 살아 있는 터미널이 요소를 받고, [`HOLDER`] 가 그것을 확보했다. (요소, 터미널이 받았던 배정)을 돌려준다.
fn held_from_a_terminal(f: &Fixture) -> (PoolElement, (Owner, u64)) {
    let terminal = Owner::Terminal(process_owner(true));
    let held = f.take("slots", &terminal).expect("an element");
    let before = f
        .pools
        .terminal_grant("slots", &held.id)
        .expect("the terminal's assignment");
    assert_eq!(f.pools.hold(HOLDER, &[at_slots(&held)]), MovedAll::Done);
    (held, before)
}

#[test]
fn undoing_a_hold_gives_the_terminal_back_the_very_assignment_it_had() {
    let f = fixture();
    f.slots("slots", 1);
    let (held, before) = held_from_a_terminal(&f);
    assert_eq!(f.pools.terminal_grant("slots", &held.id), None);
    assert_eq!(f.pools.holders(), [HOLDER]);
    // 다른 이름으로는 되돌리지 못한다.
    f.pools.undo_hold("asked-2");
    assert_eq!(f.pools.holders(), [HOLDER]);
    f.pools.undo_hold(HOLDER);
    assert!(f.pools.holders().is_empty());
    // 주인뿐 아니라 배정의 시각도 같다. 처음 받을 때의 멱등 키로 물으면 같은 배정으로 답한다.
    assert_eq!(
        f.pools.terminal_grant("slots", &held.id),
        Some(before.clone())
    );
    assert_eq!(
        restarted(&f).terminal_grant("slots", &held.id),
        Some(before)
    );
}

/// 확보는 호스트가 다시 떠도 남는다. 확보한 쪽은 남은 이름을 찾아 되돌리거나 풀에 돌려준다.
#[test]
fn a_hold_survives_a_host_stop_and_can_then_be_undone_or_ended() {
    let f = fixture();
    f.slots("slots", 1);
    let (held, before) = held_from_a_terminal(&f);
    let again = restarted(&f);
    assert_eq!(again.holders(), [HOLDER]);
    assert_eq!(again.terminal_grant("slots", &held.id), None);
    assert!(again.held_by_tasks(None).is_empty());
    assert_eq!(
        again.acquire("slots", &surface(9), None, None, None, &stop()),
        Err(AcquireError::Unavailable)
    );
    again.undo_hold(HOLDER);
    assert_eq!(again.terminal_grant("slots", &held.id), Some(before));

    assert_eq!(again.hold(HOLDER, &[at_slots(&held)]), MovedAll::Done);
    let ending = restarted(&f);
    assert_eq!(ending.end_hold(HOLDER), Ok(()));
    assert!(ending.wait_settled(SETTLE));
    assert!(ending.holders().is_empty());
    assert_eq!(taken(&ending, "slots"), 0);
    // 남은 것이 없는 이름은 아무 일도 하지 않는다.
    assert_eq!(ending.end_hold(HOLDER), Ok(()));
}

#[test]
fn a_held_element_given_to_a_task_is_an_ordinary_task_element_after_a_restart() {
    let f = fixture();
    f.slots("slots", 1);
    let (held, _) = held_from_a_terminal(&f);
    assert!(done(&f.pools.take_given("slots", &held.id, plan_task())));
    // 받아 간 뒤에는 확보한 이름의 것이 아니다. 되돌리거나 끝내도 실행의 것 그대로다.
    f.pools.undo_hold(HOLDER);
    assert_eq!(f.pools.end_hold(HOLDER), Ok(()));
    let again = restarted(&f);
    assert_eq!(fixture::holders(&again, "slots"), [TASK]);
    assert!(again.holders().is_empty());
    assert_eq!(again.terminal_grant("slots", &held.id), None);
    assert_eq!(again.release_task(1, TASK).len(), 1);
}

/// 풀에 돌려준 것을 파일에 적지 못하면 확보한 채로 남고, 다시 부르면 끝난다.
#[test]
fn ending_a_hold_that_cannot_be_written_leaves_it_held() {
    let f = fixture();
    f.slots("slots", 1);
    held_from_a_terminal(&f);
    block_writes(&f);
    assert_eq!(f.pools.end_hold(HOLDER), Err(NotReleased::NotSaved));
    assert_eq!(f.pools.holders(), [HOLDER]);
    allow_writes(&f);
    assert_eq!(f.pools.end_hold(HOLDER), Ok(()));
    assert!(f.pools.wait_settled(SETTLE));
    assert!(f.pools.holders().is_empty());
    assert_eq!(taken(&restarted(&f), "slots"), 0);
}

/// 다시 뜬 호스트는 배정 표를 읽는 그 자리에서 되살린 터미널 배정을 살피기 시작한다. 그 뒤 풀 요청이나 러너가
/// 없어도 사용 시간이 다한 배정이 돌아온다.
#[test]
fn a_restarted_host_returns_a_restored_assignment_whose_time_ends_without_any_request() {
    let (f, time) = timed_fixture();
    f.slots("slots", 1);
    let brief = Owner::Terminal(TerminalOwner {
        for_ms: Some(700),
        ..process_owner(true)
    });
    use tasty_utils::local_path::LocalPathExt as _;

    let element = f.take("slots", &brief).expect("an element");
    // 다시 뜬 호스트는 그 폴더의 사본을 본다. 앞 관리자가 같은 파일을 정리해 주지 않는다.
    let copy = tempfile::tempdir().expect("a temp dir");
    for entry in std::fs::read_dir(f.dir.path()).expect("the pool folder") {
        let entry = entry.expect("an entry");
        std::fs::copy(entry.path(), copy.path().join_local(entry.file_name())).expect("a copy");
    }
    let record = copy.path().join_local(".assignments.json");
    let named = |path: &std::path::Path| {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .contains(&format!("\"{}\"", element.id))
    };
    assert!(named(&record), "the record names the element");
    let again = time.manager(copy.path());
    again.watch_restored();
    time.advance(700);
    // 그 뒤로 이 관리자에는 아무 요청도 하지 않는다. 파일만 본다.
    let mut gone = false;
    for _ in 0..600 {
        gone = !named(&record);
        if gone {
            break;
        }
        pause(10);
    }
    assert!(gone, "the record still names the element");
}

#[cfg(unix)]
#[test]
fn an_assignment_refused_after_it_was_written_is_out_of_the_record_before_the_answer() {
    use tasty_utils::local_path::LocalPathExt as _;

    let f = fixture();
    let scripts = super::super::scripted::Scripts::new(&f, &["w1"]);
    // 반납 뒤 정리(삭제 판정)의 읽기가 오래 걸리는 풀. 정리가 끝나기를 기다리면 답이 늦는다.
    let read = scripts.sh(concat!(
        "if [ -e \"$D/slow\" ]; then sleep 3; fi; ",
        "printf '[{\"id\":\"w1\",\"value\":\"/w1\"}]'"
    ));
    f.define(json!({"name": "wt", "read": read, "delete": scripts.delete(), "baseline": 1}));
    let slow = f.dir.path().join_local("elements").join_local("slow");
    at_write(&f, 1, move || {
        std::fs::write(&slow, "").expect("the slow mark");
        pause(400);
    });
    let ticket = f.pools.enqueue("wt");
    let deadline = std::time::Instant::now() + Duration::from_millis(250);
    let terminal = Owner::Terminal(process_owner(true));
    let got = f
        .pools
        .acquire("wt", &terminal, None, Some(ticket), Some(deadline), &stop());
    assert_eq!(got, Err(AcquireError::TimedOut));
    // 답이 온 지금 정리는 아직 돌고 있다. 그래도 파일에는 그 배정이 없어, 여기서 호스트가 다시 떠도 살아 있는
    // 그 셸의 것으로 되살아나지 않는다.
    assert!(
        !f.pools.wait_settled(Duration::from_millis(1)),
        "the cleanup is still running"
    );
    assert_eq!(restarted(&f).terminal_grant("wt", "w1"), None);
    assert!(f.pools.wait_settled(SETTLE));
}

#[test]
fn the_list_shows_no_owner_before_the_assignment_is_written_and_none_that_is_not_in_the_record() {
    let f = fixture();
    f.slots("slots", 2);
    // 첫 쓰기 도중: 준비 중으로만 보이고 주인과 시각은 없다.
    let seen = Arc::new(std::sync::Mutex::new(None));
    let (pools, at) = (f.pools.clone(), seen.clone());
    at_write(&f, 1, move || {
        let view = pools.list(Some("slots")).expect("a list").remove(0);
        *at.lock().expect("the note") = Some(view.elements[0].clone());
    });
    let terminal = Owner::Terminal(process_owner(true));
    let held = f.take("slots", &terminal).expect("an element");
    let during = seen.lock().expect("the note").clone().expect("a view");
    assert_eq!(during.state, ElementState::Preparing);
    assert_eq!((during.owner, during.since_ms), (None, None));
    let shown = |pools: &PoolManager, id: &str| {
        let view = pools.list(Some("slots")).expect("a list").remove(0);
        let e = view
            .elements
            .into_iter()
            .find(|e| e.id == id)
            .expect("the element");
        (e.state, e.owner, e.since_ms)
    };
    let (owner, since) = f.pools.terminal_grant("slots", &held.id).expect("a grant");
    let filed = (ElementState::Assigned, Some(owner.view()), Some(since));
    assert_eq!(shown(&f.pools, &held.id), filed);
    // 확보한 이름은 파일에 적힌 그대로 보인다.
    assert_eq!(f.pools.hold(HOLDER, &[at_slots(&held)]), MovedAll::Done);
    let (state, owner, _) = shown(&f.pools, &held.id);
    assert_eq!(state, ElementState::Assigned);
    assert_eq!(owner, Some(json!({"kind": "held", "holder": HOLDER})));
}

/// 사용 시간이 다한 배정은 아무도 가져가지 못한다. 그 전에 확보한 것은 터미널의 시간이 다해도 실행이 받아 가고,
/// 되돌리면 끝난 터미널이 아니라 풀로 간다.
#[test]
fn an_assignment_whose_use_time_ran_out_is_handed_to_nobody_unless_it_was_held_before() {
    let (f, time) = timed_fixture();
    f.slots("slots", 3);
    let brief = || {
        Owner::Terminal(TerminalOwner {
            for_ms: Some(120),
            ..process_owner(true)
        })
    };
    let given = f.take("slots", &brief()).expect("an element");
    let undone = f.take("slots", &brief()).expect("a second element");
    assert_eq!(f.pools.hold(HOLDER, &[at_slots(&given)]), MovedAll::Done);
    assert_eq!(
        f.pools.hold("asked-2", &[at_slots(&undone)]),
        MovedAll::Done
    );
    // 만료됐지만 주기 점검이 아직 반납하지 않은 배정.
    let lapsed = f.take("slots", &brief()).expect("the last element");
    time.advance(160);
    assert_eq!(
        f.pools.take_given("slots", &lapsed.id, plan_task()),
        Moved::NotHeld
    );
    assert_eq!(
        f.pools.hold("asked-3", &[at_slots(&lapsed)]),
        MovedAll::NotHeld(0)
    );
    assert!(f.pools.held_by_tasks(None).is_empty());
    assert!(done(&f.pools.take_given("slots", &given.id, plan_task())));
    f.pools.undo_hold("asked-2");
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(f.pools.terminal_grant("slots", &undone.id), None);
    assert_eq!(f.pools.holders(), Vec::<String>::new());
}

/// 확보한 뒤에 그 surface 가 닫혔다. 확보는 그대로이고, 물리면 닫힌 터미널이 아니라 풀로 간다. 호스트가 다시
/// 떠도 같다.
#[test]
fn a_hold_outlives_its_terminal_and_is_then_undone_into_the_pool() {
    for restart in [false, true] {
        let f = fixture();
        f.slots("slots", 1);
        let held = f.take("slots", &surface(3)).expect("an element");
        assert_eq!(f.pools.hold(HOLDER, &[at_slots(&held)]), MovedAll::Done);
        f.pools.surface_closed(3);
        let pools = if restart {
            restarted(&f)
        } else {
            f.pools.clone()
        };
        assert_eq!(pools.holders(), [HOLDER], "restart {restart}");
        pools.undo_hold(HOLDER);
        assert!(pools.wait_settled(SETTLE));
        assert_eq!(pools.terminal_grant("slots", &held.id), None);
        assert_eq!(taken(&pools, "slots"), 0, "restart {restart}");
    }
}

/// 파일의 이름을 바꾼 뒤에 사용 시간이 다했다. 파일에 적힌 것이 사실이다. 넘긴 것으로 남고, 그 자리에서
/// 호스트가 멈췄다가 다시 떠도 같다. 이름을 바꾼 뒤에 다시 판정해 되돌리면, 되돌려 쓰기 전에 멈춘 호스트는
/// 메모리가 거절한 주인을 되살린다.
#[test]
fn a_move_that_was_written_stands_when_the_use_time_runs_out_during_the_write() {
    let (f, time) = timed_fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        for_ms: Some(150),
        ..process_owner(true)
    });
    let held = f.take("slots", &terminal).expect("an element");
    // 쓰기 직후(되돌려 쓸 틈이 있기 전)에 멈춘 호스트가 읽을 파일을 본다.
    let at_stop = Arc::new(std::sync::Mutex::new(None));
    let (dir, seen) = (f.dir.path().to_path_buf(), at_stop.clone());
    at_write(&f, 1, move || {
        time.advance(300);
        let again = time.manager(&dir);
        *seen.lock().expect("the view") = Some(again.held_by_tasks(None).len());
    });
    assert!(done(&f.pools.take_given("slots", &held.id, plan_task())));
    assert_eq!(f.pools.held_by_tasks(None).len(), 1);
    assert_eq!(*at_stop.lock().expect("the view"), Some(1));
    assert_eq!(
        restarted(&f).held_by_tasks(None).len(),
        1,
        "memory and the record name the same owner"
    );
}

/// 임시 파일을 쓰는 동안(이름을 바꾸기 전에) 사용 시간이 다했다. 이름을 바꾸지 않으므로 파일은 그대로이고,
/// 넘기지 않는다. 메모리도 파일도 그 task 를 주인으로 적지 않는다.
#[test]
fn a_use_time_that_runs_out_before_the_record_is_replaced_stops_the_move() {
    let (f, time) = timed_fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        for_ms: Some(150),
        ..process_owner(true)
    });
    let held = f.take("slots", &terminal).expect("an element");
    let record = std::fs::read(assignments_file(&f)).expect("the record");
    f.pools.before_rename(move || time.advance(300));
    assert_eq!(
        f.pools.take_given("slots", &held.id, plan_task()),
        Moved::NotHeld
    );
    f.pools.before_rename(|| {});
    assert!(f.pools.held_by_tasks(None).is_empty());
    // 그 자리에서 멈춘 호스트가 읽을 파일: 넘기기 전 그대로다.
    let after = std::fs::read(assignments_file(&f)).unwrap_or_default();
    assert!(
        restarted(&f).held_by_tasks(None).is_empty(),
        "the record does not name the task"
    );
    // 그 사이 살피는 스레드가 만료된 배정을 반납해 파일에서 지웠을 수는 있다. 그 밖의 변화는 없다.
    assert!(
        after == record || !String::from_utf8_lossy(&after).contains(&held.id),
        "the record was not rewritten with a new owner"
    );
}

/// 여럿을 확보하는 쓰기도 같다. 쓰는 동안 하나의 배정이 끝나면 하나도 확보하지 않는다.
#[test]
fn a_use_time_that_runs_out_before_the_record_is_replaced_stops_the_whole_hold() {
    let (f, time) = timed_fixture();
    f.slots("slots", 2);
    let lasting = f
        .take("slots", &Owner::Terminal(process_owner(true)))
        .expect("an element");
    let brief = Owner::Terminal(TerminalOwner {
        for_ms: Some(150),
        ..process_owner(true)
    });
    let held = f.take("slots", &brief).expect("the other element");
    f.pools.before_rename(move || time.advance(300));
    let refs = [at_slots(&lasting), at_slots(&held)];
    assert_eq!(f.pools.hold(HOLDER, &refs), MovedAll::NotHeld(1));
    f.pools.before_rename(|| {});
    assert!(f.pools.holders().is_empty());
    assert!(restarted(&f).holders().is_empty());
    assert!(f.pools.terminal_grant("slots", &lasting.id).is_some());
}

/// 이미 사용 시간이 다한 배정은 쓰기 전에 걸러져 파일을 건드리지 않는다.
#[test]
fn a_lapsed_assignment_is_refused_before_anything_is_written() {
    let (f, time) = timed_fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        for_ms: Some(40),
        ..process_owner(true)
    });
    let held = f.take("slots", &terminal).expect("an element");
    time.advance(90);
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = writes.clone();
    f.pools.after_write(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let moved = f.pools.take_given("slots", &held.id, plan_task());
    let written = writes.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(moved, Moved::NotHeld);
    assert_eq!(written, 0, "the refusal wrote nothing");
}

/// 여럿은 한 번의 쓰기로 확보한다. 일부만 확보한 파일이 생기지 않는다.
#[test]
fn several_elements_are_held_in_one_write() {
    let f = fixture();
    f.slots("slots", 2);
    let terminal = Owner::Terminal(process_owner(true));
    let refs = [(); 2].map(|()| at_slots(&f.take("slots", &terminal).expect("an element")));
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = writes.clone();
    f.pools.after_write(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(f.pools.hold(HOLDER, &refs), MovedAll::Done);
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(f.pools.holders(), [HOLDER]);
    let again = restarted(&f);
    assert_eq!(again.holders(), [HOLDER]);
    assert_eq!(taken(&again, "slots"), 2);
}

/// 쓰지 못하면 하나도 확보하지 않는다. 요소는 터미널이 받았던 배정 그대로다.
#[test]
fn elements_whose_hold_cannot_be_written_all_stay_with_their_terminal() {
    let f = fixture();
    f.slots("slots", 2);
    let terminal = Owner::Terminal(process_owner(true));
    let elements = [(); 2].map(|()| f.take("slots", &terminal).expect("an element"));
    let grants = || {
        elements
            .iter()
            .map(|e| f.pools.terminal_grant("slots", &e.id))
            .collect::<Vec<_>>()
    };
    let before = grants();
    assert!(before.iter().all(Option::is_some));
    block_writes(&f);
    let refs = elements.each_ref().map(at_slots);
    assert_eq!(f.pools.hold(HOLDER, &refs), MovedAll::NotSaved);
    assert!(f.pools.holders().is_empty());
    assert_eq!(grants(), before);
    allow_writes(&f);
}

/// 하나라도 터미널의 배정이 끝났거나 터미널의 것이 아니면 하나도 확보하지 않고, 어느 것인지 알린다.
#[test]
fn one_element_no_terminal_holds_stops_the_whole_hold() {
    let (f, time) = timed_fixture();
    f.slots("slots", 3);
    let lasting = f
        .take("slots", &Owner::Terminal(process_owner(true)))
        .expect("an element");
    let brief = Owner::Terminal(TerminalOwner {
        for_ms: Some(60),
        ..process_owner(true)
    });
    let lapsed = f.take("slots", &brief).expect("a second element");
    let running = f.take("slots", &plan_task()).expect("the last element");
    time.advance(120);
    for other in [&lapsed, &running] {
        let refs = [at_slots(&lasting), at_slots(other)];
        assert_eq!(f.pools.hold(HOLDER, &refs), MovedAll::NotHeld(1));
    }
    assert!(f.pools.holders().is_empty());
    assert!(restarted(&f).holders().is_empty());
    assert!(f.pools.terminal_grant("slots", &lasting.id).is_some());
    assert_eq!(
        fixture::holders(&f.pools, "slots")
            .last()
            .map(String::as_str),
        Some(TASK)
    );
}

/// 받은 요소의 사용 시간은 드러낸 때부터 다시 세어 파일에 고쳐 쓴다. 고쳐 쓰는 동안에도 메모리가 보이는 시각은
/// 파일에 적힌 시각보다 늦지 않다. 늦은 시각을 먼저 보이면, 고쳐 쓰기 전에 멈춘 호스트는 파일의 이른 시각에
/// 요소를 풀어 보인 시간 안에 다른 요청에 내줄 수 있다.
#[test]
fn memory_never_shows_a_use_time_later_than_the_one_in_the_record() {
    let f = fixture();
    f.slots("slots", 1);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (pools, dir, at) = (f.pools.clone(), f.dir.path().to_path_buf(), seen.clone());
    let expiry = |grant: Option<(Owner, u64)>| match grant {
        Some((Owner::Terminal(t), _)) => t.expires_at_ms,
        _ => None,
    };
    let writes = std::sync::atomic::AtomicUsize::new(0);
    f.pools.after_write(move || {
        // 첫 쓰기를 늦춰 다시 센 시각이 처음 적은 시각과 달라지게 한다.
        if writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            pause(60);
        }
        let again = PoolManager::new();
        again.set_dir(dir.clone());
        let filed = expiry(again.terminal_grant("slots", "e1"));
        let shown = expiry(pools.terminal_grant("slots", "e1"));
        at.lock().expect("the views").push((shown, filed));
    });
    let owner = Owner::Terminal(TerminalOwner {
        for_ms: Some(60_000),
        ..process_owner(true)
    });
    let grant = f
        .pools
        .acquire_grant("slots", &owner, None, None, None, &stop())
        .expect("a grant");
    let seen = seen.lock().expect("the views").clone();
    assert_eq!(seen.len(), 2, "the first write and the corrected one");
    for (shown, filed) in &seen {
        if let Some(shown) = shown {
            assert!(filed.is_some_and(|filed| *shown <= filed), "{seen:?}");
        }
    }
    let (first, corrected) = (seen[0].1, seen[1].1);
    assert!(
        corrected > first,
        "the use time was counted again: {seen:?}"
    );
    // 답과 메모리와 파일이 다시 센 시각으로 같다.
    let answered = expiry(Some((grant.owner.clone(), grant.since_ms)));
    assert_eq!(answered, corrected);
    assert_eq!(
        restarted(&f).terminal_grant("slots", &grant.element.id),
        Some((grant.owner, grant.since_ms))
    );
}

/// 다시 센 사용 시간을 파일에 쓰지 못했다. 답은 파일에 적힌 시각(쓰기 직전부터 센 것)으로 나간다. 더 늦은
/// 시각으로 답하면 다시 뜬 호스트가 파일의 시각에 요소를 풀어, 답이 보장한 시간 안에 다른 요청에 내줄 수 있다.
#[test]
fn the_answer_carries_the_use_time_in_the_record_when_the_corrected_one_cannot_be_written() {
    let f = fixture();
    f.slots("slots", 1);
    // 첫 쓰기 뒤에 파일을 따로 두고 쓰기를 막는다. 두 번째 쓰기(다시 센 시각)가 실패한다.
    let first = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (path, at) = (assignments_file(&f), first.clone());
    at_write(&f, 1, move || {
        *at.lock().expect("the copy") = std::fs::read(&path).expect("the record");
        std::fs::remove_file(&path).expect("the file removed");
        std::fs::create_dir(&path).expect("a folder in its place");
        pause(200);
    });
    let owner = Owner::Terminal(TerminalOwner {
        for_ms: Some(60_000),
        ..process_owner(true)
    });
    let grant = f
        .pools
        .acquire_grant("slots", &owner, None, None, None, &stop())
        .expect("a grant");
    assert_eq!(
        f.pools.terminal_grant("slots", &grant.element.id),
        Some((grant.owner.clone(), grant.since_ms))
    );
    // 호스트가 멈췄다. 파일은 첫 쓰기의 것이다.
    allow_writes(&f);
    std::fs::write(assignments_file(&f), &*first.lock().expect("the copy"))
        .expect("the first record put back");
    assert_eq!(
        restarted(&f).terminal_grant("slots", &grant.element.id),
        Some((grant.owner.clone(), grant.since_ms)),
        "the answer promises no more than the record"
    );
}

#[cfg(unix)]
#[test]
fn a_request_that_runs_no_script_takes_nothing_from_a_pool_that_became_scripted() {
    let f = fixture();
    f.slots("wt", 1);
    assert!(!f.pools.runs_scripts("wt").expect("the definition"));
    // 스크립트를 쓰지 않는다고 본 뒤에 정의가 스크립트를 쓰도록 바뀌었다.
    let scripts = super::super::scripted::Scripts::new(&f, &["w1"]);
    let read = scripts.sh("echo read >> \"$LOG\"; printf '[{\"id\":\"w1\",\"value\":\"/w1\"}]'");
    f.define(json!({"name": "wt", "read": read}));
    let owner = Owner::task(1, "t-1", "wt");
    assert_eq!(
        f.pools.acquire_now("wt", &owner, None, false, &stop()),
        Err(AcquireError::Scripted)
    );
    assert_eq!(scripts.log(), "", "no script ran");
    assert_eq!(f.pools.generation("wt"), 0);
    // 스크립트를 실행해도 되는 요청은 받는다.
    assert!(
        f.pools
            .acquire_now("wt", &owner, None, true, &stop())
            .is_ok()
    );
    assert_eq!(scripts.log(), "read\n");
}
