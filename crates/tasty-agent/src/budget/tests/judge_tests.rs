use super::*;

const GI: u32 = 1024;
const MIN: u64 = 60_000;

/// 압박 판정이 보류하지 않는 넉넉한 장비.
const ROOMY: PressureReading = PressureReading::Measured {
    available_mib: 512 * 1024,
    total_mib: 1024 * 1024,
};

struct Alive;
impl OwnerProbe for Alive {
    fn same_process(&self, _: u32, _: Option<u64>) -> Option<bool> {
        Some(true)
    }
}

fn mem(gib: u32) -> Amount {
    Amount {
        cpu_millis: 0,
        memory_mib: gib * GI,
    }
}

fn mem_budget(gib: u32) -> Budget {
    Budget {
        cpu_millis: None,
        memory_mib: Some(gib * GI),
    }
}

fn ctx(budget: Budget, now_ms: u64) -> Context<'static> {
    Context {
        budget,
        now_ms,
        pressure: ROOMY,
        probe: &Alive,
    }
}

fn ext(ledger: &mut Ledger, amount: Amount, c: &Context<'_>) -> String {
    match external_reserve(
        ledger,
        ReserveRequest {
            amount,
            holder: "ci".into(),
            owner_pid: Some(1),
            owner_start: None,
            ttl_ms: None,
            wait: false,
            request_key: None,
        },
        c,
    ) {
        ReserveOutcome::Entry(id) => id,
        ReserveOutcome::NoCandidate => panic!("no candidate"),
    }
}

fn direct(ledger: &mut Ledger, amount: Amount, surface_id: u32) {
    ledger.entries.push(Entry {
        id: format!("d{surface_id}"),
        amount,
        limits: Default::default(),
        state: EntryState::Granted,
        first_waiting_at: 0,
        granted_at: Some(0),
        origin: EntryOrigin::Direct {
            surface_id,
            generation: "e:1".into(),
            session_kind: None,
            owner: None,
        },
    });
}

fn state(ledger: &Ledger, id: &str) -> EntryState {
    ledger.get(id).expect("entry").state
}

#[test]
fn without_a_budget_every_request_is_granted_at_once() {
    let mut l = Ledger::default();
    let c = ctx(Budget::default(), 0);
    let big = ext(&mut l, mem(4096), &c);
    assert_eq!(state(&l, &big), EntryState::Granted);
    assert_eq!(
        runner_request(&mut l, 1, "t", mem(4096), &c),
        GateDecision::Granted
    );
    let j = judge::judge(&l, c.input(None));
    assert!(j.waiting.is_empty() && j.pressure_status.is_none());
}

#[test]
fn requests_wait_until_the_granted_sum_fits_the_budget() {
    // 예산 32 GiB 에 a 24, b 8, c 8: a·b 가 승인되고 c 는 메모리 부족으로 기다린다.
    let mut l = Ledger::default();
    let c = ctx(mem_budget(32), 0);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(24), &c),
        GateDecision::Granted
    );
    assert_eq!(
        runner_request(&mut l, 1, "b", mem(8), &c),
        GateDecision::Granted
    );
    assert_eq!(
        runner_request(&mut l, 1, "c", mem(8), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert!(runner_release(&mut l, 1, "a", &c));
    assert_eq!(
        runner_request(&mut l, 1, "c", mem(8), &c),
        GateDecision::Granted
    );
}

#[test]
fn cpu_only_and_memory_only_shortages_are_told_apart() {
    let budget = Budget {
        cpu_millis: Some(4000),
        memory_mib: Some(8 * GI),
    };
    let c = ctx(budget, 0);
    let mut l = Ledger::default();
    let both = Amount {
        cpu_millis: 3000,
        memory_mib: 6 * GI,
    };
    assert_eq!(
        runner_request(&mut l, 1, "a", both, &c),
        GateDecision::Granted
    );
    let cpu_short = Amount {
        cpu_millis: 2000,
        memory_mib: GI,
    };
    let mem_short = Amount {
        cpu_millis: 500,
        memory_mib: 4 * GI,
    };
    assert_eq!(
        runner_request(&mut l, 1, "cpu", cpu_short, &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientCpu])
    );
    assert_eq!(
        runner_request(&mut l, 1, "mem", mem_short, &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert_eq!(
        runner_request(&mut l, 1, "both", both, &c),
        GateDecision::Waiting(vec![
            WaitReason::InsufficientCpu,
            WaitReason::InsufficientMemory
        ])
    );
}

#[test]
fn a_request_larger_than_the_whole_budget_reports_no_candidate() {
    let c = ctx(mem_budget(32), 0);
    let mut l = Ledger::default();
    assert_eq!(
        runner_request(&mut l, 1, "huge", mem(48), &c),
        GateDecision::Waiting(vec![WaitReason::NoCandidate])
    );
    // 기다리는 CI 예약은 항목을 남기지 않는다. 기다리지 않는 예약은 남아 예산이 바뀌면 다시 판정한다.
    let wait = ReserveRequest {
        amount: mem(48),
        holder: "ci".into(),
        owner_pid: Some(1),
        owner_start: None,
        ttl_ms: None,
        wait: true,
        request_key: None,
    };
    assert_eq!(
        external_reserve(&mut l, wait.clone(), &c),
        ReserveOutcome::NoCandidate
    );
    let kept = ext(&mut l, mem(48), &c);
    assert_eq!(state(&l, &kept), EntryState::Waiting);
    let bigger = ctx(mem_budget(64), 1);
    external_touch(&mut l, &kept, false, &bigger);
    assert_eq!(state(&l, &kept), EntryState::Granted);
}

#[test]
fn zero_requests_pass_even_with_a_negative_remainder_protection_or_pressure() {
    let mut l = Ledger::default();
    direct(&mut l, mem(40), 7);
    let hold = Context {
        pressure: PressureReading::Measured {
            available_mib: 1024,
            total_mib: 64 * 1024,
        },
        ..ctx(mem_budget(32), 0)
    };
    let zero = ext(&mut l, Amount::default(), &hold);
    assert_eq!(state(&l, &zero), EntryState::Granted);
    assert_eq!(
        runner_request(&mut l, 1, "z", Amount::default(), &hold),
        GateDecision::Granted
    );
}

#[test]
fn direct_usage_above_the_budget_is_kept_and_later_requests_wait() {
    // 예산 축소나 직접 사용량 증가로 합이 예산을 넘을 수 있다. 막지 않고, 그 뒤 신규 승인이 기다린다.
    let mut l = Ledger::default();
    let c = ctx(mem_budget(32), 0);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(20), &c),
        GateDecision::Granted
    );
    direct(&mut l, mem(16), 3);
    assert_eq!(state(&l, "d3"), EntryState::Granted);
    assert_eq!(
        runner_request(&mut l, 1, "b", mem(1), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    let shrunk = ctx(mem_budget(8), 1);
    // 이미 승인된 a 는 그대로 남는다.
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(20), &shrunk),
        GateDecision::Granted
    );
}

#[test]
fn memory_pressure_holds_new_grants_only() {
    let mut l = Ledger::default();
    let c = ctx(mem_budget(32), 0);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(4), &c),
        GateDecision::Granted
    );
    let low = Context {
        pressure: PressureReading::Measured {
            available_mib: 2 * 1024,
            total_mib: 64 * 1024,
        },
        ..c
    };
    assert_eq!(
        runner_request(&mut l, 1, "b", mem(4), &low),
        GateDecision::Waiting(vec![WaitReason::MemoryPressure])
    );
    assert!(l.state.pressure_hold);
    assert_eq!(state(&l, l.entries[0].id.as_str()), EntryState::Granted);
}

#[test]
fn a_kernel_pressure_level_holds_new_grants_until_it_is_normal() {
    let mut l = Ledger::default();
    let at = |level| Context {
        pressure: PressureReading::KernelLevel(level),
        ..ctx(mem_budget(32), 0)
    };
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(4), &at(2)),
        GateDecision::Waiting(vec![WaitReason::MemoryPressure])
    );
    assert!(l.state.pressure_hold);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(4), &at(1)),
        GateDecision::Granted
    );
    assert!(!l.state.pressure_hold);
}

#[test]
fn a_runner_entry_is_granted_only_in_its_own_dispatch_attempt() {
    let mut l = Ledger::default();
    let c = ctx(mem_budget(8), 0);
    let ci = ext(&mut l, mem(8), &c);
    assert_eq!(
        runner_request(&mut l, 1, "t", mem(4), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    let runner_id = l.entries[1].id.clone();
    // CI 반환이 몫을 풀어도 그 판정은 runner 항목을 승인하지 않는다.
    assert!(external_release(&mut l, &ci, &c));
    assert_eq!(state(&l, &runner_id), EntryState::Waiting);
    let other = ext(&mut l, mem(2), &c);
    assert_eq!(state(&l, &other), EntryState::Granted);
    assert_eq!(state(&l, &runner_id), EntryState::Waiting);
    assert_eq!(
        runner_request(&mut l, 1, "t", mem(4), &c),
        GateDecision::Granted
    );
}

#[test]
fn an_external_request_does_not_overtake_an_earlier_runner_entry_that_fits() {
    // 예산 8 GiB 를 CI 가 다 쓰는 동안 runner A(8) 다음 외부 B(8)가 기다린다.
    // 8 GiB 가 돌아온 판정에서 B 는 승인되지 않고, A 의 다음 dispatch 가 승인된다.
    let mut l = Ledger::default();
    let c = ctx(mem_budget(8), 0);
    let ci = ext(&mut l, mem(8), &c);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    let later = ctx(mem_budget(8), 1);
    let b = ext(&mut l, mem(8), &later);
    assert_eq!(state(&l, &b), EntryState::Waiting);
    assert!(external_release(&mut l, &ci, &later));
    assert_eq!(state(&l, &b), EntryState::Waiting);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &later),
        GateDecision::Granted
    );
    assert_eq!(state(&l, &b), EntryState::Waiting);
}

#[test]
fn a_protected_runner_share_is_kept_once_when_another_judgement_meets_it() {
    // 예산 16 GiB 를 CI 가 다 쓰는 동안 runner A(8)가 보호 시간을 넘겨 기다린다. 16 GiB 가
    // 돌아온 외부 판정에서 A 의 몫 8 GiB 만 남기고, 뒤에 온 외부 B(8)는 남은 8 GiB 로 승인된다.
    let budget = mem_budget(16);
    let mut l = Ledger::default();
    let c0 = ctx(budget, 0);
    let ci = ext(&mut l, mem(16), &c0);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &c0),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    let late = ctx(budget, PROTECT_AFTER_MS + 1);
    let b = ext(&mut l, mem(8), &late);
    assert_eq!(state(&l, &b), EntryState::Waiting);
    let a = l.entries[l.runner_index(1, "a").unwrap()].id.clone();
    assert!(external_release(&mut l, &ci, &late));
    assert_eq!(l.state.protected.as_deref(), Some(a.as_str()));
    assert_eq!(state(&l, &b), EntryState::Granted);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &late),
        GateDecision::Granted
    );
}

#[test]
fn a_runner_entry_blocked_at_a_front_gate_does_not_keep_its_share() {
    // runner A 가 직전 시도에서 풀 요소에 막혔으면(k = 1) 자격 있는 앞선 요청이 아니다.
    // 몫이 돌아오면 뒤에 온 외부 B 가 승인된다.
    let mut l = Ledger::default();
    let c = ctx(mem_budget(8), 0);
    let ci = ext(&mut l, mem(8), &c);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert!(runner_front_gate_deferred(&mut l, 1, "a"));
    let later = ctx(mem_budget(8), 1);
    let b = ext(&mut l, mem(8), &later);
    assert_eq!(state(&l, &b), EntryState::Waiting);
    assert!(external_release(&mut l, &ci, &later));
    assert_eq!(state(&l, &b), EntryState::Granted);
}

#[test]
fn a_granted_runner_entry_that_yields_waits_again_and_frees_its_share() {
    // 승인받은 뒤 풀 요소를 받지 못한 runner A 는 예약을 대기로 되돌린다. 최초 대기 시각은 그대로이고,
    // 풀린 몫으로 기다리던 외부 B 가 승인된다.
    let mut l = Ledger::default();
    let c = ctx(mem_budget(8), 0);
    assert_eq!(
        runner_request(&mut l, 1, "a", mem(8), &c),
        GateDecision::Granted
    );
    let later = ctx(mem_budget(8), 5);
    let b = ext(&mut l, mem(8), &later);
    assert_eq!(state(&l, &b), EntryState::Waiting);
    assert!(runner_yield(&mut l, 1, "a", &later));
    assert_eq!(state(&l, &b), EntryState::Granted);
    let a = &l.entries[l.runner_index(1, "a").unwrap()];
    assert_eq!((a.state, a.first_waiting_at), (EntryState::Waiting, 0));
    assert!(matches!(
        a.origin,
        EntryOrigin::Runner {
            front_gate_failures: 1,
            ..
        }
    ));
    // 대기 항목은 되돌릴 것이 없다.
    assert!(!runner_yield(&mut l, 1, "a", &later));
}

#[test]
fn two_workspaces_share_one_ledger() {
    let mut l = Ledger::default();
    let c = ctx(mem_budget(10), 0);
    assert_eq!(
        runner_request(&mut l, 1, "t", mem(6), &c),
        GateDecision::Granted
    );
    assert_eq!(
        runner_request(&mut l, 2, "t", mem(6), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert!(runner_release(&mut l, 1, "t", &c));
    assert_eq!(
        runner_request(&mut l, 2, "t", mem(6), &c),
        GateDecision::Granted
    );
}

#[test]
fn a_protected_request_is_judged_without_its_own_share() {
    let mut l = Ledger::default();
    let c0 = ctx(mem_budget(32), 0);
    let blocker = ext(&mut l, mem(10), &c0);
    let big = ext(&mut l, mem(24), &c0);
    assert_eq!(state(&l, &big), EntryState::Waiting);
    let later = ctx(mem_budget(32), PROTECT_AFTER_MS + 1);
    external_touch(&mut l, &big, false, &later);
    assert_eq!(l.state.protected.as_deref(), Some(big.as_str()));
    // 다른 사용량이 0 이 되면 32 ≥ 24 라 보호 대상 자신은 바로 승인된다.
    assert!(external_release(&mut l, &blocker, &later));
    assert_eq!(state(&l, &big), EntryState::Granted);
    assert_eq!(l.state.protected, None);
}

#[test]
fn a_long_waiting_large_request_wins_over_a_stream_of_small_ones() {
    let mut l = Ledger::default();
    let budget = mem_budget(32);
    let mut now = 0;
    let mut running: Vec<String> = Vec::new();
    for i in 0..8 {
        running.push(ext(&mut l, mem(4), &ctx(budget, now)));
        assert_eq!(state(&l, &running[i]), EntryState::Granted);
    }
    let ci = ext(&mut l, mem(24), &ctx(budget, now));
    // 4 GiB 요청이 끊이지 않고 들어오고 하나씩 끝난다. 보호 시간 전에는 작은 요청이 추월한다.
    let mut granted_small_after_protection = 0;
    for round in 0..40u64 {
        now += MIN;
        let c = ctx(budget, now);
        let done = running.remove(0);
        assert!(external_release(&mut l, &done, &c));
        if state(&l, &ci) == EntryState::Granted {
            assert!(now > PROTECT_AFTER_MS, "round {round}");
            break;
        }
        let small = ext(&mut l, mem(4), &c);
        if state(&l, &small) == EntryState::Granted {
            if now > PROTECT_AFTER_MS {
                granted_small_after_protection += 1;
            }
            running.push(small);
        } else {
            let view = view(&l, &c);
            let reasons = &view
                .entries
                .iter()
                .find(|e| e.entry.id == small)
                .unwrap()
                .reasons;
            assert_eq!(
                reasons,
                &vec![WaitReason::ProtectedFor {
                    request: ci.clone()
                }]
            );
            assert!(external_release(&mut l, &small, &c));
        }
    }
    assert_eq!(state(&l, &ci), EntryState::Granted);
    assert_eq!(granted_small_after_protection, 0);
}

#[test]
fn the_last_fix_turn_is_not_blocked_by_protection_that_the_session_share_prevents() {
    // 4.4 진행 보장 예시: 예산 32 GiB, 남는 세션 몫 12 GiB, 보호 대상 CI 24 GiB, 수정 턴 4 GiB.
    let budget = mem_budget(32);
    let mut l = Ledger::default();
    direct(&mut l, mem(12), 5);
    let c0 = ctx(budget, 0);
    let filler = ext(&mut l, mem(20), &c0);
    let ci = ext(&mut l, mem(24), &c0);
    let t = PROTECT_AFTER_MS + 1;
    let c1 = ctx(budget, t);
    assert!(external_release(&mut l, &filler, &c1));
    // 32 − 12 = 20 < 24: 보호가 멈추고 수정 턴이 승인된다.
    assert_eq!(l.state.protected.as_deref(), Some(ci.as_str()));
    assert_eq!(
        runner_request(&mut l, 1, "fix", mem(4), &c1),
        GateDecision::Granted
    );
    let v = view(&l, &c1);
    let ci_view = v.entries.iter().find(|e| e.entry.id == ci).unwrap();
    assert!(ci_view.reasons.contains(&WaitReason::BlockedByDirect));
    // 턴이 끝나고 정리 task 가 세션을 닫으면 남는 항목 12 GiB 가 빠진다.
    assert!(runner_release(&mut l, 1, "fix", &c1));
    l.entries.retain(|e| e.id != "d5");
    external_touch(&mut l, &ci, false, &c1);
    // 32 ≥ 24 라 보호가 다시 걸리고 CI 가 승인된다.
    assert_eq!(state(&l, &ci), EntryState::Granted);
}

#[test]
fn protection_skips_no_candidate_stopped_and_front_gate_blocked_requests() {
    let budget = mem_budget(32);
    let mut l = Ledger::default();
    let c0 = ctx(budget, 0);
    let full = ext(&mut l, mem(32), &c0);
    assert_eq!(
        runner_request(&mut l, 1, "huge", mem(64), &c0),
        GateDecision::Waiting(vec![WaitReason::NoCandidate])
    );
    assert_eq!(
        runner_request(&mut l, 2, "gated", mem(8), &c0),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert!(runner_front_gate_deferred(&mut l, 2, "gated"));
    assert_eq!(
        runner_request(&mut l, 3, "stopped", mem(8), &c0),
        GateDecision::Waiting(vec![WaitReason::InsufficientMemory])
    );
    assert_eq!(runner_set_stopped(&mut l, 3, true), 1);
    let late = ctx(budget, PROTECT_AFTER_MS + 1);
    external_touch(&mut l, &full, false, &late);
    assert_eq!(l.state.protected, None);
    // 앞 게이트를 통과하고 예산 게이트까지 오면(k = 0) 자격이 생긴다.
    runner_request(&mut l, 2, "gated", mem(8), &late);
    let gated = l.runner_index(2, "gated").map(|i| l.entries[i].id.clone());
    assert_eq!(l.state.protected, gated);
    // 한 번 막히면(k = 1) 보호를 유지하고, 두 번째에(k = 2) 잃는다.
    runner_front_gate_deferred(&mut l, 2, "gated");
    external_touch(&mut l, &full, false, &late);
    assert_eq!(l.state.protected, gated);
    runner_front_gate_deferred(&mut l, 2, "gated");
    external_touch(&mut l, &full, false, &late);
    assert_eq!(l.state.protected, None);
}

#[test]
fn protection_moves_on_when_its_runner_stops_or_the_task_leaves_ready() {
    let budget = mem_budget(16);
    let mut l = Ledger::default();
    let c0 = ctx(budget, 0);
    let full = ext(&mut l, mem(16), &c0);
    runner_request(&mut l, 1, "first", mem(8), &c0);
    runner_request(&mut l, 2, "second", mem(8), &ctx(budget, 1));
    let late = ctx(budget, PROTECT_AFTER_MS + 2);
    runner_request(&mut l, 1, "first", mem(8), &late);
    let first = l.entries[l.runner_index(1, "first").unwrap()].id.clone();
    let second = l.entries[l.runner_index(2, "second").unwrap()].id.clone();
    assert_eq!(l.state.protected.as_deref(), Some(first.as_str()));
    runner_set_stopped(&mut l, 1, true);
    external_touch(&mut l, &full, false, &late);
    assert_eq!(l.state.protected.as_deref(), Some(second.as_str()));
    // 취소 등으로 Ready 를 벗어나면 항목과 보호가 함께 빠진다.
    assert_eq!(runner_prune_waiting(&mut l, 2, &|_| false), 1);
    assert_eq!(l.state.protected, None);
}

/// 작은 결정적 난수.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

#[test]
fn every_positive_grant_keeps_granted_plus_direct_plus_new_within_the_budget() {
    let budget = Budget {
        cpu_millis: Some(8000),
        memory_mib: Some(32 * GI),
    };
    for seed in 0..40 {
        let mut rng = Lcg(seed);
        let mut l = Ledger::default();
        let mut now = 0u64;
        for step in 0..300 {
            now += rng.next(5 * MIN);
            let c = ctx(budget, now);
            let before = l.clone();
            let amount = Amount {
                cpu_millis: rng.next(5000) as u32,
                memory_mib: rng.next(20 * u64::from(GI)) as u32,
            };
            match rng.next(6) {
                0 | 1 => {
                    let ws = rng.next(3) as u32;
                    let task = format!("t{}", rng.next(12));
                    runner_request(&mut l, ws, &task, amount, &c);
                }
                2 => {
                    ext(&mut l, amount, &c);
                }
                3 => {
                    if let Some(e) = l
                        .entries
                        .get(rng.next(l.entries.len().max(1) as u64) as usize)
                    {
                        let id = e.id.clone();
                        match e.origin.clone() {
                            EntryOrigin::Runner {
                                workspace_id,
                                task_id,
                                ..
                            } => {
                                runner_release(&mut l, workspace_id, &task_id, &c);
                            }
                            EntryOrigin::External { .. } => {
                                external_release(&mut l, &id, &c);
                            }
                            EntryOrigin::Direct { .. } => l.entries.retain(|x| x.id != id),
                        }
                    }
                }
                4 => direct(&mut l, amount, 1000 + step),
                _ => {
                    let ws = rng.next(3) as u32;
                    let task = format!("t{}", rng.next(12));
                    runner_front_gate_deferred(&mut l, ws, &task);
                }
            }
            // 이번 단계에 새로 승인된 양수 요청마다: 그 직전 승인 합 + 바로 뜬 사용량 + 새 요청 ≤ 예산.
            let newly: Vec<&Entry> = l
                .entries
                .iter()
                .filter(|e| e.state == EntryState::Granted && !e.amount.is_zero())
                .filter(|e| !matches!(e.origin, EntryOrigin::Direct { .. }))
                .filter(|e| {
                    before
                        .get(&e.id)
                        .is_none_or(|b| b.state != EntryState::Granted)
                })
                .collect();
            let mut base = judge::usage(&before);
            base.0.cpu += base.1.cpu;
            base.0.mem += base.1.mem;
            // 이번 단계의 직접 항목 추가·반환을 반영한 바로 뜬 사용량.
            let (_, direct_now) = judge::usage(&l);
            let mut total_cpu = base.0.cpu - base.1.cpu + direct_now.cpu;
            let mut total_mem = base.0.mem - base.1.mem + direct_now.mem;
            // 반환된 승인은 빼고 센다.
            for b in &before.entries {
                if b.state == EntryState::Granted
                    && !matches!(b.origin, EntryOrigin::Direct { .. })
                    && l.get(&b.id).is_none()
                {
                    total_cpu -= u64::from(b.amount.cpu_millis);
                    total_mem -= u64::from(b.amount.memory_mib);
                }
            }
            for e in newly {
                total_cpu += u64::from(e.amount.cpu_millis);
                total_mem += u64::from(e.amount.memory_mib);
                assert!(
                    total_cpu <= 8000 && total_mem <= u64::from(32 * GI),
                    "seed {seed} step {step}: {total_cpu}m {total_mem}Mi"
                );
            }
        }
    }
}

fn limit(name: &str, amount: u32) -> Limits {
    Limits::from([(name.to_string(), amount)])
}

fn limited_request(l: &mut Ledger, task: &str, limits: Limits, c: &Context<'_>) -> GateDecision {
    let demand = RunnerDemand {
        limits,
        ..Default::default()
    };
    runner_request_for(l, 1, task, demand, c)
}

#[test]
fn a_named_limit_lets_only_as_many_tasks_run_as_it_holds() {
    // xxx_run 이 2 인 머신에서 1 씩 쓰는 task 셋: 둘만 승인되고 셋째는 하나가 끝나야 들어간다.
    let mut l = Ledger::default();
    set_limits(&mut l, &limit("xxx_run", 2));
    let c = ctx(Budget::default(), 0);
    for task in ["a", "b"] {
        assert_eq!(
            limited_request(&mut l, task, limit("xxx_run", 1), &c),
            GateDecision::Granted
        );
    }
    assert_eq!(
        limited_request(&mut l, "c", limit("xxx_run", 1), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientLimit {
            name: "xxx_run".into()
        }])
    );
    assert_eq!(view(&l, &c).limits["xxx_run"].used, 2);
    assert!(runner_release(&mut l, 1, "a", &c));
    assert_eq!(
        limited_request(&mut l, "c", limit("xxx_run", 1), &c),
        GateDecision::Granted
    );
}

#[test]
fn weighted_requests_fill_a_named_limit_by_their_amounts() {
    // yyy_run 10 에 3·6·2: 3 과 6 이 들어가고(9), 2 는 남은 1 에 못 들어간다. 3 이 끝나면 들어간다.
    let mut l = Ledger::default();
    set_limits(&mut l, &limit("yyy_run", 10));
    let c = ctx(Budget::default(), 0);
    assert_eq!(
        limited_request(&mut l, "three", limit("yyy_run", 3), &c),
        GateDecision::Granted
    );
    assert_eq!(
        limited_request(&mut l, "six", limit("yyy_run", 6), &c),
        GateDecision::Granted
    );
    assert!(matches!(
        limited_request(&mut l, "two", limit("yyy_run", 2), &c),
        GateDecision::Waiting(_)
    ));
    assert_eq!(view(&l, &c).limits["yyy_run"].used, 9);
    assert!(runner_release(&mut l, 1, "three", &c));
    assert_eq!(
        limited_request(&mut l, "two", limit("yyy_run", 2), &c),
        GateDecision::Granted
    );
    assert_eq!(view(&l, &c).limits["yyy_run"].used, 8);
}

#[test]
fn a_limit_the_machine_does_not_define_never_fits() {
    let defined = limit("xxx_run", 2);
    assert_eq!(
        limits_never_fit(&defined, &limit("zzz_run", 1)).as_deref(),
        Some("limit 'zzz_run' is not defined on this machine")
    );
    assert!(limits_never_fit(&defined, &limit("xxx_run", 3)).is_some());
    assert_eq!(limits_never_fit(&defined, &limit("xxx_run", 2)), None);

    let mut l = Ledger::default();
    set_limits(&mut l, &defined);
    let c = ctx(Budget::default(), 0);
    assert_eq!(
        limited_request(&mut l, "t", limit("zzz_run", 1), &c),
        GateDecision::Waiting(vec![WaitReason::UndefinedLimit {
            name: "zzz_run".into()
        }])
    );
}

#[test]
fn a_named_limit_and_the_memory_budget_must_both_have_room() {
    let mut l = Ledger::default();
    set_limits(&mut l, &limit("xxx_run", 1));
    let c = ctx(mem_budget(8), 0);
    let demand = |gib| RunnerDemand {
        amount: mem(gib),
        limits: limit("xxx_run", 1),
        ..Default::default()
    };
    assert_eq!(
        runner_request_for(&mut l, 1, "a", demand(4), &c),
        GateDecision::Granted
    );
    // 메모리는 남지만 한도가 찼다.
    assert_eq!(
        runner_request_for(&mut l, 1, "b", demand(2), &c),
        GateDecision::Waiting(vec![WaitReason::InsufficientLimit {
            name: "xxx_run".into()
        }])
    );
    // 한도를 쓰지 않는 요청은 한도와 무관하게 들어간다.
    assert_eq!(
        runner_request(&mut l, 1, "c", mem(2), &c),
        GateDecision::Granted
    );
}
