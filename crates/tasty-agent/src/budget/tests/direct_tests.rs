//! 세션 항목의 넣기·빼기·귀속과 재시작 뒤 맞추기. 계획 4.3 의 "agent task 의 양" 표를 따른다.

use super::direct;
use super::*;

struct Never;
impl OwnerProbe for Never {
    fn same_process(&self, _pid: u32, _start: Option<u64>) -> Option<bool> {
        None
    }
}

const U: Amount = Amount {
    cpu_millis: 500,
    memory_mib: 1024,
};
const T: Amount = Amount {
    cpu_millis: 1000,
    memory_mib: 2048,
};

fn ctx(budget: Budget) -> Context<'static> {
    Context {
        budget,
        now_ms: 10,
        pressure: PressureReading::Unmeasured,
        probe: &Never,
    }
}

fn limited(cpu: u32, mem: u32) -> Budget {
    Budget {
        cpu_millis: Some(cpu),
        memory_mib: Some(mem),
    }
}

fn plus(a: Amount, b: Amount) -> Amount {
    Amount {
        cpu_millis: a.cpu_millis + b.cpu_millis,
        memory_mib: a.memory_mib + b.memory_mib,
    }
}

/// 세션 대기분 U 를 포함해 예약을 잡은 runner task.
fn reserve_with_share(l: &mut Ledger, c: &Context<'_>) {
    assert_eq!(
        runner_request_with_session(l, 1, "work", T, U, c),
        GateDecision::Granted
    );
}

fn sessions(l: &Ledger) -> Vec<(u32, String, Amount, bool)> {
    l.entries
        .iter()
        .filter_map(|e| match &e.origin {
            EntryOrigin::Direct {
                surface_id,
                generation,
                owner,
                ..
            } => Some((*surface_id, generation.clone(), e.amount, owner.is_some())),
            _ => None,
        })
        .collect()
}

fn runner_amount(l: &Ledger) -> Option<Amount> {
    l.entries
        .iter()
        .find(|e| matches!(e.origin, EntryOrigin::Runner { .. }))
        .map(|e| e.amount)
}

/// 직접 띄운 세션은 예산이 찼어도 바로 잡히고, 그 뒤의 대기열 요청이 기다린다.
#[test]
fn a_direct_session_is_never_held_and_only_makes_queued_requests_wait() {
    let c = ctx(limited(1200, 4000));
    let mut l = Ledger::default();
    assert!(direct::open(&mut l, 7, "e:1", Some("claude"), U, 1));
    assert!(direct::open(&mut l, 8, "e:2", Some("claude"), U, 2));
    assert!(direct::open(&mut l, 9, "e:3", Some("claude"), U, 3));
    assert_eq!(sessions(&l).len(), 3, "예산(1200m)을 넘어도 셋 다 섰다");
    assert!(l.entries.iter().all(|e| e.state == EntryState::Granted));
    let GateDecision::Waiting(reasons) = runner_request(&mut l, 1, "t", T, &c) else {
        panic!("the queued request should wait");
    };
    assert!(
        reasons.contains(&WaitReason::InsufficientCpu),
        "{reasons:?}"
    );
    // 세션이 닫히면 그 몫이 풀려 기다리던 요청이 다음 시도에서 승인된다.
    assert!(direct::close(&mut l, 7, Some("e:1"), &c));
    assert!(direct::close(&mut l, 8, None, &c));
    assert!(direct::close(&mut l, 9, None, &c));
    assert_eq!(runner_request(&mut l, 1, "t", T, &c), GateDecision::Granted);
}

/// 같은 세대를 두 번 넣지 않고, 다른 세대의 늦은 종료는 아무것도 지우지 않는다.
#[test]
fn an_entry_is_keyed_by_surface_and_generation() {
    let c = ctx(Budget::default());
    let mut l = Ledger::default();
    assert!(direct::open(&mut l, 7, "e:1", None, U, 1));
    assert!(!direct::open(&mut l, 7, "e:1", None, U, 2), "같은 세대");
    // respawn: 옛 세대 항목을 지우고 새 세대 항목을 넣는다.
    assert!(direct::open(&mut l, 7, "e:2", None, U, 3));
    assert_eq!(sessions(&l), vec![(7, "e:2".to_string(), U, false)]);
    assert!(
        !direct::close(&mut l, 7, Some("e:1"), &c),
        "옛 세대의 늦은 종료"
    );
    assert_eq!(sessions(&l).len(), 1);
    assert!(direct::close(&mut l, 7, Some("e:2"), &c));
    assert!(!direct::close(&mut l, 7, Some("e:2"), &c), "겹친 종료 알림");
}

/// 새 세션: dispatch 때 T+U 를 잡고, spawn 경계가 (S, G) 항목 U 를 넣고, 귀속이 그 항목을 task 의
/// 것으로 표시하며 예약에서 U 를 돌려준다. 회차 종결은 T 만 돌려주고 세션 항목은 S 가 닫힐 때 빠진다.
#[test]
fn a_runner_session_is_counted_once_after_attribution() {
    let c = ctx(Budget::default());
    let mut l = Ledger::default();
    reserve_with_share(&mut l, &c);
    assert_eq!(runner_amount(&l), Some(plus(T, U)));
    direct::open(&mut l, 42, "e:5", Some("claude"), U, 2);
    assert!(direct::attribute(&mut l, 42, Some("e:5"), 1, "work", &c));
    assert_eq!(runner_amount(&l), Some(T), "세션 대기분을 돌려줬다");
    assert_eq!(sessions(&l), vec![(42, "e:5".to_string(), U, true)]);
    // 귀속을 두 번 해도 더 빼지 않는다.
    direct::attribute(&mut l, 42, Some("e:5"), 1, "work", &c);
    assert_eq!(runner_amount(&l), Some(T));
    // 회차 종결 전에 S 가 닫혀도 종결이 그 항목을 되살리지 않는다.
    assert!(direct::close(&mut l, 42, Some("e:5"), &c));
    assert!(runner_release(&mut l, 1, "work", &c));
    assert!(l.entries.is_empty());
}

/// 귀속 전에 S 가 닫혔거나 respawn 됐으면 아무것도 옮기지 않고 세션 대기분만 돌려준다.
#[test]
fn a_late_spawn_answer_does_not_revive_a_closed_or_replaced_session() {
    let c = ctx(Budget::default());
    let mut l = Ledger::default();
    reserve_with_share(&mut l, &c);
    direct::open(&mut l, 42, "e:5", None, U, 2);
    direct::close(&mut l, 42, Some("e:5"), &c);
    assert!(!direct::attribute(&mut l, 42, Some("e:5"), 1, "work", &c));
    assert_eq!(runner_amount(&l), Some(T));
    assert!(
        sessions(&l).is_empty(),
        "닫힌 세션의 몫이 되살아나지 않았다"
    );

    let mut l = Ledger::default();
    reserve_with_share(&mut l, &c);
    direct::open(&mut l, 42, "e:5", None, U, 2);
    direct::open(&mut l, 42, "e:6", None, U, 3);
    assert!(!direct::attribute(&mut l, 42, Some("e:5"), 1, "work", &c));
    assert_eq!(
        sessions(&l),
        vec![(42, "e:6".to_string(), U, false)],
        "새 세대는 직접 항목으로 남는다"
    );
    // 응답에 세대 표지가 없으면 귀속하지 않는다.
    let mut l = Ledger::default();
    reserve_with_share(&mut l, &c);
    direct::open(&mut l, 42, "e:5", None, U, 2);
    assert!(!direct::attribute(&mut l, 42, None, 1, "work", &c));
    assert_eq!(runner_amount(&l), Some(T));
    assert_eq!(sessions(&l), vec![(42, "e:5".to_string(), U, false)]);
}

/// spawn 이 surface 없이 실패하면 회차 종결이 T+U 를 함께 돌려준다.
#[test]
fn a_failed_spawn_returns_the_whole_reservation() {
    let c = ctx(Budget::default());
    let mut l = Ledger::default();
    reserve_with_share(&mut l, &c);
    assert!(runner_release(&mut l, 1, "work", &c));
    assert!(l.entries.is_empty());
}

/// 재시작 뒤: 없는 surface 의 항목은 지우고 남은 surface 의 항목은 옛 세대 그대로 둔다. 새
/// 프로세스의 세대로 온 응답은 그 항목을 옮기지 않고, surface 가 닫히면 id 로 빠진다.
#[test]
fn a_restart_drops_sessions_whose_surface_is_gone() {
    let c = ctx(Budget::default());
    let mut l = Ledger::default();
    direct::open(&mut l, 7, "old:1", None, U, 1);
    direct::open(&mut l, 8, "old:2", None, U, 2);
    assert_eq!(direct::retain_surfaces(&mut l, &|surface| surface == 7), 1);
    assert_eq!(sessions(&l), vec![(7, "old:1".to_string(), U, false)]);
    assert_eq!(direct::retain_surfaces(&mut l, &|surface| surface == 7), 0);
    assert!(!direct::attribute(&mut l, 7, Some("new:1"), 1, "work", &c));
    assert!(direct::close(&mut l, 7, None, &c));
    assert!(l.entries.is_empty());
}
