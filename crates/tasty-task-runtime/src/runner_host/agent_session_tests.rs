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

/// 세션을 연 리소스가 있는 job 을 끝까지 돌리고 runner tick 의 판정을 부른다. 결과 문서의
/// `resources` 를 돌려준다.
fn returned_after_tick(session_state: &str) -> (Value, Vec<Value>) {
    use tasty_agent::task::workflow::{record, run::WorkflowSpec};
    use tasty_agent::task::{AgentLink, Completion, TaskResult};

    let (_td, ctx) = fresh_ctx();
    tasty_test_support::namespace_owners::publish_fixture();
    let fake = FakeProvider::install(&ctx, session_state);
    let spec: WorkflowSpec = serde_json::from_value(json!({"contract_version": 2, "jobs": [
        {"id": "issue", "resources": {"worker": {"opened_by": "work"}},
         "graph": {"tasks": [{"id": "work", "command": {
            "kind": "agent", "provider": "claude", "workspace_id": 1,
            "session": {"kind": "new", "parent_surface": 3}, "instruction": "work"}}]}}]}))
    .expect("spec");
    let seq = ctx.agent_seq.clone();
    let run = ctx.with_store(|mem| {
        let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
        let plan = store.plan_workflow(1, spec, 1).expect("plan");
        store.submit_workflow(&plan).expect("submit");
        store.judge_workflow_run(1, &plan.run_id, 2).expect("open");
        let id = "work".to_string();
        store
            .set_state(1, &id, TaskState::Running, 3)
            .expect("running");
        let attempt = store.get(1, &id).unwrap().unwrap().attempt.unwrap().id;
        let link = AgentLink {
            provider: "claude".into(),
            surface_id: 42,
            awaiting_input_since: None,
        };
        assert!(store.set_agent_link(1, &id, &attempt, link).unwrap());
        let result = TaskResult {
            exit_code: None,
            output: Some(json!({ report::FINAL_ANSWER: "done", report::SURFACE_ID: 42 })),
            error: None,
        };
        store
            .complete(1, &id, Completion::succeeded(None, result), 4)
            .expect("complete");
        plan.run_id
    });
    crate::workflow_run::judge_open_runs(&ctx, 1);
    let doc = ctx.with_store(|mem| {
        record::read_job(&*mem, 1, &run, "issue")
            .unwrap()
            .expect("job record")
            .result
            .expect("the tick finished the job")
    });
    (doc["resources"].clone(), fake.sent(".state"))
}

/// runner tick 은 판정 직전에 provider 에 세션 상태를 물어, 열려 있는 세션을 id 로 돌려준다.
#[test]
fn the_tick_measures_the_session_and_returns_the_open_one() {
    let (resources, asked) = returned_after_tick("idle");
    assert_eq!(asked, vec![json!({ "surface_id": 42 })]);
    assert_eq!(resources["worker"]["surface_id"], 42);
    assert_eq!(resources["worker"]["expected"], true);
    assert!(resources["worker"].get("info").is_none(), "{resources}");
}

/// 남을 예정이던 세션이 닫혀 있으면 그 이름에 오류 개체와 `info` 가 온다.
#[test]
fn the_tick_returns_an_error_for_an_expected_session_that_is_closed() {
    let (resources, _) = returned_after_tick("exited");
    assert_eq!(resources["worker"]["error"]["surface_id"], 42);
    assert!(resources["worker"]["info"].is_string(), "{resources}");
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
            parent_surface: 3,
            cwd: None,
        },
        v2(),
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
