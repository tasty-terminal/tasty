//! 배정을 확정하고 주인을 바꾸는 순서: 파일에 먼저 쓰고, 쓴 것만 드러낸다.

use super::*;

/// 배정 표 파일 자리에 폴더를 둬서 쓰지 못하게 한다.
fn block_writes(f: &Fixture) {
    let path = assignments_file(f);
    if path.is_file() {
        std::fs::remove_file(&path).expect("the file removed");
    }
    std::fs::create_dir(&path).expect("a folder in its place");
}

fn allow_writes(f: &Fixture) {
    std::fs::remove_dir(assignments_file(f)).expect("the folder removed");
}

fn restarted(f: &Fixture) -> PoolManager {
    let pools = PoolManager::new();
    pools.set_dir(f.dir.path().to_path_buf());
    pools
}

#[test]
fn a_change_of_owner_that_cannot_be_saved_leaves_the_element_with_its_owner_and_works_later() {
    let f = fixture();
    f.slots("slots", 1);
    let build = Owner::task(1, "build", "wt");
    let clean = Owner::task(1, "clean", "wt");
    let element = f.take("slots", &build).expect("the element");
    block_writes(&f);
    assert_eq!(
        f.pools
            .try_transfer("slots", &element.id, &build, clean.clone()),
        Moved::NotSaved
    );
    // 주인은 그대로고, 그 주인의 것으로 계속 보인다. 쥐지 않은 주인이라는 답과는 다르다.
    assert_eq!(fixture::holders(&f.pools, "slots"), ["build"]);
    assert_eq!(
        f.pools
            .try_transfer("slots", &element.id, &clean, build.clone()),
        Moved::NotHeld
    );
    allow_writes(&f);
    assert_eq!(
        f.pools
            .try_transfer("slots", &element.id, &build, clean.clone()),
        Moved::Done(element.clone())
    );
    assert_eq!(fixture::holders(&f.pools, "slots"), ["clean"]);
    assert_eq!(fixture::holders(&restarted(&f), "slots"), ["clean"]);
}

#[test]
fn a_terminal_keeps_its_element_when_the_move_to_a_task_cannot_be_saved() {
    let f = fixture();
    f.slots("slots", 1);
    let held = f
        .take(
            "slots",
            &Owner::Terminal(TerminalOwner {
                surface_id: Some(3),
                ..process_owner(true)
            }),
        )
        .expect("an element");
    block_writes(&f);
    let to = Owner::task(1, "t-1", "wt");
    assert_eq!(
        f.pools
            .try_take_from_terminal("slots", &held.id, to.clone()),
        Moved::NotSaved
    );
    assert!(f.pools.terminal_owner_of("slots", &held.id).is_some());
    assert!(f.pools.held_by_tasks(None).is_empty());
    allow_writes(&f);
    assert_eq!(
        f.pools.try_take_from_terminal("slots", &held.id, to),
        Moved::Done(held)
    );
    assert_eq!(fixture::holders(&f.pools, "slots"), ["t-1"]);
}

#[test]
fn a_failed_save_takes_no_other_assignment_out_of_the_record() {
    let f = fixture();
    f.slots("slots", 3);
    let first = f.take("slots", &Owner::task(1, "t-1", "wt")).expect("one");
    f.take("slots", &Owner::task(1, "t-2", "wt")).expect("two");
    let before = std::fs::read_to_string(assignments_file(&f)).expect("the record");
    // 새 배정을 적지 못했다. 파일은 앞의 두 배정을 그대로 담고 있다.
    assert!(before.contains("t-1") && before.contains("t-2"), "{before}");
    block_writes(&f);
    assert!(matches!(
        f.take("slots", &Owner::task(1, "t-3", "wt")),
        Err(AcquireError::Store(_))
    ));
    assert!(f.pools.wait_settled(SETTLE));
    let mut holders = fixture::holders(&f.pools, "slots");
    holders.sort();
    assert_eq!(holders, ["t-1", "t-2"]);
    // 다시 쓸 수 있게 된 뒤의 첫 쓰기가 표 전체를 적는다.
    allow_writes(&f);
    assert!(f.pools.transfer(
        "slots",
        &first.id,
        &Owner::task(1, "t-1", "wt"),
        Owner::task(1, "t-9", "wt")
    ));
    let mut after = fixture::holders(&restarted(&f), "slots");
    after.sort();
    assert_eq!(after, ["t-2", "t-9"]);
}

#[test]
fn every_assignment_gets_its_own_time_even_for_the_same_element_and_terminal() {
    let f = fixture();
    f.slots("slots", 1);
    let owner = surface(4);
    let element = f.take("slots", &owner).expect("the element");
    let (_, first) = f
        .pools
        .terminal_grant("slots", &element.id)
        .expect("the grant");
    f.pools
        .release("slots", &element.id, &owner)
        .expect("its own element");
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(f.pools.terminal_grant("slots", &element.id), None);
    let again = f.take("slots", &owner).expect("the element again");
    assert_eq!(again, element);
    let (holder, second) = f
        .pools
        .terminal_grant("slots", &element.id)
        .expect("the grant");
    assert_eq!(holder, owner);
    assert!(second > first, "{second} is not after {first}");
}

#[test]
fn an_element_taken_for_admission_goes_back_to_its_terminal_only_while_that_terminal_is_there() {
    let f = fixture();
    f.slots("slots", 2);
    let admission = |id: u64| Owner::Admission { id };
    let one = f.take("slots", &surface(7)).expect("an element");
    let two = f.take("slots", &surface(8)).expect("another element");
    for (element, id) in [(&one, 1), (&two, 2)] {
        f.pools
            .take_from_terminal("slots", &element.id, admission(id))
            .expect("the element the terminal held");
    }
    // 접수하는 동안 한 surface 가 닫혔다.
    f.pools.surface_closed(8);
    assert!(f.pools.return_to_terminal("slots", &one.id, &admission(1)));
    assert!(f.pools.return_to_terminal("slots", &two.id, &admission(2)));
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(
        f.pools.terminal_owner_of("slots", &one.id),
        Some(surface(7))
    );
    // 닫힌 surface 의 요소는 그 터미널로 되돌아가지 않고 풀로 돌아온다.
    let states = f.states("slots");
    let state_of = |id: &str| {
        states
            .iter()
            .find(|(element, _)| element == id)
            .map(|(_, state)| *state)
    };
    assert_eq!(state_of(&one.id), Some(ElementState::Assigned));
    assert_eq!(state_of(&two.id), Some(ElementState::Free));
    // 쥐지 않은 임시 주인은 아무것도 되돌리지 못한다.
    assert!(!f.pools.return_to_terminal("slots", &one.id, &admission(1)));
}

#[cfg(unix)]
mod scripted {
    use super::super::scripted::Scripts;
    use super::*;

    #[test]
    fn a_script_that_succeeds_after_the_deadline_assigns_nothing() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1"]);
        let update = scripts.sh("cat > /dev/null; echo started >> \"$LOG\"; sleep 2");
        f.define(json!({"name": "wt", "read": scripts.read(), "update": update}));
        let ticket = f.pools.enqueue("wt");
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let got = f.pools.acquire(
            "wt",
            &Owner::task(1, "t-1", "wt"),
            None,
            Some(ticket),
            Some(deadline),
            &stop(),
        );
        assert_eq!(got, Err(AcquireError::TimedOut));
        assert!(scripts.log().contains("started"), "the update did run");
        assert!(f.pools.wait_settled(SETTLE));
        assert_eq!(f.states("wt")[0].1, ElementState::Free);
        assert!(f.pools.held_by_tasks(None).is_empty());
        assert!(restarted(&f).held_by_tasks(None).is_empty());
        assert_eq!(f.view("wt").waiting, 0);
    }

    /// 이름에 `bad` 가 든 요소는 준비에 실패하는 갱신 스크립트.
    fn picky_update(scripts: &Scripts) -> Value {
        scripts.sh(concat!(
            "doc=$(cat); case \"$doc\" in *'\"id\":\"a-bad\"'*|*'\"id\":\"b-bad\"'*) ",
            "echo broken >&2; exit 1;; esac"
        ))
    }

    #[test]
    fn one_element_is_created_when_every_free_one_fails_to_prepare() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["a-bad", "b-bad"]);
        f.define(json!({
            "name": "wt", "read": scripts.read(), "update": picky_update(&scripts),
            "create": scripts.create(9)
        }));
        let got = f.take("wt", &surface(1)).expect("the created element");
        assert_eq!(got.id, "made7");
        assert_eq!(scripts.log().matches("create ").count(), 1);
        let states = f.states("wt");
        assert_eq!(states[0], ("a-bad".to_string(), ElementState::Fault));
        assert_eq!(states[1], ("b-bad".to_string(), ElementState::Fault));
        assert_eq!(states[2], ("made7".to_string(), ElementState::Assigned));
    }

    #[test]
    fn a_created_element_that_also_fails_ends_the_request_with_the_cause() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["w1"]);
        let update = scripts.sh("cat > /dev/null; echo no disk >&2; exit 1");
        f.define(json!({
            "name": "wt", "read": scripts.read(), "update": update, "create": scripts.create(9)
        }));
        match f.take("wt", &surface(1)) {
            Err(AcquireError::Script {
                action: "update",
                message,
            }) => assert!(message.contains("no disk"), "{message}"),
            other => panic!("expected the update failure, got {other:?}"),
        }
        // 요청 하나가 만드는 것은 하나뿐이다.
        assert_eq!(scripts.log().matches("create ").count(), 1);
        assert_eq!(scripts.files(), ["made8", "w1"]);
        assert!(f.pools.held_by_tasks(None).is_empty());
    }

    #[test]
    fn a_pool_that_can_create_no_more_reports_why_its_free_elements_failed() {
        let f = fixture();
        let scripts = Scripts::new(&f, &["a-bad"]);
        f.define(json!({
            "name": "wt", "read": scripts.read(), "update": picky_update(&scripts),
            "create": scripts.create(1)
        }));
        match f.take("wt", &surface(1)) {
            Err(AcquireError::Script {
                action: "update",
                message,
            }) => assert!(message.contains("broken"), "{message}"),
            other => panic!("expected the update failure, got {other:?}"),
        }
        assert_eq!(scripts.log().matches("create ").count(), 0);
    }
}

/// 배정 표 파일을 쓴 직후에(쓰는 차례를 쥔 채로) `first` 번째 쓰기에서만 `act` 를 부른다.
fn at_write(f: &Fixture, first: usize, act: impl Fn() + Send + Sync + 'static) {
    let writes = std::sync::atomic::AtomicUsize::new(0);
    f.pools.after_write(move || {
        if writes.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 == first {
            act();
        }
    });
}

fn taken(pools: &PoolManager, pool: &str) -> usize {
    let views = pools.list(Some(pool)).expect("a pool list");
    views[0]
        .elements
        .iter()
        .filter(|e| e.state != ElementState::Free)
        .count()
}

fn pause(ms: u64) {
    tasty_utils::time::sleep(Duration::from_millis(ms));
}

mod confirming {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn the_request_behind_takes_nothing_until_the_one_at_the_front_is_confirmed() {
        let f = fixture();
        f.slots("slots", 2);
        let (a, b) = (f.pools.enqueue("slots"), f.pools.enqueue("slots"));
        // 앞 요청이 파일을 쓰는 동안 멈춘다. 그동안 뒤 요청이 무엇을 잡았는지 본다.
        let seen = Arc::new(AtomicUsize::new(usize::MAX));
        let (pools, at) = (f.pools.clone(), seen.clone());
        at_write(&f, 1, move || {
            pause(300);
            at.store(taken(&pools, "slots"), Ordering::SeqCst);
        });
        let ask = |ticket: u64, surface_id: u32| {
            let pools = f.pools.clone();
            std::thread::spawn(move || {
                pools.acquire_grant(
                    "slots",
                    &surface(surface_id),
                    None,
                    Some(ticket),
                    None,
                    &stop(),
                )
            })
        };
        let (behind, front) = (ask(b, 2), ask(a, 1));
        let front = front.join().expect("the front request").expect("a grant");
        let behind = behind.join().expect("the request behind").expect("a grant");
        assert_eq!(
            seen.load(Ordering::SeqCst),
            1,
            "only the front request holds an element while it is being confirmed"
        );
        assert!(front.since_ms < behind.since_ms, "{front:?} {behind:?}");
        assert_eq!(f.view("slots").waiting, 0);
    }

    #[test]
    fn a_deadline_that_passes_while_the_record_is_written_assigns_nothing() {
        let f = fixture();
        f.slots("slots", 1);
        at_write(&f, 1, || pause(400));
        let ticket = f.pools.enqueue("slots");
        let deadline = std::time::Instant::now() + Duration::from_millis(150);
        let got = f.pools.acquire(
            "slots",
            &Owner::task(1, "t-1", "wt"),
            None,
            Some(ticket),
            Some(deadline),
            &stop(),
        );
        assert_eq!(got, Err(AcquireError::TimedOut));
        assert!(f.pools.wait_settled(SETTLE));
        assert_eq!(taken(&f.pools, "slots"), 0);
        assert!(f.pools.held_by_tasks(None).is_empty());
        // 파일에 먼저 적혔던 배정도 지워졌다.
        assert!(restarted(&f).held_by_tasks(None).is_empty());
        assert_eq!(f.view("slots").waiting, 0);
    }

    #[test]
    fn a_surface_that_closes_while_the_record_is_written_gets_nothing() {
        let f = fixture();
        f.slots("slots", 1);
        let asked = stop();
        f.pools.cancel_when_closed(&asked, 6);
        let pools = f.pools.clone();
        at_write(&f, 1, move || pools.surface_closed(6));
        assert_eq!(
            f.pools
                .acquire("slots", &surface(6), None, None, None, &asked),
            Err(AcquireError::Cancelled)
        );
        assert!(f.pools.wait_settled(SETTLE));
        assert_eq!(taken(&f.pools, "slots"), 0);
    }

    #[test]
    fn the_use_time_counts_from_the_moment_the_assignment_shows_and_the_answer_is_that_assignment()
    {
        let f = fixture();
        f.slots("slots", 1);
        at_write(&f, 1, || pause(300));
        let owner = Owner::Terminal(TerminalOwner {
            for_ms: Some(60_000),
            ..process_owner(true)
        });
        let asked_at = crate::runner_host::now_ms();
        let grant = f
            .pools
            .acquire_grant("slots", &owner, None, None, None, &stop())
            .expect("a grant");
        let Owner::Terminal(holder) = &grant.owner else {
            panic!("a terminal holds it");
        };
        let expires = holder.expires_at_ms.expect("an end of the use time");
        assert!(
            expires >= asked_at + 300 + 60_000,
            "the time the write took is not counted: {expires} < {asked_at} + 60300"
        );
        // 답은 확정한 그 배정이고, 파일에도 같은 것이 적혔다.
        assert_eq!(
            f.pools.terminal_grant("slots", &grant.element.id),
            Some((grant.owner.clone(), grant.since_ms))
        );
        assert_eq!(
            restarted(&f).terminal_grant("slots", &grant.element.id),
            Some((grant.owner.clone(), grant.since_ms))
        );
    }
}

mod changing_owner {
    use super::*;

    #[test]
    fn an_element_left_with_its_task_because_handing_it_on_was_not_saved_survives_the_cleanup() {
        let f = fixture();
        f.slots("slots", 2);
        let build = Owner::task(1, "build", "tree");
        let spare = Owner::task(1, "build", "spare");
        let clean = Owner::task(1, "clean", "dir");
        let element = f.take("slots", &build).expect("the element");
        let other = f.take("slots", &spare).expect("another element");
        block_writes(&f);
        assert_eq!(
            f.pools
                .try_transfer("slots", &element.id, &build, clean.clone()),
            Moved::NotSaved
        );
        // task 의 요소를 한꺼번에 돌려주는 정리는 넘기려던 요소를 건드리지 않는다.
        assert_eq!(
            f.pools.release_task(1, "build"),
            [("slots".to_string(), other.id.clone())]
        );
        let held = f.pools.held_by_tasks(Some((1, "build")));
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].element, element);
        allow_writes(&f);
        assert!(
            f.pools
                .try_transfer("slots", &element.id, &build, clean)
                .is_done()
        );
        // 넘긴 뒤에는 받은 task 의 것으로 여느 요소처럼 정리된다.
        assert_eq!(f.pools.release_task(1, "clean").len(), 1);
    }

    #[test]
    fn an_element_that_was_to_be_handed_on_is_still_returned_when_it_is_named() {
        let f = fixture();
        f.slots("slots", 1);
        let build = Owner::task(1, "build", "tree");
        let element = f.take("slots", &build).expect("the element");
        block_writes(&f);
        let clean = Owner::task(1, "clean", "dir");
        assert_eq!(
            f.pools.try_transfer("slots", &element.id, &build, clean),
            Moved::NotSaved
        );
        assert!(f.pools.release_task(1, "build").is_empty());
        f.pools
            .release("slots", &element.id, &build)
            .expect("its own element");
        assert!(f.pools.wait_settled(SETTLE));
        assert!(f.pools.held_by_tasks(None).is_empty());
    }

    #[test]
    fn a_terminal_keeps_its_element_through_a_submit_that_fails_while_nothing_can_be_written() {
        let f = fixture();
        f.slots("slots", 1);
        let terminal = Owner::Terminal(process_owner(true));
        let held = f.take("slots", &terminal).expect("an element");
        let before = f.pools.terminal_grant("slots", &held.id).expect("a grant");
        block_writes(&f);
        // 접수하는 동안의 임시 주인에게 가는 것은 파일을 바꾸지 않는다.
        let admission = Owner::Admission { id: 5 };
        assert_eq!(
            f.pools
                .try_take_from_terminal("slots", &held.id, admission.clone()),
            Moved::Done(held.clone())
        );
        assert_eq!(f.pools.terminal_grant("slots", &held.id), None);
        // 접수하지 못했다. 여전히 쓸 수 없어도 그 터미널의 것으로 돌아가고 다른 요청은 받지 못한다.
        assert!(f.pools.return_to_terminal("slots", &held.id, &admission));
        assert_eq!(f.pools.terminal_grant("slots", &held.id), Some(before));
        assert_eq!(f.take("slots", &surface(9)), Err(AcquireError::Unavailable));
    }

    #[test]
    fn the_move_to_a_task_is_seen_only_after_it_is_written() {
        let f = fixture();
        f.slots("slots", 1);
        let build = Owner::task(1, "build", "tree");
        let clean = Owner::task(1, "clean", "dir");
        let element = f.take("slots", &build).expect("the element");
        // 쓰는 동안: 앞 주인의 것으로 보이고, 반납을 받지 않는다.
        let seen = Arc::new(std::sync::Mutex::new(None));
        let (pools, at) = (f.pools.clone(), seen.clone());
        let (id, from) = (element.id.clone(), build.clone());
        at_write(&f, 1, move || {
            let holders = fixture::holders(&pools, "slots");
            let released = pools.release("slots", &id, &from).is_ok();
            *at.lock().expect("the note") = Some((holders, released));
        });
        assert!(
            f.pools
                .try_transfer("slots", &element.id, &build, clean)
                .is_done()
        );
        let seen = seen.lock().expect("the note").clone();
        assert_eq!(seen, Some((vec!["build".to_string()], false)));
        assert_eq!(fixture::holders(&f.pools, "slots"), ["clean"]);
    }
}

#[cfg(unix)]
mod turn {
    use super::super::scripted::Scripts;
    use super::*;

    #[test]
    fn a_request_that_does_not_wait_is_told_at_once_even_after_the_pool_became_a_plain_list() {
        let f = fixture();
        let scripts = Scripts::new(&f, &[]);
        let read = scripts
            .sh("echo read >> \"$LOG\"; sleep 2; printf '[{\"id\":\"w1\",\"value\":\"/w1\"}]'");
        f.define(json!({"name": "wt", "read": read}));
        let (pools, flag) = (f.pools.clone(), stop());
        let first = std::thread::spawn(move || {
            pools.acquire("wt", &Owner::task(1, "t-1", "wt"), None, None, None, &flag)
        });
        for _ in 0..2_000 {
            if f.pools.turn_taken("wt") {
                break;
            }
            pause(5);
        }
        assert!(f.pools.turn_taken("wt"), "the read started");
        // 앞 정의의 읽기가 차례를 쥔 채로 정의가 고정 목록으로 바뀌었다.
        f.slots("wt", 2);
        assert!(!f.pools.runs_scripts("wt").expect("the definition"));
        let asked = std::time::Instant::now();
        assert_eq!(
            f.pools
                .acquire_now("wt", &Owner::task(1, "t-2", "wt"), None, true, &stop()),
            Err(AcquireError::Busy)
        );
        assert!(asked.elapsed() < Duration::from_secs(1), "it did not wait");
        drop(first.join().expect("the first request"));
    }
}

#[path = "pool_admission_tests.rs"]
mod admission;

/// 지적받은 경계 셋: 지우지 못한 반납, 다른 배정을 보는 동안 다한 사용 시간, 다시 센 시각을 쓰는 동안의 감시.
mod boundaries {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::pool::owner::BETWEEN_CHECKS;

    /// 반납은 배정 표 파일에서 지운 뒤에 된 것이다. 지우지 못하면 되지 않았다고 답하고 그 터미널이 그대로
    /// 쥔다. 되었다고 답한 반납은 호스트가 다시 떠도 되살아나지 않는다.
    #[test]
    fn a_return_that_cannot_be_written_is_refused_and_the_terminal_keeps_the_element() {
        let f = fixture();
        f.slots("slots", 1);
        let terminal = Owner::Terminal(process_owner(true));
        let held = f.take("slots", &terminal).expect("an element");
        let before = f.pools.terminal_grant("slots", &held.id);
        assert!(before.is_some());
        block_writes(&f);
        assert_eq!(
            f.pools.release_terminal("slots", &held.id),
            Err(NotReleased::NotSaved)
        );
        assert_eq!(f.pools.terminal_grant("slots", &held.id), before);
        assert!(
            f.take("slots", &Owner::task(1, "build", "wt")).is_err(),
            "the element is still the terminal's"
        );
        allow_writes(&f);
        assert_eq!(f.pools.release_terminal("slots", &held.id), Ok(()));
        assert!(f.pools.wait_settled(Duration::from_secs(30)));
        assert_eq!(restarted(&f).terminal_grant("slots", &held.id), None);
    }

    /// 파일을 바꾸기 직전의 확인이 뒤쪽 배정의 프로세스를 조회하는 동안 앞쪽 배정의 사용 시간이 다했다. 사용
    /// 시간은 조회가 다 끝난 뒤의 한 시각으로 보므로 하나도 옮기지 않는다.
    #[test]
    fn a_use_time_that_runs_out_while_the_other_holders_are_checked_stops_the_move_of_all() {
        let f = fixture();
        f.slots("slots", 2);
        let admission = Owner::Admission { id: 21 };
        let brief = Owner::Terminal(TerminalOwner {
            for_ms: Some(400),
            ..process_owner(true)
        });
        let first = f.take("slots", &brief).expect("an element");
        let second = f
            .take("slots", &Owner::Terminal(process_owner(true)))
            .expect("the other element");
        for id in [&first.id, &second.id] {
            f.pools
                .take_from_terminal("slots", id, admission.clone())
                .expect("the element the terminal held");
        }
        let moves = [
            (
                "slots".to_string(),
                first.id.clone(),
                Owner::task(1, "build", "wt"),
            ),
            (
                "slots".to_string(),
                second.id.clone(),
                Owner::task(1, "build", "spare"),
            ),
        ];
        // 첫 확인(쓰기 전)은 그대로 두고, 파일을 바꾸기 직전의 확인에서 조회가 오래 걸리게 한다.
        let calls = AtomicUsize::new(0);
        BETWEEN_CHECKS.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                    pause(700);
                }
            }));
        });
        let moved = f.pools.transfer_all(&admission, &moves);
        BETWEEN_CHECKS.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(moved, MovedAll::NotHeld(0));
        assert!(f.pools.held_by_tasks(None).is_empty());
        assert!(restarted(&f).held_by_tasks(None).is_empty());
    }

    /// 첫 쓰기가 사용 시간보다 오래 걸렸다. 확정은 다시 센 시각을 파일에 쓰는데, 그 쓰기가 끝나기 전에 터미널을
    /// 살피는 차례가 와도 첫 쓰기의 시각으로 그 배정을 반납하지 않는다. 답과 메모리와 파일이 다시 센 시각이다.
    #[test]
    fn the_watch_does_not_return_an_element_on_the_first_use_time_while_the_corrected_one_is_written()
     {
        let f = fixture();
        f.slots("slots", 1);
        let writes = AtomicUsize::new(0);
        let pools = f.pools.clone();
        let watch = Arc::new(std::sync::Mutex::new(None));
        let started = watch.clone();
        f.pools.after_write(move || {
            match writes.fetch_add(1, Ordering::SeqCst) {
                0 => pause(1_700),
                1 => {
                    // 다시 센 시각이 파일에 적혔고 확정은 아직 메모리를 바꾸지 않았다.
                    let pools = pools.clone();
                    let reaping = std::thread::spawn(move || pools.reap());
                    *started.lock().expect("the watch") = Some(reaping);
                    pause(50);
                }
                _ => {}
            }
        });
        let owner = Owner::Terminal(TerminalOwner {
            for_ms: Some(1_500),
            ..process_owner(true)
        });
        let asked = crate::runner_host::now_ms();
        let grant = f
            .pools
            .acquire_grant("slots", &owner, None, None, None, &stop())
            .expect("a grant");
        let reaping = watch.lock().expect("the watch").take();
        reaping
            .expect("the watch ran during the second write")
            .join()
            .expect("the watch ended");
        assert!(f.pools.wait_settled(Duration::from_secs(30)));
        let Owner::Terminal(t) = &grant.owner else {
            panic!("a terminal owner");
        };
        assert!(
            t.expires_at_ms
                .is_some_and(|at| at >= asked + 1_700 + 1_500),
            "the use time was counted from the moment the element was shown: {t:?}"
        );
        assert_eq!(
            f.pools.terminal_grant("slots", &grant.element.id),
            Some((grant.owner.clone(), grant.since_ms)),
            "the watch left the assignment alone"
        );
        assert_eq!(
            restarted(&f).terminal_grant("slots", &grant.element.id),
            Some((grant.owner, grant.since_ms))
        );
    }
}

/// 터미널이 스스로 하는 반납의 가장자리: 볼 수 없는 배정 표, 쓰는 동안의 목록, 정상 경로의 파일.
mod returning {
    use super::*;

    fn shown(f: &Fixture, id: &str) -> (ElementState, bool) {
        let views = f.pools.list(Some("slots")).expect("a pool list");
        let element = views[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("the element");
        (element.state, element.owner.is_some())
    }

    /// 마지막 배정을 반납하면 쓸 표가 비고, 파일이 없으면 쓰지 않아도 된다. 파일이 있는지 볼 수 없을 때는
    /// 그렇지 않다. 전에 쓴 표가 남아 있을 수 있으므로 반납은 되지 않았다고 답하고 그 터미널이 그대로 쥔다.
    #[cfg(unix)]
    #[test]
    fn the_last_return_is_refused_while_the_record_cannot_be_looked_at() {
        let f = fixture();
        f.slots("slots", 1);
        let terminal = Owner::Terminal(process_owner(true));
        let held = f.take("slots", &terminal).expect("an element");
        let before = f.pools.terminal_grant("slots", &held.id);
        // 풀 폴더 자리에 파일을 둔다. 배정 표의 경로는 있는지조차 답할 수 없다(없다는 답이 아니다).
        let aside = f.dir.path().with_extension("aside");
        std::fs::rename(f.dir.path(), &aside).expect("the folder moved aside");
        std::fs::write(f.dir.path(), b"").expect("a file in its place");
        assert_eq!(
            f.pools.release_terminal("slots", &held.id),
            Err(NotReleased::NotSaved)
        );
        assert_eq!(f.pools.terminal_grant("slots", &held.id), before);
        std::fs::remove_file(f.dir.path()).expect("the file removed");
        std::fs::rename(&aside, f.dir.path()).expect("the folder put back");
        // 호스트가 멈췄다면 다시 뜬 호스트는 그 배정을 되살린다. 답과 같다.
        assert_eq!(restarted(&f).terminal_grant("slots", &held.id), before);
        assert_eq!(f.pools.release_terminal("slots", &held.id), Ok(()));
        assert!(f.pools.wait_settled(Duration::from_secs(30)));
        assert_eq!(restarted(&f).terminal_grant("slots", &held.id), None);
    }

    /// 반납을 파일에 쓰는 동안 목록은 파일에 적힌 대로 그 터미널의 배정을 보인다. 쓰지 못한 반납은 목록에
    /// 한 번도 드러나지 않는다.
    #[test]
    fn the_list_shows_the_terminal_until_the_return_is_in_the_record() {
        let f = fixture();
        f.slots("slots", 2);
        let terminal = Owner::Terminal(process_owner(true));
        let held = f.take("slots", &terminal).expect("an element");
        let other = f.take("slots", &terminal).expect("the other element");
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        // 지켜볼 요소. 반납마다 그 반납의 첫 쓰기에서 한 번만 본다(뒤의 쓰기는 정리가 하는 것이다).
        let watched = Arc::new(std::sync::Mutex::new(None::<String>));
        let (pools, next, at) = (f.pools.clone(), watched.clone(), seen.clone());
        // 이름을 바꾸기 직전: 파일에는 아직 그 배정이 있다.
        f.pools.before_rename(move || {
            let Some(id) = next.lock().expect("the watched element").take() else {
                return;
            };
            let views = pools.list(Some("slots")).expect("a pool list");
            let element = views[0].elements.iter().find(|e| e.id == id);
            let element = element.expect("the element");
            at.lock()
                .expect("the views")
                .push((element.state, element.owner.is_some()));
        });
        *watched.lock().expect("the watched element") = Some(held.id.clone());
        assert_eq!(f.pools.release_terminal("slots", &held.id), Ok(()));
        assert!(f.pools.wait_settled(Duration::from_secs(30)));
        // 쓰지 못하는 반납도 같다.
        block_writes(&f);
        *watched.lock().expect("the watched element") = Some(other.id.clone());
        assert_eq!(
            f.pools.release_terminal("slots", &other.id),
            Err(NotReleased::NotSaved)
        );
        f.pools.before_rename(|| {});
        allow_writes(&f);
        let seen = seen.lock().expect("the views").clone();
        assert_eq!(
            seen,
            vec![(ElementState::Assigned, true); 2],
            "one view during each write, none without the owner that is in the record"
        );
        assert_eq!(shown(&f, &other.id), (ElementState::Assigned, true));
    }

    /// 된 반납은 살아 있는 터미널의 배정을 파일에서 실제로 지운다.
    #[test]
    fn a_return_removes_the_assignment_of_a_live_terminal_from_the_record() {
        let f = fixture();
        f.slots("slots", 2);
        let terminal = Owner::Terminal(process_owner(true));
        let held = f.take("slots", &terminal).expect("an element");
        let kept = f.take("slots", &terminal).expect("the other element");
        assert!(restarted(&f).terminal_grant("slots", &held.id).is_some());
        assert_eq!(f.pools.release_terminal("slots", &held.id), Ok(()));
        let again = restarted(&f);
        assert_eq!(again.terminal_grant("slots", &held.id), None);
        assert!(again.terminal_grant("slots", &kept.id).is_some());
    }
}
