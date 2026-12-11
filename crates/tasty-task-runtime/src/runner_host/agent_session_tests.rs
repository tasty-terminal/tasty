//! `from_task` 세션: dispatch 가 source task 의 마지막 회차가 쓴 세션을 읽어 그 세션에 지시를 보낸다.

use super::*;

fn from_task(source: &Task) -> AgentSession {
    AgentSession::FromTask {
        task: source.id.clone(),
    }
}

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

/// source 가 쓴 세션으로 지시가 간다. 세션 해석을 고정 값으로 되돌리면 surface 가 달라져 잡힌다.
#[test]
fn a_from_task_session_tells_the_session_its_source_used() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let work = create(&ctx, existing(), v2());
    finish_on_surface_7(&mut exec, &ctx, &work);
    let fix = create(&ctx, from_task(&work), v2());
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

/// 닫힌 세션은 지시를 보내지 않고 `agent_unavailable` 로 끝난다.
#[test]
fn a_from_task_session_that_is_closed_fails_as_unavailable() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let work = create(&ctx, existing(), v2());
    finish_on_surface_7(&mut exec, &ctx, &work);
    fake.set("exited");
    let fix = create(&ctx, from_task(&work), v2());
    let error = dispatch_error(&mut exec, &fix);
    assert_eq!(
        FailureCode::parse_message(&error),
        Some(FailureCode::AgentUnavailable),
        "{error}"
    );
    assert!(error.contains("surface 7 is closed"), "{error}");
    assert_eq!(fake.sent(".tell").len(), 1, "닫힌 세션에는 보내지 않는다");
}

/// 세션을 쓴 적 없는 source(아직 실행 전)와 없는 source 는 `agent_unavailable` 이다.
#[test]
fn a_from_task_session_without_a_source_session_fails_as_unavailable() {
    let (_td, ctx) = fresh_ctx();
    let _fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let work = create(&ctx, existing(), v2());
    let fix = create(&ctx, from_task(&work), v2());
    let error = dispatch_error(&mut exec, &fix);
    assert!(error.contains("has not used a session"), "{error}");
    let missing = create(
        &ctx,
        AgentSession::FromTask {
            task: "gone".into(),
        },
        v2(),
    );
    let error = dispatch_error(&mut exec, &missing);
    assert_eq!(
        FailureCode::parse_message(&error),
        Some(FailureCode::AgentUnavailable),
        "{error}"
    );
    assert!(error.contains("task not found"), "{error}");
}
