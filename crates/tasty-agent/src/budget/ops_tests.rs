use std::cell::Cell;
use tasty_utils::local_path::LocalPathExt as _;

use tasty_memory::MemoryStore;

use super::*;

const GI: u32 = 1024;

/// PID 1 은 살아 있고 그 밖은 죽었다고 답한다. 판정할 수 없는 PID 도 흉내 낸다.
struct Probe {
    unknown_pid: Cell<u32>,
}
impl OwnerProbe for Probe {
    fn same_process(&self, pid: u32, start: Option<u64>) -> Option<bool> {
        if pid == self.unknown_pid.get() {
            return None;
        }
        Some(pid == 1 && start.is_none_or(|s| s == 100))
    }
}

fn probe() -> Probe {
    Probe {
        unknown_pid: Cell::new(0),
    }
}

fn ctx<'a>(p: &'a Probe, now_ms: u64) -> Context<'a> {
    Context {
        budget: Budget {
            cpu_millis: None,
            memory_mib: Some(16 * GI),
        },
        now_ms,
        pressure: PressureReading::Unmeasured,
        probe: p,
    }
}

fn req(owner_pid: Option<u32>, gib: u32) -> ReserveRequest {
    ReserveRequest {
        amount: Amount {
            cpu_millis: 0,
            memory_mib: gib * GI,
        },
        holder: "ci".into(),
        owner_pid,
        owner_start: owner_pid.map(|_| 100),
        ttl_ms: None,
        wait: false,
        request_key: None,
    }
}

fn id(o: ReserveOutcome) -> String {
    match o {
        ReserveOutcome::Entry(id) => id,
        ReserveOutcome::NoCandidate => panic!("no candidate"),
    }
}

#[test]
fn the_ledger_round_trips_through_instance_memory() {
    let td = tempfile::tempdir().unwrap();
    let mut mem = MemoryStore::open(&td.path().join_local("mem.db")).unwrap();
    let p = probe();
    let c = ctx(&p, 10);
    let granted = LedgerStore::new(&mut mem, "_host")
        .transact(|l| {
            let a = id(external_reserve(l, req(Some(1), 10), &c));
            runner_request(
                l,
                3,
                "t",
                Amount {
                    cpu_millis: 0,
                    memory_mib: 8 * GI,
                },
                &c,
            );
            a
        })
        .unwrap();
    let loaded = LedgerStore::new(&mut mem, "_host").load().unwrap();
    assert_eq!(loaded.entries.len(), 2);
    assert_eq!(loaded.get(&granted).unwrap().state, EntryState::Granted);
    assert_eq!(loaded.state.next_seq, 2);
    // 반환은 항목을 지운다.
    LedgerStore::new(&mut mem, "_host")
        .transact(|l| {
            assert!(external_release(l, &granted, &c));
            assert!(runner_release(l, 3, "t", &c));
        })
        .unwrap();
    assert!(
        LedgerStore::new(&mut mem, "_host")
            .load()
            .unwrap()
            .entries
            .is_empty()
    );
}

#[test]
fn a_reservation_whose_owner_died_is_returned_but_an_undecidable_owner_is_kept() {
    let p = probe();
    let mut l = Ledger::default();
    let alive = id(external_reserve(&mut l, req(Some(1), 4), &ctx(&p, 0)));
    let dead = id(external_reserve(&mut l, req(Some(2), 4), &ctx(&p, 0)));
    p.unknown_pid.set(3);
    let unknown = id(external_reserve(&mut l, req(Some(3), 4), &ctx(&p, 0)));
    assert_eq!(
        l.entries.len(),
        2,
        "the dead owner's entry goes on the next write"
    );
    assert!(l.get(&dead).is_none());
    assert!(l.get(&alive).is_some() && l.get(&unknown).is_some());
}

#[test]
fn the_list_leaves_out_a_reservation_whose_owner_died_before_the_next_write() {
    let p = probe();
    let mut l = Ledger::default();
    let alive = id(external_reserve(&mut l, req(Some(1), 4), &ctx(&p, 0)));
    l.entries.push(Entry {
        id: "dead".into(),
        ..l.get(&alive).unwrap().clone()
    });
    if let EntryOrigin::External { owner_pid, .. } = &mut l.entries[1].origin {
        *owner_pid = Some(2);
    }
    let shown: Vec<_> = view(&l, &ctx(&p, 0))
        .entries
        .into_iter()
        .map(|e| e.entry.id)
        .collect();
    assert_eq!(shown, vec![alive]);
    assert_eq!(l.entries.len(), 2, "the list does not write");
}

#[test]
fn a_reused_pid_with_another_start_time_does_not_keep_the_reservation() {
    let p = probe();
    let mut l = Ledger::default();
    let mut r = req(Some(1), 4);
    r.owner_start = Some(99);
    let reused = id(external_reserve(&mut l, r, &ctx(&p, 0)));
    external_touch(&mut l, &reused, false, &ctx(&p, 1));
    assert!(l.get(&reused).is_none());
}

#[test]
fn ttl_and_a_lost_heartbeat_return_the_reservation() {
    let p = probe();
    let mut l = Ledger::default();
    let mut ttl = req(None, 4);
    ttl.ttl_ms = Some(1000);
    let ttl = id(external_reserve(&mut l, ttl, &ctx(&p, 0)));
    let mut big = req(Some(1), 16);
    big.wait = true;
    let waiting_cli = id(external_reserve(&mut l, big, &ctx(&p, 0)));
    assert_eq!(l.get(&waiting_cli).unwrap().state, EntryState::Waiting);
    external_touch(&mut l, &waiting_cli, true, &ctx(&p, 20_000));
    assert!(l.get(&ttl).is_none(), "ttl passed");
    // ttl 이 풀어 준 몫으로 기다리던 요청이 승인된다. 승인 뒤에는 heartbeat 를 보지 않는다.
    assert_eq!(l.get(&waiting_cli).unwrap().state, EntryState::Granted);
    external_touch(&mut l, &waiting_cli, false, &ctx(&p, 200_000));
    assert!(l.get(&waiting_cli).is_some());

    let mut stalled = req(Some(1), 8);
    stalled.wait = true;
    let stalled = id(external_reserve(&mut l, stalled, &ctx(&p, 200_000)));
    assert_eq!(l.get(&stalled).unwrap().state, EntryState::Waiting);
    external_touch(
        &mut l,
        &waiting_cli,
        false,
        &ctx(&p, 200_000 + HEARTBEAT_TIMEOUT_MS + 1),
    );
    assert!(l.get(&stalled).is_none(), "heartbeat lost while waiting");
}

#[test]
fn a_waiting_reservation_whose_owner_died_does_not_take_the_share_a_runner_returns() {
    let p = probe();
    // 등록 때는 주인의 생존을 판정할 수 없어 항목이 남는다.
    p.unknown_pid.set(2);
    let c = ctx(&p, 10);
    let mut l = Ledger::default();
    let all = Amount {
        cpu_millis: 0,
        memory_mib: 16 * GI,
    };
    assert_eq!(
        runner_request(&mut l, 1, "t", all, &c),
        GateDecision::Granted
    );
    let b = id(external_reserve(&mut l, req(Some(2), 8), &c));
    assert_eq!(l.get(&b).map(|e| e.state), Some(EntryState::Waiting));
    // 기다리는 동안 주인이 끝났다. runner 몫을 판정 없이 지운 뒤의 판정이 그 항목을 승인하지 않는다.
    p.unknown_pid.set(0);
    assert!(runner_forget(&mut l, 1, "t"));
    settle(&mut l, &c, None);
    assert!(
        l.get(&b).is_none(),
        "a reservation of a dead owner was judged"
    );
}

#[test]
fn a_reservation_that_expires_as_it_is_registered_is_not_granted() {
    let p = probe();
    let c = ctx(&p, 10);
    let mut l = Ledger::default();
    let mut r = req(None, 1);
    r.ttl_ms = Some(0);
    let rid = id(external_reserve(&mut l, r, &c));
    assert!(l.get(&rid).is_none(), "an expired reservation was granted");
}

#[test]
fn a_heartbeat_after_the_timeout_does_not_revive_the_entry() {
    let p = probe();
    let mut l = Ledger::default();
    let _full = id(external_reserve(&mut l, req(None, 16), &ctx(&p, 0)));
    let mut waiting = req(Some(1), 8);
    waiting.wait = true;
    let waiting = id(external_reserve(&mut l, waiting, &ctx(&p, 0)));
    assert_eq!(l.get(&waiting).unwrap().state, EntryState::Waiting);
    external_touch(&mut l, &waiting, true, &ctx(&p, HEARTBEAT_TIMEOUT_MS + 1));
    assert!(
        l.get(&waiting).is_none(),
        "the late heartbeat finds no entry"
    );
}

#[test]
fn the_same_request_key_returns_the_existing_entry() {
    let p = probe();
    let mut l = Ledger::default();
    let mut r = req(Some(1), 4);
    r.request_key = Some("k-1".into());
    let first = id(external_reserve(&mut l, r.clone(), &ctx(&p, 0)));
    let again = id(external_reserve(&mut l, r, &ctx(&p, 5)));
    assert_eq!(first, again);
    assert_eq!(l.entries.len(), 1);
}

#[test]
fn a_late_release_of_an_old_id_does_not_free_a_new_reservation() {
    let p = probe();
    let mut l = Ledger::default();
    let old = id(external_reserve(&mut l, req(Some(1), 4), &ctx(&p, 0)));
    assert!(external_release(&mut l, &old, &ctx(&p, 1)));
    let new = id(external_reserve(&mut l, req(Some(1), 4), &ctx(&p, 2)));
    assert_ne!(old, new);
    assert!(!external_release(&mut l, &old, &ctx(&p, 3)));
    assert!(l.get(&new).is_some());
    // 예약 id 가 아닌 runner 항목은 외부 반환으로 지우지 않는다.
    runner_request(&mut l, 1, "t", Amount::default(), &ctx(&p, 4));
    let runner = l
        .entries
        .iter()
        .find(|e| e.id.starts_with('r'))
        .unwrap()
        .id
        .clone();
    assert!(!external_release(&mut l, &runner, &ctx(&p, 5)));
}

#[test]
fn a_new_boot_returns_every_external_reservation() {
    let p = probe();
    let mut l = Ledger::default();
    assert_eq!(external_boot_check(&mut l, Some("boot-a")), 0);
    id(external_reserve(&mut l, req(Some(1), 4), &ctx(&p, 0)));
    runner_request(&mut l, 1, "t", Amount::default(), &ctx(&p, 0));
    assert_eq!(external_boot_check(&mut l, Some("boot-a")), 0);
    assert_eq!(external_boot_check(&mut l, Some("boot-b")), 1);
    assert_eq!(l.entries.len(), 1);
    assert_eq!(external_boot_check(&mut l, None), 0);
}

#[test]
fn the_system_probe_keeps_a_live_owner_and_drops_a_reaped_one() {
    let me = std::process::id();
    let started = crate::platform::process_start::start_time(me);
    assert_eq!(SystemProbe.same_process(me, started), Some(true));
    let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
        .args(if cfg!(windows) {
            &["/C", "exit"][..]
        } else {
            &[][..]
        })
        .spawn()
        .expect("spawn");
    let pid = child.id();
    child.wait().expect("reap");
    drop(child);
    assert_eq!(SystemProbe.same_process(pid, Some(1)), Some(false));
}
