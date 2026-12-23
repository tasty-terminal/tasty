//! 새 세션의 `<provider>.spawn` 을 기다리는 동안 러너가 다른 task 를 진행하는지 본다.

use std::time::{Duration, Instant};

use serde_json::json;
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, PollOutcome, TaskExecutor};
use tasty_agent::task::FailureCode;
use tasty_agent::task::agent::{AgentSession, report};
use tasty_agent::task::contract::FailureStage;
use tasty_agent::{TaskResult, TaskState, TaskStore};
use tasty_memory::HOST_OWNER;

use super::{FakeProvider, create, dispatch, existing, ours, v2, wait_spawned};
use crate::agent_turns::{TurnEnd, TurnEvent};
use crate::runner_host::tests::fresh_ctx;
use crate::runner_host::{HostExecutor, load_dispatch_handle};

fn new_session() -> AgentSession {
    AgentSession::New {
        parent_surface: Some(3),
        cwd: None,
        options: None,
        close_when_done: false,
    }
}

#[test]
fn spawn_nests_opaque_options_and_omits_empty_objects() {
    for options in [
        None,
        Some(json!({})),
        Some(json!({
            "model": "custom", "reasoning": "highest", "tokens": 12345,
            "workspace": 99, "surface": 99, "cwd": "/other", "prompt": "other",
            "future": {"value": ["${task.previous.output}", null, true]}
        })),
    ] {
        let (_td, ctx) = fresh_ctx();
        let fake = FakeProvider::install_with(&ctx, "idle", true);
        let mut exec = HostExecutor::new(ctx.clone());
        let mut session = json!({"kind": "new", "parent_surface": 3, "cwd": "/work"});
        if let Some(options) = &options {
            session["options"] = options.clone();
        }
        let created = create(&ctx, serde_json::from_value(session).unwrap(), v2());
        let task = ctx.with_store(|mem| {
            TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
                .get(1, &created.id)
                .unwrap()
                .unwrap()
        });
        let handle = dispatch(&mut exec, &ctx, &task);
        let spawn = fake.held_spawn();
        let params = &spawn.request.params;
        assert_eq!(params["workspace"], "1");
        assert_eq!(params["surface"], 3);
        assert_eq!(params["cwd"], "/work");
        assert!(params["prompt"].as_str().unwrap().starts_with("review"));
        assert!(params.get("model").is_none());
        assert_eq!(
            params.get("options"),
            options
                .as_ref()
                .filter(|v| !v.as_object().unwrap().is_empty()),
        );
        FakeProvider::answer_spawn(spawn);
        wait_spawned(&mut exec, &ctx, &task, &handle);
    }
}

#[test]
fn prior_task_output_supplies_spawn_options_or_fails_before_spawn() {
    for (output, accepted) in [
        (
            json!({"pick/one": {"model": "custom", "tokens": 9223372036854775807_i64}}),
            true,
        ),
        (json!({"pick/one": {}}), true),
        (json!({"pick/one": ["custom"]}), false),
        (json!({}), false),
    ] {
        let (_td, ctx) = fresh_ctx();
        ctx.workflow_workspace
            .store(1, std::sync::atomic::Ordering::Release);
        tasty_test_support::namespace_owners::publish_fixture();
        let fake = FakeProvider::install_with(&ctx, "idle", true);
        let mut exec = HostExecutor::new(ctx.clone());
        let task = ctx.with_store(|mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref());
            let graph = json!({"contract_version": 2, "tasks": [
                {"id": "choose", "command": {"kind": "custom", "ipc_method": "system.ping"},
                 "output_schema": {"type": "json"}},
                {"id": "work", "command": {"kind": "agent", "provider": "claude",
                     "session": {"kind": "new"}, "instruction": "review"},
                 "input_schema": {"type": "object", "fields": {"selection": {"type": "json"}}},
                 "bindings": {"selection": {"from_task": "choose"}},
                 "input_mapping": {"session_options": "/selection/pick~1one"}}
            ]});
            store
                .submit_graph(1, serde_json::from_value(graph).unwrap(), 0)
                .unwrap();
            let choose = "choose".to_string();
            store.set_state(1, &choose, TaskState::Running, 1).unwrap();
            store
                .set_result(
                    1,
                    &choose,
                    TaskResult {
                        exit_code: None,
                        output: Some(output.clone()),
                        error: None,
                    },
                )
                .unwrap();
            store
                .set_state(1, &choose, TaskState::Succeeded, 2)
                .unwrap();
            store.get(1, &"work".into()).unwrap().unwrap()
        });
        let handle = if accepted {
            Some(dispatch(&mut exec, &ctx, &task))
        } else {
            let outcome = exec.dispatch(&task);
            assert!(
                matches!(outcome, DispatchOutcome::PermanentFail(_)),
                "{outcome:?}"
            );
            None
        };
        let stored = ctx.with_store(|mem| {
            TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
                .get(1, &task.id)
                .unwrap()
                .unwrap()
        });
        assert_eq!(stored.command, task.command);
        let snapshot = stored.input_snapshot.unwrap();
        if let Some(handle) = handle {
            let spawn = fake.held_spawn();
            let expected = output["pick/one"].as_object().unwrap();
            assert_eq!(&snapshot.execution.session_options, expected);
            assert_eq!(
                spawn.request.params.get("options"),
                (!expected.is_empty()).then_some(&output["pick/one"])
            );
            FakeProvider::answer_spawn(spawn);
            wait_spawned(&mut exec, &ctx, &task, &handle);
        } else {
            let failure = snapshot.failure.unwrap();
            assert_eq!(failure.stage, FailureStage::Input);
            assert_eq!(
                failure.location.as_deref(),
                Some("/input_mapping/session_options")
            );
            assert!(fake.sent(".spawn").is_empty());
        }
    }
}

/// spawn 이 답하기 전에도 dispatch 는 바로 돌아오고, 같은 executor 의 다른 task 가 진행된다.
#[test]
fn a_slow_spawn_does_not_hold_up_other_tasks() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "idle", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let spawning = create(&ctx, new_session(), v2());
    // spawn 은 시험이 답할 때까지 답이 없으므로 dispatch 가 돌아온 것이 기다리지 않았다는 뜻이다.
    let DispatchOutcome::Started(spawn_handle) = exec.dispatch(&spawning) else {
        panic!("dispatch did not start");
    };
    let spawn = fake.held_spawn();
    // 다른 task 는 spawn 의 응답을 기다리지 않고 지시를 보낸다.
    let other = create(&ctx, existing(), v2());
    let other_handle = dispatch(&mut exec, &ctx, &other);
    assert!(matches!(exec.poll(&other_handle), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 1);
    assert_eq!(
        ctx.agent_turns.holder(42),
        None,
        "the spawn has not answered"
    );
    assert!(matches!(exec.poll(&spawn_handle), PollOutcome::Active));
    FakeProvider::answer_spawn(spawn);

    let until = Instant::now() + Duration::from_secs(10);
    assert!(
        tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(10), |_| ctx
            .agent_turns
            .holder(42)
            .is_some()),
        "the spawn never bound its session"
    );
    assert_eq!(ctx.agent_turns.holder(42), Some(spawning.id.clone()));
    ctx.agent_turns.report(
        42,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("spawned".into()))),
    );
    // poll 은 끝난 spawn 의 결과를 거두기만 한다. 마지막 읽기로 쓴다.
    let mut outcome = PollOutcome::Active;
    assert!(
        tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(10), |_| {
            outcome = exec.poll(&spawn_handle);
            !matches!(outcome, PollOutcome::Active)
        }),
        "the spawn task never finished"
    );
    let PollOutcome::Done(r) = outcome else {
        panic!("expected done, got {outcome:?}");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "spawned");
    assert_eq!(fake.sent(".spawn").len(), 1, "spawn 은 한 번만 보낸다");

    ctx.agent_turns.report(7, "claude", ours(&ctx, 7));
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("told".into()))),
    );
    let PollOutcome::Done(r) = exec.poll(&other_handle) else {
        panic!("expected the other task to finish");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "told");
}

/// 늦게 뜬 세션을 닫는 `surface.close` 는 제품 스레드가 보낸다.
fn wait_closed(fake: &FakeProvider) -> Vec<serde_json::Value> {
    let until = Instant::now() + Duration::from_secs(5);
    tasty_utils::test_wait::holds_by(until, || !fake.sent("surface.close").is_empty());
    fake.sent("surface.close")
}

/// 상한까지 답하지 않은 spawn 은 task 를 끝내고, 그 뒤에 뜬 세션은 task 가 닫는다.
#[test]
fn a_session_that_starts_after_the_task_gave_up_is_closed() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "idle", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, new_session(), v2());
    let h = dispatch(&mut exec, &ctx, &task);
    let spawn = fake.held_spawn();
    exec.late
        .spawns
        .get_mut(&task.id)
        .expect("waiting spawn")
        .give_up_at = Instant::now();
    let PollOutcome::Failed(e) = exec.poll(&h) else {
        panic!("expected the task to give up");
    };
    assert_eq!(
        FailureCode::parse_message(&e),
        Some(FailureCode::AgentUnavailable)
    );
    assert!(e.contains("no reply within 30s"), "{e}");
    FakeProvider::answer_spawn(spawn);
    let closed = wait_closed(&fake);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["surface_id"], 42);
    assert_eq!(ctx.agent_turns.holder(42), None);
}

/// spawn 을 기다리는 동안 취소하면 뒤에 뜬 세션을 닫는다.
#[test]
fn a_session_that_starts_after_the_task_was_cancelled_is_closed() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "idle", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, new_session(), v2());
    dispatch(&mut exec, &ctx, &task);
    let spawn = fake.held_spawn();
    exec.release_permit(&task.id);
    FakeProvider::answer_spawn(spawn);
    let closed = wait_closed(&fake);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["surface_id"], 42);
    assert_eq!(ctx.agent_turns.holder(42), None);
}

/// 응답이 이미 와서 묶인 뒤 넘겨받기 전에 취소해도 묶음을 풀고 세션을 닫는다.
#[test]
fn a_bound_session_not_yet_taken_is_closed_on_cancel() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, new_session(), v2());
    dispatch(&mut exec, &ctx, &task);
    let until = Instant::now() + Duration::from_secs(5);
    assert!(
        tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(5), |_| ctx
            .agent_turns
            .holder(42)
            .is_some()),
        "the spawn never bound its session"
    );
    exec.release_permit(&task.id);
    assert_eq!(ctx.agent_turns.holder(42), None);
    let closed = wait_closed(&fake);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["surface_id"], 42);
}

/// spawn 을 기다리는 동안의 저장 handle 은 응답 대기다. 재시작하면 다시 보내지 않고 결과 불명이다.
#[test]
fn a_restart_while_the_spawn_is_waiting_sees_an_unanswered_request() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "idle", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, new_session(), v2());
    dispatch(&mut exec, &ctx, &task);
    let spawn = fake.held_spawn();
    assert_eq!(spawn.request.method, "claude.spawn");
    match load_dispatch_handle(&ctx, 1, &task.id) {
        Some(DispatchHandle::AwaitDispatchAnswer { ipc_method, .. }) => {
            assert_eq!(ipc_method, spawn.request.method)
        }
        other => panic!("expected a stored answer wait, got {other:?}"),
    }
    drop(spawn);
}

/// 러너가 멈춰 executor 가 사라져도 뒤에 뜬 세션을 닫는다.
#[test]
fn a_session_that_starts_after_the_runner_stopped_is_closed() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "idle", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, new_session(), v2());
    dispatch(&mut exec, &ctx, &task);
    let spawn = fake.held_spawn();
    drop(exec);
    FakeProvider::answer_spawn(spawn);
    let closed = wait_closed(&fake);
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0]["surface_id"], 42);
    assert_eq!(ctx.agent_turns.holder(42), None);
}
