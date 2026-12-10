use tasty_memory::{ListOpts, MemoryStore, Scope};

use super::*;

const GI: u32 = 1024;

fn snap(now_ms: u64) -> Snap {
    Snap {
        budget: Budget {
            cpu_millis: None,
            memory_mib: Some(8 * GI),
        },
        now_ms,
        pressure: budget::PressureReading::Unmeasured,
    }
}

fn request(gib: u32, wait: bool, key: &str) -> ReserveRequest {
    ReserveRequest {
        amount: budget::Amount {
            cpu_millis: 0,
            memory_mib: gib * GI,
        },
        holder: "ci".into(),
        owner_pid: None,
        owner_start: None,
        ttl_ms: Some(u64::MAX / 2),
        wait,
        request_key: Some(key.into()),
    }
}

fn reserved_id(out: Result<Reserved, AgentError>) -> String {
    out.unwrap().unwrap().unwrap().entry.id
}

/// 장부 키의 값과 쓰기 기록(버전·시각)까지 담은 모습.
fn raw_ledger(mem: &MemoryStore) -> Vec<String> {
    mem.list(&Scope::Global, &ListOpts::default())
        .unwrap()
        .into_iter()
        .filter(|e| e.key.starts_with("tasty.budget."))
        .map(|e| format!("{e:?}"))
        .collect()
}

#[test]
fn a_registration_sent_again_with_the_same_key_gets_the_same_id() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    let first = reserved_id(reserve_body(
        &mut mem,
        request(2, false, "cli-1-1"),
        &snap(1),
    ));
    // 첫 응답을 잃은 CLI 가 같은 키로 다시 보낸다.
    let again = reserved_id(reserve_body(
        &mut mem,
        request(2, false, "cli-1-1"),
        &snap(2),
    ));
    assert_eq!(first, again);
    let ledger = LedgerStore::new(&mut mem, HOST_OWNER).load().unwrap();
    assert_eq!(ledger.entries.len(), 1, "one ledger entry");
}

#[test]
fn a_get_without_heartbeat_does_not_write_the_ledger() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    reserved_id(reserve_body(&mut mem, request(8, false, "full"), &snap(1)));
    let waiting = reserved_id(reserve_body(&mut mem, request(4, true, "w"), &snap(1)));
    let before = raw_ledger(&mem);
    let view = get_body(&mut mem, &waiting, false, &snap(2))
        .unwrap()
        .unwrap();
    assert_eq!(view.entry.state, budget::EntryState::Waiting);
    assert_eq!(raw_ledger(&mem), before);
}

#[test]
fn a_heartbeat_for_an_entry_past_the_heartbeat_timeout_is_not_found() {
    let mut mem = MemoryStore::open_in_memory().unwrap();
    reserved_id(reserve_body(&mut mem, request(8, false, "full"), &snap(1)));
    let waiting = reserved_id(reserve_body(&mut mem, request(4, true, "w"), &snap(1)));
    let late = snap(1 + budget::HEARTBEAT_TIMEOUT_MS + 1);
    assert!(get_body(&mut mem, &waiting, true, &late).unwrap().is_none());
    let resp = entry_response(None, json!(1), &waiting);
    assert_eq!(resp.error.unwrap().data.unwrap()["code"], "not_found");
}

#[test]
fn a_reservation_with_a_limit_or_an_unknown_field_is_refused() {
    let id = json!(1);
    for params in [
        json!({"holder": "ci", "ttl_ms": 1000, "memory": "1Gi", "limit": {"memory": "2Gi"}}),
        json!({"holder": "ci", "ttl_ms": 1000, "gpu": "1"}),
    ] {
        let err = amount_param(&params, &id).unwrap_err();
        assert_eq!(err.error.unwrap().code, -32602, "{params}");
    }
    let ok = json!({"holder": "ci", "ttl_ms": 1000, "memory": "1Gi", "wait": false,
        "request_key": "k", "owner_pid": 1, "owner_start": 2, "cpu": "1"});
    assert!(amount_param(&ok, &id).is_ok());
}

#[test]
fn a_reservation_that_would_expire_as_it_is_registered_is_refused() {
    let id = json!(1);
    let err = owner_params(&json!({"holder": "ci", "ttl_ms": 0}), &id).unwrap_err();
    assert_eq!(err.error.unwrap().code, -32602);
    let err = owner_params(&json!({"holder": "ci"}), &id).unwrap_err();
    assert_eq!(err.error.unwrap().code, -32602);
    assert_eq!(
        owner_params(&json!({"ttl_ms": 1, "owner_pid": 7}), &id).unwrap(),
        (Some(7), None, Some(1))
    );
}
