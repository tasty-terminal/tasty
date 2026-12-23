//! 도착한 자리에서 시작하고 다른 스레드에서 끝내는 반납의 순서.

use super::*;
use crate::pool::TerminalReturn;

const LONG: Duration = Duration::from_secs(30);

fn terminal() -> Owner {
    Owner::Terminal(process_owner(true))
}

fn begin(f: &Fixture, id: &str) -> TerminalReturn {
    let begun = f.pools.begin_release("slots", id);
    begun.unwrap_or_else(|reason| panic!("not begun: {reason:?}"))
}

/// 시작한 반납은 끝날 때까지 목록에 그 터미널의 것으로 보이고, 그동안 다른 주인에게 가지 않는다.
#[test]
fn a_begun_return_keeps_the_element_from_every_other_owner_until_it_ends() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let before = f.pools.terminal_grant("slots", &held.id);
    let begun = begin(&f, &held.id);
    assert_eq!(f.states("slots")[0].1, ElementState::Assigned);
    assert_eq!(f.pools.terminal_grant("slots", &held.id), before);
    let refs = [HeldRef {
        pool: "slots".into(),
        id: held.id.clone(),
    }];
    assert_eq!(f.pools.hold("asked", &refs), MovedAll::NotHeld(0));
    let build = Owner::task(1, "build", "wt");
    assert_eq!(f.pools.take_given("slots", &held.id, build), Moved::NotHeld);
    assert_eq!(begun.finish(), Ok(()));
    assert!(f.pools.wait_settled(LONG));
    assert_eq!(f.states("slots")[0].1, ElementState::Free);
}

/// 끝내지 못하고 버려진 반납(스레드를 띄우지 못한 경우)은 배정을 그대로 두고, 다시 반납할 수 있다.
#[test]
fn a_return_dropped_before_it_ends_leaves_the_element_with_the_terminal() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let before = f.pools.terminal_grant("slots", &held.id);
    drop(begin(&f, &held.id));
    assert_eq!(f.pools.terminal_grant("slots", &held.id), before);
    let arrived = f.pools.arrived();
    let waited = f
        .pools
        .wait_returns("slots", arrived, Some(Instant::now()), &stop());
    assert_eq!(waited, Ok(()), "nothing is being returned");
    assert_eq!(f.pools.release_terminal("slots", &held.id), Ok(()));
}

/// 배정 요청은 자기보다 먼저 온 반납만 기다린다.
#[test]
fn a_request_waits_for_the_returns_that_arrived_before_it_and_for_no_later_one() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let earlier = f.pools.arrived();
    let begun = begin(&f, &held.id);
    let later = f.pools.arrived();
    let now = || Some(Instant::now());
    let wait = |arrived| f.pools.wait_returns("slots", arrived, now(), &stop());
    assert_eq!(wait(earlier), Ok(()));
    assert_eq!(wait(later), Err(AcquireError::TimedOut));
    let cancelled = stop();
    cancelled.cancel();
    assert_eq!(
        f.pools.wait_returns("slots", later, None, &cancelled),
        Err(AcquireError::Cancelled)
    );
    assert_eq!(begun.finish(), Ok(()));
    assert_eq!(wait(later), Ok(()));
}

/// 시작한 반납을 끝내기 전에 그 surface 가 닫혔다. 요소는 풀로 돌아가고 반납은 된 것이다.
#[test]
fn a_surface_that_closes_before_its_return_ends_gives_the_element_back() {
    for finished in [true, false] {
        let f = fixture();
        f.slots("slots", 1);
        let held = f.take("slots", &surface(4)).expect("an element");
        let begun = begin(&f, &held.id);
        f.pools.surface_closed(4);
        if finished {
            assert_eq!(begun.finish(), Ok(()));
        } else {
            drop(begun);
        }
        assert!(f.pools.wait_settled(LONG));
        assert_eq!(f.states("slots")[0].1, ElementState::Free);
    }
}

/// 반납이 도착했을 때 그 배정은 실행에 넘어가는 중이었다. 넘어간 요소는 반납하지 않는다.
#[test]
fn a_return_that_arrives_while_the_element_moves_to_a_task_does_not_take_it_from_the_task() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let begun = Arc::new(std::sync::Mutex::new(None));
    let (pools, id, slot) = (f.pools.clone(), held.id.clone(), begun.clone());
    f.pools.before_rename(move || {
        let mut slot = slot.lock().expect("the return");
        if slot.is_none() {
            *slot = pools.begin_release("slots", &id).ok();
        }
    });
    let build = Owner::task(1, "build", "wt");
    assert_eq!(
        f.pools.take_given("slots", &held.id, build),
        Moved::Done(held)
    );
    let begun = begun.lock().expect("the return").take();
    let begun = begun.expect("the return arrived during the write");
    assert_eq!(begun.finish(), Err(NotReleased::NotHeld));
    assert_eq!(fixture::holders(&f.pools, "slots"), ["build"]);
}

/// surface 가 닫힌 뒤에 온 배정 요청은 그 반납이 파일을 쓰는 중이어도 돌아온 요소를 받는다.
#[test]
fn a_request_that_arrives_after_a_surface_closes_gets_the_element_it_gives_back() {
    let f = fixture();
    f.slots("slots", 1);
    f.take("slots", &surface(4)).expect("an element");
    // 첫 쓰기를 시험이 쥔다.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(Some(held));
    f.pools.before_rename(move || {
        if let Some(held) = held.lock().expect("the gate").take() {
            held.recv_timeout(LONG).expect("the test lets the write go");
        }
    });
    f.pools.surface_closed(4);
    let arrived = f.pools.arrived();
    let now = Some(Instant::now());
    assert_eq!(
        f.pools.wait_returns("slots", arrived, now, &stop()),
        Err(AcquireError::TimedOut),
        "the return is not over while the record is written"
    );
    release.send(()).expect("the write waits");
    assert_eq!(
        f.pools.wait_returns("slots", arrived, None, &stop()),
        Ok(())
    );
    f.take("slots", &surface(5)).expect("the element came back");
}

/// 메인 루프에서 닫힌 surface 의 반납은 메인 루프 스레드에서 파일을 쓰지 않는다. 쓰지 못해도 요소는 돌아온다.
#[test]
fn a_surface_that_closes_on_the_main_loop_is_written_by_another_thread() {
    let f = fixture();
    f.slots("slots", 2);
    f.take("slots", &surface(4)).expect("an element");
    f.take("slots", &surface(4)).expect("the other element");
    let writers = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = writers.clone();
    f.pools.before_rename(move || {
        let on_loop = tasty_utils::loop_thread::is_marked();
        seen.lock().expect("the writers").push(on_loop);
    });
    let pools = f.pools.clone();
    std::thread::spawn(move || {
        tasty_utils::loop_thread::mark();
        pools.surface_closed(4);
    })
    .join()
    .expect("no wait on the main loop");
    assert!(f.pools.wait_settled(LONG));
    let writers = writers.lock().expect("the writers");
    assert!(!writers.is_empty(), "the record was written");
    assert!(!writers.contains(&true), "written on the main loop");
    let states = f.states("slots");
    assert!(states.iter().all(|(_, s)| *s == ElementState::Free));
}

/// 닫힌 surface 의 반납을 쓰기 전에 호스트가 끝났다. 다시 뜬 호스트는 그 배정을 되살리지 않는다.
#[test]
fn a_host_that_ends_before_the_return_of_a_closed_surface_is_written_does_not_restore_it() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &surface(4)).expect("an element");
    let begun = f.pools.begin_surface_returns(4);
    assert_eq!(begun.len(), 1);
    let record = std::fs::read_to_string(assignments_file(&f)).expect("the record");
    assert!(record.contains(&held.id), "still in the record: {record}");
    let again = PoolManager::new();
    again.set_dir(f.dir.path().to_path_buf());
    assert_eq!(again.terminal_grant("slots", &held.id), None);
}

/// 반납을 쓰지 못한 뒤 실행이 그 요소를 확보하기 시작했다. 앞 반납의 뒷정리는 그 확보의 표시를 지우지 않고,
/// 다시 온 반납은 실행의 것이 된 요소를 돌려주지 않는다.
#[test]
fn a_return_that_was_not_written_does_not_undo_the_hold_that_came_after_it() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let mut first = begin(&f, &held.id);
    let record = assignments_file(&f);
    std::fs::remove_file(&record).expect("the record removed");
    std::fs::create_dir(&record).expect("a folder in its place");
    assert_eq!(first.write(), Err(NotReleased::NotSaved));
    std::fs::remove_dir(&record).expect("the folder removed");
    // 확보가 파일을 쓰는 동안 앞 반납이 버려지고 터미널이 다시 반납한다.
    let first = std::sync::Mutex::new(Some(first));
    let again = Arc::new(std::sync::Mutex::new(None));
    let (pools, id, slot) = (f.pools.clone(), held.id.clone(), again.clone());
    f.pools.before_rename(move || {
        if let Some(first) = first.lock().expect("the return").take() {
            drop(first);
            *slot.lock().expect("the second return") = pools.begin_release("slots", &id).ok();
        }
    });
    let refs = [HeldRef {
        pool: "slots".into(),
        id: held.id,
    }];
    assert_eq!(f.pools.hold("asked", &refs), MovedAll::Done);
    let again = again.lock().expect("the second return").take();
    let again = again.expect("it arrived during the write");
    assert_eq!(again.finish(), Err(NotReleased::NotHeld));
    assert_eq!(f.pools.holders(), ["asked"]);
    assert_eq!(f.states("slots")[0].1, ElementState::Assigned);
}

/// 쓰지 못한 반납을 기다리던 배정 요청은 깨어난다.
#[test]
fn a_request_goes_on_when_the_return_before_it_was_not_written() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &terminal()).expect("an element");
    let begun = begin(&f, &held.id);
    let (pools, arrived) = (f.pools.clone(), f.pools.arrived());
    let waiting = std::thread::spawn(move || {
        let deadline = Some(Instant::now() + LONG);
        pools.wait_returns("slots", arrived, deadline, &stop())
    });
    let record = assignments_file(&f);
    std::fs::remove_file(&record).expect("the record removed");
    std::fs::create_dir(&record).expect("a folder in its place");
    assert_eq!(begun.finish(), Err(NotReleased::NotSaved));
    assert_eq!(waiting.join().expect("the waiting thread"), Ok(()));
}

/// 반납하는 중이거나 surface 가 닫힌 배정은 계속 쥘 배정이 아니다. 목록에는 그 터미널의 것으로 남는다.
#[test]
fn an_assignment_that_is_about_to_end_is_not_a_lasting_one() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &surface(4)).expect("an element");
    let shown = || f.pools.terminal_grant("slots", &held.id);
    let lasting = || f.pools.lasting_grant("slots", &held.id);
    let before = shown();
    assert!(before.is_some());
    assert_eq!(lasting(), before);
    let begun = begin(&f, &held.id);
    assert_eq!((shown(), lasting()), (before.clone(), None));
    drop(begun);
    assert_eq!(lasting(), before);
    // 닫힘도 파일을 쓰기 전부터 그렇다.
    let closing = f.pools.begin_surface_returns(4);
    assert_eq!((shown(), lasting()), (before, None));
    drop(closing);
    assert!(f.pools.wait_settled(LONG));
    assert_eq!(f.states("slots")[0].1, ElementState::Free);
}

/// 확보가 파일을 쓰는 동안 surface 가 닫혔다. 아직 그 터미널의 것으로 보여도 계속 쥘 배정이 아니다.
#[test]
fn an_assignment_whose_surface_closes_while_it_moves_is_not_a_lasting_one() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f.take("slots", &surface(4)).expect("an element");
    let seen = Arc::new(std::sync::Mutex::new(None));
    let (pools, id, slot) = (f.pools.clone(), held.id.clone(), seen.clone());
    f.pools.before_rename(move || {
        let mut slot = slot.lock().expect("the grants");
        if slot.is_none() {
            let before = pools.lasting_grant("slots", &id).is_some();
            pools.surface_closed(4);
            *slot = Some((before, pools.lasting_grant("slots", &id).is_some()));
        }
    });
    let refs = [HeldRef {
        pool: "slots".into(),
        id: held.id,
    }];
    f.pools.hold("asked", &refs);
    assert_eq!(*seen.lock().expect("the grants"), Some((true, false)));
}
