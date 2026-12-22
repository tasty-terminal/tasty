//! 접수가 확보한 요소와 파일의 일치: 거절·되돌림·임시 주인은 파일에 남지 않고, 파일에 task 의 것으로 적힌 요소는
//! 계획이 저장된 뒤에 옮긴 것뿐이다. 접수가 끝나기 전에 호스트가 멈추면 파일에는 터미널의 배정만 남는다. 호스트가
//! 멈춘 것은 같은 폴더를 읽는 새 관리자로 만든다.

use super::*;

const TASK: &str = "run-a.build";

fn plan_task() -> Owner {
    Owner::task(1, TASK, "tree")
}

/// 살아 있는 터미널이 요소를 받고, 접수가 그것을 가져갔다. (요소, 터미널이 받았던 배정, 접수 중의 임시 주인)을
/// 돌려준다.
fn taken_by_a_submit(f: &Fixture) -> (PoolElement, (Owner, u64), Owner) {
    let terminal = Owner::Terminal(process_owner(true));
    let held = f.take("slots", &terminal).expect("an element");
    let before = f
        .pools
        .terminal_grant("slots", &held.id)
        .expect("the terminal's assignment");
    let admission = Owner::Admission { id: 6 };
    f.pools
        .take_from_terminal("slots", &held.id, admission.clone())
        .expect("the element the terminal held");
    (held, before, admission)
}

#[test]
fn a_refused_submit_gives_the_terminal_back_the_very_assignment_it_had() {
    let f = fixture();
    f.slots("slots", 1);
    let (held, before, admission) = taken_by_a_submit(&f);
    assert_eq!(f.pools.terminal_grant("slots", &held.id), None);
    assert!(f.pools.return_to_terminal("slots", &held.id, &admission));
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

/// 접수가 요소를 쥔 채(계획을 저장하는 중이거나 저장한 직후, 요소를 task 로 옮기기 전) 호스트가 멈췄다. 파일은
/// 접수가 시작되기 전과 같다: 터미널이 쥐고 있던 요소는 그 터미널의 같은 배정이고, 접수가 새로 받은 요소는
/// 적혀 있지 않다. 저장소를 보고 가릴 것이 없고 러너가 돌지 않아도 된다.
#[test]
fn a_host_stop_during_a_submit_leaves_the_record_as_it_was_before_the_submit() {
    let f = fixture();
    f.slots("slots", 2);
    let (held, before, admission) = taken_by_a_submit(&f);
    let fresh = f.take("slots", &admission).expect("a new element");
    let again = restarted(&f);
    assert_eq!(again.terminal_grant("slots", &held.id), Some(before));
    assert!(again.held_by_tasks(None).is_empty());
    assert_eq!(
        again
            .acquire("slots", &surface(9), None, None, None, &stop())
            .map(|e| e.id),
        Ok(fresh.id),
        "the element the submit took is free"
    );
}

#[test]
fn an_element_moved_after_the_plan_was_stored_is_an_ordinary_task_element_after_a_restart() {
    let f = fixture();
    f.slots("slots", 1);
    let (held, _, admission) = taken_by_a_submit(&f);
    assert!(
        f.pools
            .try_transfer("slots", &held.id, &admission, plan_task())
            .is_done()
    );
    let again = restarted(&f);
    assert_eq!(fixture::holders(&again, "slots"), [TASK]);
    assert_eq!(again.terminal_grant("slots", &held.id), None);
    assert_eq!(again.release_task(1, TASK).len(), 1);
}

/// 다시 뜬 호스트는 배정 표를 읽는 그 자리에서 되살린 터미널 배정을 살피기 시작한다. 그 뒤 풀 요청이나 러너가
/// 없어도 사용 시간이 다한 배정이 돌아온다.
#[test]
fn a_restarted_host_returns_a_restored_assignment_whose_time_ends_without_any_request() {
    let f = fixture();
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
    let again = PoolManager::new();
    again.set_dir(copy.path().to_path_buf());
    again.watch_restored();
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
    // 접수 중의 임시 주인은 보이지 않는다. 터미널에게서 가져온 요소는 파일에 적힌 대로 그 터미널의 것이고,
    // 새로 받은 요소는 파일에 없으므로 준비 중이다.
    let admission = Owner::Admission { id: 6 };
    f.pools
        .take_from_terminal("slots", &held.id, admission.clone())
        .expect("the element");
    assert_eq!(shown(&f.pools, &held.id), filed);
    let fresh = f.take("slots", &admission).expect("the other element");
    assert_eq!(
        shown(&f.pools, &fresh.id),
        (ElementState::Preparing, None, None)
    );
}

#[test]
fn an_assignment_whose_use_time_ran_out_is_handed_to_nobody() {
    let f = fixture();
    f.slots("slots", 2);
    let brief = || {
        Owner::Terminal(TerminalOwner {
            for_ms: Some(120),
            ..process_owner(true)
        })
    };
    // 만료됐지만 주기 점검이 아직 반납하지 않은 배정: task 도 접수도 가져가지 못한다.
    let lapsed = f.take("slots", &brief()).expect("an element");
    // 접수가 가져간 뒤에 만료된 배정: 계획의 task 로 옮기지 못한다.
    let lent = f.take("slots", &brief()).expect("the other element");
    let admission = Owner::Admission { id: 6 };
    f.pools
        .take_from_terminal("slots", &lent.id, admission.clone())
        .expect("the element while its time is left");
    pause(160);
    assert_eq!(
        f.pools
            .try_take_from_terminal("slots", &lapsed.id, plan_task()),
        Moved::NotHeld
    );
    assert_eq!(
        f.pools
            .try_take_from_terminal("slots", &lapsed.id, Owner::Admission { id: 7 }),
        Moved::NotHeld
    );
    assert_eq!(
        f.pools
            .try_transfer("slots", &lent.id, &admission, plan_task()),
        Moved::NotHeld
    );
    assert!(f.pools.held_by_tasks(None).is_empty());
    // 접수하지 못한 제출이 돌려줄 때 만료된 터미널로는 가지 않고 풀로 간다.
    assert!(f.pools.return_to_terminal("slots", &lent.id, &admission));
    assert_eq!(f.pools.terminal_grant("slots", &lent.id), None);
}

/// 접수가 요소를 가져간 뒤에 그 surface 가 닫혔다. 그 터미널의 배정은 거기서 끝났다. 접수가 새로 받은 요소처럼
/// task 로 넘어가지 않는다. 닫히기 전에 사용 시간이 다했던 배정도 마찬가지다.
#[test]
fn an_element_whose_surface_closed_while_a_submit_held_it_is_not_moved_to_a_task() {
    let f = fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        surface_id: Some(3),
        for_ms: Some(60),
        ..Default::default()
    });
    let held = f.take("slots", &terminal).expect("an element");
    let admission = Owner::Admission { id: 6 };
    f.pools
        .take_from_terminal("slots", &held.id, admission.clone())
        .expect("the element while its time is left");
    pause(90);
    f.pools.surface_closed(3);
    assert_eq!(
        f.pools
            .try_transfer("slots", &held.id, &admission, plan_task()),
        Moved::NotHeld
    );
    assert!(f.pools.held_by_tasks(None).is_empty());
    // 파일에도 그 터미널의 것으로 남지 않고, 되돌릴 때 풀로 간다.
    assert_eq!(restarted(&f).terminal_grant("slots", &held.id), None);
    assert!(f.pools.return_to_terminal("slots", &held.id, &admission));
    assert!(f.pools.wait_settled(SETTLE));
    assert_eq!(taken(&f.pools, "slots"), 0);
}

/// 파일의 이름을 바꾼 뒤에 사용 시간이 다했다. 파일에 적힌 것이 사실이다. 넘긴 것으로 남고, 그 자리에서
/// 호스트가 멈췄다가 다시 떠도 같다. 이름을 바꾼 뒤에 다시 판정해 되돌리면, 되돌려 쓰기 전에 멈춘 호스트는
/// 메모리가 거절한 주인을 되살린다.
#[test]
fn a_move_that_was_written_stands_when_the_use_time_runs_out_during_the_write() {
    let f = fixture();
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
        pause(300);
        let again = PoolManager::new();
        again.set_dir(dir.clone());
        *seen.lock().expect("the view") = Some(again.held_by_tasks(None).len());
    });
    assert!(
        f.pools
            .try_take_from_terminal("slots", &held.id, plan_task())
            .is_done()
    );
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
    let f = fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        for_ms: Some(150),
        ..process_owner(true)
    });
    let held = f.take("slots", &terminal).expect("an element");
    let record = std::fs::read(assignments_file(&f)).expect("the record");
    f.pools.before_rename(|| pause(300));
    assert_eq!(
        f.pools
            .try_take_from_terminal("slots", &held.id, plan_task()),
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

/// 접수가 확보한 요소 여럿을 옮기는 쓰기도 같다. 쓰는 동안 하나의 원래 배정이 끝나면 하나도 옮기지 않는다.
#[test]
fn a_use_time_that_runs_out_before_the_record_is_replaced_stops_the_move_of_all() {
    let f = fixture();
    f.slots("slots", 2);
    let admission = Owner::Admission { id: 11 };
    let fresh = f.take("slots", &admission).expect("an element");
    let brief = Owner::Terminal(TerminalOwner {
        for_ms: Some(150),
        ..process_owner(true)
    });
    let held = f.take("slots", &brief).expect("the other element");
    f.pools
        .take_from_terminal("slots", &held.id, admission.clone())
        .expect("the element the terminal held");
    let moves = [
        (
            "slots".to_string(),
            fresh.id.clone(),
            Owner::task(1, TASK, "spare"),
        ),
        ("slots".to_string(), held.id.clone(), plan_task()),
    ];
    f.pools.before_rename(|| pause(300));
    assert_eq!(
        f.pools.transfer_all(&admission, &moves),
        MovedAll::NotHeld(1)
    );
    f.pools.before_rename(|| {});
    assert!(f.pools.held_by_tasks(None).is_empty());
    assert!(restarted(&f).held_by_tasks(None).is_empty());
}

/// 이미 사용 시간이 다한 배정은 쓰기 전에 걸러져 파일을 건드리지 않는다.
#[test]
fn a_lapsed_assignment_is_refused_before_anything_is_written() {
    let f = fixture();
    f.slots("slots", 1);
    let terminal = Owner::Terminal(TerminalOwner {
        for_ms: Some(40),
        ..process_owner(true)
    });
    let held = f.take("slots", &terminal).expect("an element");
    pause(90);
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = writes.clone();
    f.pools.after_write(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let moved = f
        .pools
        .try_take_from_terminal("slots", &held.id, plan_task());
    let written = writes.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(moved, Moved::NotHeld);
    assert_eq!(written, 0, "the refusal wrote nothing");
}

/// 접수가 확보한 요소 여럿은 한 번의 쓰기로 task 로 간다. 일부만 옮겨진 파일이 생기지 않는다.
#[test]
fn the_elements_of_a_submit_move_to_their_tasks_in_one_write() {
    let f = fixture();
    f.slots("slots", 2);
    let (held, _, admission) = taken_by_a_submit(&f);
    let fresh = f.take("slots", &admission).expect("a second element");
    let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = writes.clone();
    f.pools.after_write(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    let moves = [
        ("slots".to_string(), held.id.clone(), plan_task()),
        (
            "slots".to_string(),
            fresh.id.clone(),
            Owner::task(1, TASK, "spare"),
        ),
    ];
    assert_eq!(f.pools.transfer_all(&admission, &moves), MovedAll::Done);
    assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(f.pools.held_by_tasks(None).len(), 2);
    assert_eq!(restarted(&f).held_by_tasks(None).len(), 2);
}

/// 쓰지 못하면 하나도 옮기지 않는다. 요소는 접수 주인이 쥔 그대로이고, 되돌리면 터미널이 받았던 배정 그대로다.
#[test]
fn elements_that_cannot_be_written_to_their_tasks_all_stay_with_the_submit() {
    let f = fixture();
    f.slots("slots", 2);
    let (held, before, admission) = taken_by_a_submit(&f);
    let fresh = f.take("slots", &admission).expect("a second element");
    let moves = [
        ("slots".to_string(), held.id.clone(), plan_task()),
        (
            "slots".to_string(),
            fresh.id.clone(),
            Owner::task(1, TASK, "spare"),
        ),
    ];
    block_writes(&f);
    assert_eq!(f.pools.transfer_all(&admission, &moves), MovedAll::NotSaved);
    assert!(f.pools.held_by_tasks(None).is_empty());
    assert!(f.pools.return_to_terminal("slots", &held.id, &admission));
    assert_eq!(f.pools.terminal_grant("slots", &held.id), Some(before));
    allow_writes(&f);
}

/// 하나라도 원래 터미널의 배정이 끝났으면 하나도 옮기지 않고, 어느 것인지 알린다.
#[test]
fn one_lapsed_element_stops_the_move_of_all_the_elements_of_a_submit() {
    let f = fixture();
    f.slots("slots", 2);
    let admission = Owner::Admission { id: 9 };
    let fresh = f.take("slots", &admission).expect("an element");
    let brief = Owner::Terminal(TerminalOwner {
        for_ms: Some(60),
        ..process_owner(true)
    });
    let held = f.take("slots", &brief).expect("the other element");
    f.pools
        .take_from_terminal("slots", &held.id, admission.clone())
        .expect("the element the terminal held");
    pause(120);
    let moves = [
        (
            "slots".to_string(),
            fresh.id.clone(),
            Owner::task(1, TASK, "spare"),
        ),
        ("slots".to_string(), held.id.clone(), plan_task()),
    ];
    assert_eq!(
        f.pools.transfer_all(&admission, &moves),
        MovedAll::NotHeld(1)
    );
    assert!(f.pools.held_by_tasks(None).is_empty());
    assert!(restarted(&f).held_by_tasks(None).is_empty());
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
