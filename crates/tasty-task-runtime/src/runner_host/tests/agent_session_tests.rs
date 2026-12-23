//! 다른 task 가 쓴 세션을 이어 쓰는 경로. `from_input` 은 입력에 든 세션 값을 읽는다.

use super::*;

/// source task 를 surface 7 에서 한 턴 돌려 끝낸다.
fn finish_on_surface_7(exec: &mut HostExecutor, ctx: &RunnerContext, source: &Task) {
    let h = dispatch(exec, ctx, source);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    ctx.agent_turns.report(7, "claude", ours(ctx, 7));
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("worked".into()))),
    );
    assert!(matches!(exec.poll(&h), PollOutcome::Done(_)));
    exec.release_permit(&source.id);
}

fn dispatch_error(exec: &mut HostExecutor, task: &Task) -> String {
    match exec.dispatch(task) {
        DispatchOutcome::PermanentFail(e) => e,
        _ => panic!("dispatch should have failed"),
    }
}

/// 세션 값을 입력의 `session` 필드로 받는 task. 앞 실행이 쓴 surface 7 의 세션을 준다.
fn takes_session(ctx: &RunnerContext) -> Task {
    continues_on(ctx, 7, false)
}

fn continues_on(ctx: &RunnerContext, surface: u32, closes: bool) -> Task {
    let rules = json!({"input_schema": {"type": "object", "fields": {
        "session": {"type": "object", "fields": {
            "provider": {"type": "string"}, "surface_id": {"type": "int64"}}}}}});
    let session = AgentSession::FromInput {
        pointer: "/session".into(),
        close_when_done: closes,
    };
    let input = json!({"session": {"provider": "claude", "surface_id": surface}});
    create_in(ctx, 1, session, rules, input)
}

/// 이어받은 세션은 `close_when_done` 을 적은 task 가 끝날 때 닫는다. task 가 열지 않은 세션은 닫지 않는다.
#[test]
fn a_session_taken_over_is_closed_only_when_a_task_opened_it() {
    let closed = |surface: u32, closes: bool| {
        let (_td, ctx) = fresh_ctx();
        let fake = FakeProvider::install(&ctx, "idle");
        let mut exec = HostExecutor::new(ctx.clone());
        // 새 세션은 surface 42 에 열린다.
        let new = serde_json::from_value(json!({"kind": "new"})).expect("session");
        let opener = create(&ctx, new, untyped());
        let h = dispatch(&mut exec, &ctx, &opener);
        wait_spawned(&mut exec, &ctx, &opener, &h);
        exec.release_permit(&opener.id);
        let next = continues_on(&ctx, surface, closes);
        let h = dispatch(&mut exec, &ctx, &next);
        assert!(matches!(exec.poll(&h), PollOutcome::Active));
        assert!(fake.sent("surface.close").is_empty());
        exec.release_permit(&next.id);
        let closing = closes && surface == 42;
        let until = Instant::now() + Duration::from_secs(if closing { 10 } else { 1 });
        tasty_utils::test_wait::holds_by(until, || !fake.sent("surface.close").is_empty());
        let sent = fake.sent("surface.close");
        sent.iter()
            .map(|p| p["surface_id"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(closed(42, true), [json!(42)]);
    assert!(closed(42, false).is_empty());
    assert!(closed(7, true).is_empty());
}

/// 지시를 보내지 못한 task 는 세션을 쓰지 않았으므로 닫지 않는다. 그 세션에서는 다른 턴이 돌고 있다.
#[test]
fn a_session_busy_with_another_turn_is_not_closed_by_a_task_that_never_got_it() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let new = serde_json::from_value(json!({"kind": "new"})).expect("session");
    let opener = create(&ctx, new, untyped());
    let h = dispatch(&mut exec, &ctx, &opener);
    wait_spawned(&mut exec, &ctx, &opener, &h);
    exec.release_permit(&opener.id);
    fake.set("active");
    let next = continues_on(&ctx, 42, true);
    let h = dispatch(&mut exec, &ctx, &next);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert!(fake.sent(".tell").is_empty());
    exec.release_permit(&next.id);
    let until = Instant::now() + Duration::from_secs(1);
    tasty_utils::test_wait::holds_by(until, || !fake.sent("surface.close").is_empty());
    assert!(fake.sent("surface.close").is_empty());

    // 대조: 턴이 끝난 뒤에 차지한 task 는 닫는다.
    fake.set("idle");
    let last = continues_on(&ctx, 42, true);
    let h = dispatch(&mut exec, &ctx, &last);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    exec.release_permit(&last.id);
    let until = Instant::now() + Duration::from_secs(10);
    assert!(tasty_utils::test_wait::holds_by(until, || {
        !fake.sent("surface.close").is_empty()
    }));
}

/// 세션은 값으로 넘어간다. `from_input` 세션은 입력에 든 값의 surface 에 지시를 보낸다. 값 대신 고정 surface 를 쓰면 surface 가 달라져 잡힌다.
#[test]
fn a_from_input_session_tells_the_session_in_its_input() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let work = create(&ctx, existing(), untyped());
    finish_on_surface_7(&mut exec, &ctx, &work);
    let fix = takes_session(&ctx);
    let h = dispatch(&mut exec, &ctx, &fix);
    let DispatchHandle::AgentTurn { surface_id, .. } = &h else {
        panic!("expected an agent turn handle");
    };
    assert_eq!(*surface_id, 7);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let tells = fake.sent(".tell");
    assert_eq!(tells.len(), 2, "source 의 지시와 이 task 의 지시");
    assert_eq!(tells[1]["surface_id"], 7);
    assert_eq!(
        ctx.agent_turns.get(7).expect("bound").task,
        fix.id,
        "세션은 이어 쓰는 task 의 회차에 묶인다"
    );
}

/// 입력으로 받은 세션이 닫혀 있으면 지시를 보내지 않고 `agent_unavailable` 로 끝난다.
#[test]
fn a_from_input_session_that_is_closed_fails_as_unavailable() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let work = create(&ctx, existing(), untyped());
    finish_on_surface_7(&mut exec, &ctx, &work);
    fake.set("exited");
    let fix = takes_session(&ctx);
    let error = dispatch_error(&mut exec, &fix);
    assert_eq!(
        FailureCode::parse_message(&error),
        Some(FailureCode::AgentUnavailable),
        "{error}"
    );
    assert!(error.contains("surface 7 is closed"), "{error}");
    assert_eq!(fake.sent(".tell").len(), 1, "닫힌 세션에는 보내지 않는다");
}

/// 새 세션을 띄우는 agent task 는 spawn 이 답할 때까지 그 종류의 세션 몫을 예약에 함께 잡고, 답이
/// 오면 돌려준다. 그 뒤 세션의 몫은 surface 항목 하나로만 잡힌다. 귀속을 빼면 예약에 세션 몫이
/// 남아 이 시험이 잡는다.
#[test]
fn a_new_session_holds_its_share_only_until_the_spawn_answers() {
    use tasty_agent::budget::{Amount, EntryOrigin, LedgerStore};

    let share = Amount {
        cpu_millis: 500,
        memory_mib: 1024,
    };
    let (_td, ctx) = fresh_ctx();
    let _fake = FakeProvider::install(&ctx, "idle");
    ctx.budget
        .set_session_amounts([("claude".to_string(), share)].into());
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(
        &ctx,
        AgentSession::New {
            parent_surface: Some(3),
            cwd: None,
            options: None,
            close_when_done: false,
        },
        untyped(),
    );
    let ledger = |ctx: &RunnerContext| {
        ctx.with_store(|mem| LedgerStore::new(mem, HOST_OWNER).load().expect("ledger"))
    };
    let reserved = |ctx: &RunnerContext| {
        ledger(ctx)
            .entries
            .iter()
            .find(|e| matches!(e.origin, EntryOrigin::Runner { .. }))
            .map(|e| e.amount)
    };
    let h = dispatch(&mut exec, &ctx, &task);
    assert_eq!(
        reserved(&ctx),
        Some(share),
        "요구량 선언이 없어도 세션 몫을 잡는다"
    );
    // 본체가 그 surface 의 생성을 확정하며 세션을 알린다.
    ctx.budget
        .session_opened(42, "e:1".to_string(), Some("claude".to_string()));
    wait_spawned(&mut exec, &ctx, &task, &h);
    assert_eq!(
        reserved(&ctx),
        Some(Amount::default()),
        "세션 몫을 돌려줬다"
    );
    let sessions: Vec<(u32, Amount)> = ledger(&ctx)
        .entries
        .iter()
        .filter_map(|e| match &e.origin {
            EntryOrigin::Direct { surface_id, .. } => Some((*surface_id, e.amount)),
            _ => None,
        })
        .collect();
    assert_eq!(
        sessions,
        vec![(42, share)],
        "세션은 surface 항목 하나로 잡힌다"
    );
    assert!(
        !ctx.budget.has_pending_sessions(),
        "반영한 알림은 저장 뒤 지운다"
    );
}
