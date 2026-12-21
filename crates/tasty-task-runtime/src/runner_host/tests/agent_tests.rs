//! agent task 실행을 가짜 provider 로 결정적으로 시험한다. provider 는 `<p>.state` 에 정해 둔
//! 상태로 답하고 `<p>.tell`·`<p>.spawn` 호출을 기록한다. 턴 보고는 표에 직접 넣는다.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::runner::{DispatchHandle, DispatchOutcome, PollOutcome, TaskExecutor};
use tasty_agent::task::agent::{AgentSession, report};
use tasty_agent::task::contract::TaskContract;
use tasty_agent::task::{FailureCode, TaskCreateOpts};
use tasty_agent::{OnFailure, Task, TaskCommand, TaskState, TaskStore};
use tasty_ipc::server::IpcCommand;
use tasty_memory::HOST_OWNER;

use super::HostExecutor;
use crate::agent_turns::{StartPrompt, TurnEnd, TurnEvent};
use crate::runner_host::scripted_ipc::{self, Scripted, Step};
use crate::runner_host::tests::fresh_ctx;
use crate::runner_host::{RunnerContext, load_dispatch_handle};

/// 가짜 provider. 상태를 바꾸며 호출을 기록한다. 명령은 보낸 쪽의 waker 안에서 답한다
/// ([`scripted_ipc`](crate::runner_host::scripted_ipc)).
struct FakeProvider {
    state: Arc<Mutex<String>>,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    ipc: Scripted,
}

impl FakeProvider {
    fn install(ctx: &RunnerContext, initial: &str) -> Self {
        Self::install_with(ctx, initial, false)
    }

    /// `hold_spawn` 이면 spawn 을 시작시킨 채 답하지 않고 시험에 넘긴다. 시험이 [`Self::held_spawn`] 으로
    /// 받아 [`Self::answer_spawn`] 으로 답한다.
    fn install_with(ctx: &RunnerContext, initial: &str, hold_spawn: bool) -> Self {
        let state = Arc::new(Mutex::new(initial.to_string()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (s, c) = (state.clone(), calls.clone());
        let ipc = scripted_ipc::install_responder(ctx, move |cmd| {
            let method = cmd.request.method.clone();
            c.lock()
                .unwrap()
                .push((method.clone(), cmd.request.params.clone()));
            if method.ends_with(".state") {
                Step::answer(json!({ "state": s.lock().unwrap().clone() }))
            } else if method.ends_with(".spawn") {
                if hold_spawn {
                    Step::Hold
                } else {
                    Step::answer(spawn_answer())
                }
            } else {
                Step::answer(json!({ "ok": true }))
            }
        });
        Self { state, calls, ipc }
    }

    /// 쥐고 있는 spawn 명령을 받는다. spawn 은 제품 스레드가 보내므로 dispatch 가 먼저 돌아올 수 있다.
    fn held_spawn(&self) -> IpcCommand {
        let until = Instant::now() + Duration::from_secs(10);
        let mut held = None;
        assert!(
            tasty_utils::test_wait::holds_by(until, || {
                held = held.take().or_else(|| self.ipc.rx.try_recv().ok());
                held.is_some()
            }),
            "the spawn never arrived"
        );
        let cmd = held.expect("held spawn");
        assert!(
            cmd.request.method.ends_with(".spawn"),
            "{}",
            cmd.request.method
        );
        cmd
    }

    /// 쥔 spawn 에 새 세션 42 로 답한다.
    fn answer_spawn(cmd: IpcCommand) {
        scripted_ipc::reply(cmd, spawn_answer());
    }

    fn set(&self, s: &str) {
        *self.state.lock().unwrap() = s.to_string();
    }

    fn sent(&self, suffix: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m.ends_with(suffix))
            .map(|(_, p)| p.clone())
            .collect()
    }
}

fn spawn_answer() -> Value {
    json!({ "child_surface_id": 42 })
}

/// surface 에 묶인 회차의 지시로 시작한 턴. 프롬프트의 표지가 그 회차 토큰이다.
fn ours(ctx: &RunnerContext, surface: u32) -> TurnEvent {
    let token = ctx.agent_turns.get(surface).expect("bound").token;
    TurnEvent::Started(StartPrompt::Seen(Some(token)))
}

fn contract(v: Value) -> TaskContract {
    serde_json::from_value(v).expect("contract")
}

/// Ready 인 v2 agent task 를 만든다.
fn create(ctx: &RunnerContext, session: AgentSession, c: TaskContract) -> Task {
    create_in(ctx, 1, 1, session, c)
}

/// workspace `ws` 에 task 를 만든다. 세션은 workspace `session_ws` 에 뜬다.
fn create_in(
    ctx: &RunnerContext,
    ws: u32,
    session_ws: u32,
    session: AgentSession,
    c: TaskContract,
) -> Task {
    tasty_test_support::namespace_owners::publish_fixture();
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .create_typed(
                TaskCreateOpts {
                    created_by_surface: None,
                    workspace_id: ws,
                    name: "review".into(),
                    command: TaskCommand::Agent {
                        provider: "claude".into(),
                        workspace_id: session_ws,
                        session,
                        instruction: "review".into(),
                        timeout_ms: None,
                    },
                    depends_on: vec![],
                    on_failure: OnFailure::Abort,
                    metadata: Value::Null,
                    now_ms: 0,
                },
                c,
            )
            .expect("create")
    })
}

/// runner 처럼 dispatch 뒤 Running 으로 만든다.
fn dispatch(exec: &mut HostExecutor, ctx: &RunnerContext, task: &Task) -> DispatchHandle {
    let DispatchOutcome::Started(h) = exec.dispatch(task) else {
        panic!("dispatch did not start");
    };
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .set_state(task.workspace_id, &task.id, TaskState::Running, 1)
            .expect("running")
    });
    h
}

/// 새 세션 task 의 spawn 이 답해 회차에 묶일 때까지 러너가 드는 handle 을 poll 한다.
/// 이어 간 `AgentTurn`(저장 handle)을 돌려준다.
fn wait_spawned(
    exec: &mut HostExecutor,
    ctx: &RunnerContext,
    task: &Task,
    h: &DispatchHandle,
) -> DispatchHandle {
    let until = Instant::now() + Duration::from_secs(10);
    let mut turn = None;
    let mut started = false;
    assert!(
        tasty_utils::test_wait::holds_by_every(until, Duration::ZERO, |last| {
            if !last && std::mem::replace(&mut started, true) {
                assert!(matches!(exec.poll(h), PollOutcome::Active));
                tasty_utils::time::sleep(Duration::from_millis(5));
            }
            turn = load_dispatch_handle(ctx, task.workspace_id, &task.id)
                .filter(|d| matches!(d, DispatchHandle::AgentTurn { .. }));
            turn.is_some()
        }),
        "the spawn never bound its session"
    );
    turn.expect("bound")
}

fn v2() -> TaskContract {
    contract(json!({ "contract_version": 2 }))
}

fn existing() -> AgentSession {
    AgentSession::Existing { surface_id: 7 }
}

/// 기존 세션에 보낸 지시는 회차 표지로 끝난다. 표지가 없는 사용자 턴은 이 회차의 턴이 아니다.
#[test]
fn the_instruction_ends_with_the_attempt_marker_and_a_user_turn_is_not_taken() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, existing(), v2());
    let h = dispatch(&mut exec, &ctx, &task);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let token = ctx.agent_turns.get(7).expect("bound").token;
    let message = fake.sent(".tell")[0]["message"]
        .as_str()
        .unwrap()
        .to_string();
    let marker = format!("[tasty-task-attempt:{token}]");
    assert!(message.trim_end().ends_with(&marker), "{message}");
    // 사용자가 그 사이 시작한 턴과 그 끝은 받지 않는다.
    ctx.agent_turns
        .report(7, "claude", TurnEvent::Started(StartPrompt::Seen(None)));
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("user's".into()))),
    );
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    ctx.agent_turns.report(7, "claude", ours(&ctx, 7));
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("mine".into()))),
    );
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "mine");
}

#[test]
fn a_busy_session_gets_no_instruction_until_it_is_idle() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "active");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, existing(), v2());
    let h = dispatch(&mut exec, &ctx, &task);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert!(
        fake.sent(".tell").is_empty(),
        "사용자의 턴에 끼어들지 않는다"
    );
    fake.set("idle");
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 1);
    assert_eq!(fake.sent(".tell")[0]["surface_id"], 7);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 1, "한 번만 보낸다");
}

#[test]
fn an_idle_session_without_a_turn_end_report_does_not_succeed() {
    let (_td, ctx) = fresh_ctx();
    let _fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, existing(), v2());
    let h = dispatch(&mut exec, &ctx, &task);
    for _ in 0..3 {
        assert!(matches!(exec.poll(&h), PollOutcome::Active));
    }
    // 이전 턴의 종료 보고(시작 보고 전)는 이 회차에 적용하지 않는다.
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("old".into()))),
    );
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    ctx.agent_turns.report(7, "claude", ours(&ctx, 7));
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("new".into()))),
    );
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "new");
}

#[test]
fn needs_input_is_recorded_as_awaiting_input_and_does_not_finish() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(&ctx, existing(), v2());
    let h = dispatch(&mut exec, &ctx, &task);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    ctx.agent_turns.report(7, "claude", ours(&ctx, 7));
    fake.set("needs_input");
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let seq = ctx.agent_seq.clone();
    let stored = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .get(1, &task.id)
            .unwrap()
            .unwrap()
    });
    let link = stored.attempt.unwrap().agent.expect("link");
    assert_eq!(link.surface_id, 7);
    assert!(link.awaiting_input_since.is_some());
    fake.set("exited");
    let PollOutcome::Failed(e) = exec.poll(&h) else {
        panic!("expected failure");
    };
    assert_eq!(
        FailureCode::parse_message(&e),
        Some(FailureCode::AgentExited)
    );
}

#[test]
fn a_second_task_on_the_same_session_waits_for_the_first() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let first = create(&ctx, existing(), v2());
    let second = create(&ctx, existing(), v2());
    let h1 = dispatch(&mut exec, &ctx, &first);
    let h2 = dispatch(&mut exec, &ctx, &second);
    exec.poll(&h1);
    exec.poll(&h2);
    assert_eq!(fake.sent(".tell").len(), 1, "두 번째 지시는 보내지 않는다");
    assert_eq!(ctx.agent_turns.holder(7), Some(first.id.clone()));
    exec.release_permit(&first.id);
    exec.poll(&h2);
    assert_eq!(fake.sent(".tell").len(), 2);
    assert_eq!(ctx.agent_turns.holder(7), Some(second.id.clone()));
}

#[test]
fn a_structured_output_needs_a_submission_and_the_new_session_is_told_how() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "active");
    let mut exec = HostExecutor::new(ctx.clone());
    let c = contract(json!({
        "contract_version": 2,
        "output_schema": { "type": "enum", "values": ["approve", "revise"] }
    }));
    let task = create(
        &ctx,
        AgentSession::New {
            parent_surface: Some(3),
            cwd: None,
            options: None,
            close_when_done: false,
        },
        c,
    );
    let h = dispatch(&mut exec, &ctx, &task);
    wait_spawned(&mut exec, &ctx, &task, &h);
    let spawned = fake.sent(".spawn");
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0]["surface"], 3);
    let prompt = spawned[0]["prompt"].as_str().unwrap();
    assert!(prompt.contains("tasty agent task-submit"), "{prompt}");
    assert!(prompt.contains(&format!("{}#1", task.id)), "{prompt}");
    // 회차 토큰은 회차 id 에서 짐작할 수 없는 값이고 턴 표의 토큰과 같다.
    let token = ctx.agent_turns.get(42).expect("bound").token;
    assert_eq!(token.len(), 32, "{token}");
    assert!(prompt.contains(&format!("--token '{token}'")), "{prompt}");
    assert!(!token.contains(&task.id), "{token}");
    // report 는 사용법을 읽는 명령 한 줄과 이 회차의 주소만 싣는다.
    let stored = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, ctx.agent_seq.as_ref())
            .get(1, &task.id)
            .unwrap()
            .unwrap()
    });
    let report = stored.report_token.expect("report token");
    assert_eq!(report.attempt, 1);
    assert_ne!(report.token, token);
    let line =
        tasty_agent::task::agent::report_line(&format!("1/1/agent/{}/{}", report.token, task.id));
    assert!(prompt.contains(&line), "{prompt}");
    assert_eq!(prompt.matches("tasty agent report").count(), 1, "{prompt}");
    // 새 세션의 첫 턴은 spawn 의 지시다. 시작 보고 없이도 종료를 받는다.
    ctx.agent_turns.report(
        42,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some("I think revise".into()))),
    );
    // 제출이 없으므로 보고에는 답만 있다. 결과 확정이 result_missing 으로 끝낸다.
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected a report without a submission");
    };
    let out = r.output.unwrap();
    assert!(out.get(report::SUBMITTED).is_none());
    assert_eq!(out[report::FINAL_ANSWER], "I think revise");
}

/// 같은 이름의 task 가 두 workspace 에서 돈다. 한쪽이 끝나 풀려도 다른 쪽의 턴은 이어지고,
/// 각자 자기 세션의 턴으로 끝난다.
/// 부모 surface 를 적지 않은 새 세션은 surface 대신 이 task 를 외부 부모로 넘겨 연다.
#[test]
fn a_new_session_without_a_parent_surface_is_opened_under_the_task() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "active");
    let mut exec = HostExecutor::new(ctx.clone());
    let session: AgentSession =
        serde_json::from_value(json!({"kind": "new"})).expect("parent_surface is optional");
    let task = create(&ctx, session, v2());
    let h = dispatch(&mut exec, &ctx, &task);
    wait_spawned(&mut exec, &ctx, &task, &h);
    let spawned = fake.sent(".spawn");
    assert_eq!(spawned.len(), 1);
    assert!(spawned[0].get("surface").is_none(), "{}", spawned[0]);
    assert_eq!(spawned[0]["parent_external"], format!("task:{}", task.id));
}

/// `close_when_done` 을 적은 새 세션은 task 가 끝나 점유를 놓을 때 닫는다. 적지 않은 세션은 그대로 둔다.
#[test]
fn a_session_marked_close_when_done_is_closed_when_the_task_ends() {
    let closes = |close_when_done: bool| {
        let (_td, ctx) = fresh_ctx();
        let fake = FakeProvider::install(&ctx, "active");
        let mut exec = HostExecutor::new(ctx.clone());
        let session: AgentSession = serde_json::from_value(
            json!({"kind": "new", "parent_surface": 3, "close_when_done": close_when_done}),
        )
        .expect("session");
        let task = create(&ctx, session, v2());
        let h = dispatch(&mut exec, &ctx, &task);
        wait_spawned(&mut exec, &ctx, &task, &h);
        assert!(fake.sent("surface.close").is_empty());
        exec.release_permit(&task.id);
        // 닫기는 스레드가 보낸다. 닫지 않는 경우에는 잠깐 지켜봐도 요청이 없어야 한다.
        let until = Instant::now() + Duration::from_secs(if close_when_done { 10 } else { 1 });
        tasty_utils::test_wait::holds_by(until, || !fake.sent("surface.close").is_empty());
        fake.sent("surface.close")
    };
    let sent = closes(true);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["surface_id"], 42);
    assert!(closes(false).is_empty());
}

#[test]
fn the_same_task_name_in_two_workspaces_keeps_its_own_turn() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec1 = HostExecutor::new(ctx.clone());
    let mut exec2 = HostExecutor::new(ctx.clone());
    let t1 = create_in(&ctx, 1, 1, existing(), v2());
    let mut t2 = t1.clone();
    t2.workspace_id = 2;
    t2.command = TaskCommand::Agent {
        provider: "claude".into(),
        workspace_id: 2,
        session: AgentSession::Existing { surface_id: 9 },
        instruction: "review".into(),
        timeout_ms: None,
    };
    let seq = ctx.agent_seq.clone();
    ctx.with_store(|mem| TaskStore::new(mem, HOST_OWNER, seq.as_ref()).put(&t2))
        .expect("put");
    assert_eq!(t1.id, t2.id);
    let h1 = dispatch(&mut exec1, &ctx, &t1);
    let h2 = dispatch(&mut exec2, &ctx, &t2);
    assert!(matches!(exec1.poll(&h1), PollOutcome::Active));
    assert!(matches!(exec2.poll(&h2), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 2);
    for (surface, answer) in [(7, "one"), (9, "two")] {
        ctx.agent_turns
            .report(surface, "claude", ours(&ctx, surface));
        ctx.agent_turns.report(
            surface,
            "claude",
            TurnEvent::Ended(TurnEnd::Answer(Some(answer.into()))),
        );
    }
    let PollOutcome::Done(r1) = exec1.poll(&h1) else {
        panic!("ws1 should finish");
    };
    assert_eq!(r1.output.unwrap()[report::FINAL_ANSWER], "one");
    exec1.release_permit(&t1.id);
    assert!(ctx.agent_turns.get(7).is_none());
    let PollOutcome::Done(r2) = exec2.poll(&h2) else {
        panic!("ws2 should still have its turn after ws1 released");
    };
    let out = r2.output.unwrap();
    assert_eq!(out[report::FINAL_ANSWER], "two");
    assert_eq!(out[report::SURFACE_ID], 9);
    assert_eq!(fake.sent(".tell").len(), 2, "다시 보내지 않는다");
}

/// 세션이 다른 workspace 에 떠도 제출 안내와 회차 기록은 task 자신의 workspace 를 쓴다.
#[test]
fn a_session_in_another_workspace_submits_to_the_task_workspace() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "active");
    let mut exec = HostExecutor::new(ctx.clone());
    let c = contract(json!({
        "contract_version": 2,
        "output_schema": { "type": "enum", "values": ["approve", "revise"] }
    }));
    let new = AgentSession::New {
        parent_surface: Some(3),
        cwd: None,
        options: None,
        close_when_done: false,
    };
    let task = create_in(&ctx, 1, 5, new, c);
    let h = dispatch(&mut exec, &ctx, &task);
    let turn = wait_spawned(&mut exec, &ctx, &task, &h);
    let spawned = fake.sent(".spawn");
    assert_eq!(spawned[0]["workspace"], "5");
    let prompt = spawned[0]["prompt"].as_str().unwrap();
    assert!(prompt.contains("--workspace 1 "), "{prompt}");
    let DispatchHandle::AgentTurn { workspace_id, .. } = &turn else {
        panic!("agent handle");
    };
    assert_eq!(*workspace_id, 1);
    assert!(ctx.agent_turns.find(1, &task.id).is_some());
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let seq = ctx.agent_seq.clone();
    let stored = ctx
        .with_store(|mem| TaskStore::new(mem, HOST_OWNER, seq.as_ref()).get(1, &task.id))
        .expect("get")
        .expect("task");
    let link = stored.attempt.and_then(|a| a.agent).expect("session link");
    assert_eq!(link.surface_id, 42);
}

/// spawn 은 일반 호출의 응답 대기(5초)보다 늦게 답할 수 있다. 그래도 회차에 묶는다.
#[test]
fn a_slow_spawn_still_binds_the_new_session() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install_with(&ctx, "active", true);
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(
        &ctx,
        AgentSession::New {
            parent_surface: Some(3),
            cwd: None,
            options: None,
            close_when_done: false,
        },
        v2(),
    );
    let h = dispatch(&mut exec, &ctx, &task);
    let spawn = fake.held_spawn();
    let general = crate::runner_host::HOST_DISPATCH_TIMEOUT;
    let bound = spawn
        .request
        .response_timeout_ms
        .expect("spawn carries its bound");
    assert!(
        u128::from(bound) > general.as_millis(),
        "spawn waits {bound}ms, no longer than a general call"
    );
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(
        ctx.agent_turns.holder(42),
        None,
        "bound before the spawn answered"
    );
    assert!(
        load_dispatch_handle(&ctx, task.workspace_id, &task.id)
            .is_some_and(|d| !matches!(d, DispatchHandle::AgentTurn { .. })),
        "bound before the spawn answered"
    );
    // 일반 호출의 상한보다 오래 지난 뒤 답한다.
    tasty_utils::time::sleep(general + Duration::from_millis(500));
    FakeProvider::answer_spawn(spawn);
    wait_spawned(&mut exec, &ctx, &task, &h);
    assert_eq!(ctx.agent_turns.holder(42), Some(task.id.clone()));
}

#[test]
fn a_restored_handle_without_a_binding_cannot_be_attributed() {
    let (_td, ctx) = fresh_ctx();
    let _fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let h = DispatchHandle::AgentTurn {
        workspace_id: 1,
        task_id: "t".into(),
        attempt_id: "t#1".into(),
        provider: "claude".into(),
        surface_id: 42,
        needs_submission: false,
        deadline_ms: None,
        pending_instruction: None,
        attempt_token: "tok".into(),
    };
    let PollOutcome::Failed(e) = exec.poll(&h) else {
        panic!("expected failure");
    };
    assert_eq!(
        FailureCode::parse_message(&e),
        Some(FailureCode::AgentUnavailable)
    );
}

/// 생성 뒤 provider 자격을 잃은 task 는 실행 직전에 거절하고 원인을 구분해 남긴다.
#[test]
fn an_unsupported_provider_is_refused_at_dispatch() {
    use tasty_test_support::namespace_owners::DISABLED;
    let (_td, ctx) = fresh_ctx();
    let mut exec = HostExecutor::new(ctx.clone());
    for (provider, reason) in [
        ("other", "no installed plugin owns the 'other' namespace"),
        (DISABLED, "that owns the 'off' namespace is disabled"),
    ] {
        let mut task = create(&ctx, existing(), v2());
        if let TaskCommand::Agent { provider: p, .. } = &mut task.command {
            *p = provider.into();
        }
        let DispatchOutcome::PermanentFail(e) = exec.dispatch(&task) else {
            panic!("expected refusal for {provider}");
        };
        assert_eq!(
            FailureCode::parse_message(&e),
            Some(FailureCode::AgentUnavailable),
            "{e}"
        );
        assert!(e.contains(reason), "{provider}: {e}");
    }
}

/// 고정 목록에 없던 커스텀 provider 도 같은 spawn·tell·state 와 턴 보고로 결과가 확정된다.
#[test]
fn a_custom_provider_plugin_runs_and_its_turn_report_finishes_the_task() {
    let (_td, ctx) = fresh_ctx();
    let fake = FakeProvider::install(&ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let mut task = create(&ctx, existing(), v2());
    if let TaskCommand::Agent { provider, .. } = &mut task.command {
        *provider = "foo".into();
    }
    let h = dispatch(&mut exec, &ctx, &task);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(
        fake.sent("foo.tell").len(),
        1,
        "foo.tell must carry the instruction"
    );
    assert!(fake.sent("claude.tell").is_empty());
    ctx.agent_turns.report(7, "foo", ours(&ctx, 7));
    ctx.agent_turns.report(
        7,
        "foo",
        TurnEvent::Ended(TurnEnd::Answer(Some("from foo".into()))),
    );
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "from foo");
}

#[test]
fn attempt_tokens_are_fresh_for_every_attempt() {
    let a = super::new_attempt_token();
    let b = super::new_attempt_token();
    assert_ne!(a, b);
    assert!(
        a.len() == 32 && a.chars().all(|c| c.is_ascii_hexdigit()),
        "{a}"
    );
}

#[path = "agent_tell_tests.rs"]
mod tell;

#[path = "agent_spawn_tests.rs"]
mod spawn;

// ── 선언한 입력 대기 ─────────────────────────────────────────────────────────

/// IPC 핸들러처럼 회차의 입력 대기를 선언한다: 턴 표로 회차·토큰을 보고, 저장소에 대기를 열고,
/// 턴 표에 적는다. 연 wait id 를 돌려준다.
fn declare_wait(ctx: &RunnerContext, task: &Task, surface: u32, prompt: &str) -> String {
    use tasty_agent::task::{DeclareOutcome, DeclareRequest};
    let binding = ctx.agent_turns.get(surface).expect("bound");
    ctx.agent_turns
        .declare_check(1, &task.id, &binding.attempt, &binding.token, Some(surface))
        .expect("declare check");
    let seq = ctx.agent_seq.clone();
    let request = DeclareRequest {
        attempt: 1,
        token: None,
        prompt: prompt.into(),
        choices: None,
        timeout_ms: None,
    };
    let outcome = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .declare_input(1, &task.id, request, 5)
            .expect("declare")
    });
    let DeclareOutcome::Open { wait_id, .. } = outcome else {
        panic!("the wait was refused: {outcome:?}");
    };
    ctx.agent_turns.note_declared(1, &task.id, &wait_id, 5);
    wait_id
}

fn answer_wait(ctx: &RunnerContext, task: &Task, wait_id: &str, answer: Value) {
    use tasty_agent::task::input_wait::Responder;
    use tasty_agent::task::{AnswerOutcome, AnswerRequest, InputAnswer};
    let seq = ctx.agent_seq.clone();
    let request = AnswerRequest {
        wait_id: wait_id.into(),
        answer: InputAnswer {
            answer: Some(answer),
            ..Default::default()
        },
        by: Responder::User,
        caller_surface: None,
    };
    let outcome = ctx.with_store(|mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref())
            .answer_input(1, &task.id, request, 6)
            .expect("answer")
    });
    assert!(
        matches!(outcome, AnswerOutcome::Accepted { .. }),
        "{outcome:?}"
    );
}

fn end(ctx: &RunnerContext, surface: u32, answer: &str) -> crate::agent_turns::ReportOutcome {
    ctx.agent_turns.report(
        surface,
        "claude",
        TurnEvent::Ended(TurnEnd::Answer(Some(answer.into()))),
    )
}

/// 지시를 보내고 그 턴이 시작된 회차. 기존 세션 7 을 쓴다.
fn told(
    ctx: &RunnerContext,
    c: TaskContract,
) -> (FakeProvider, HostExecutor, Task, DispatchHandle) {
    let fake = FakeProvider::install(ctx, "idle");
    let mut exec = HostExecutor::new(ctx.clone());
    let task = create(ctx, existing(), c);
    let h = dispatch(&mut exec, ctx, &task);
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    ctx.agent_turns.report(7, "claude", ours(ctx, 7));
    (fake, exec, task, h)
}

/// 대기를 선언한 턴이 끝나도 회차는 끝나지 않는다. 답이 먼저 와도 그 턴의 종료를 본 뒤에만 새
/// 표지의 다음 턴을 열고, 그 턴의 결과로 같은 회차가 끝난다.
#[test]
fn a_declared_wait_resumes_the_same_attempt_with_the_answer_in_a_new_turn() {
    let (_td, ctx) = fresh_ctx();
    let (fake, mut exec, task, h) = told(&ctx, v2());
    let wait_id = declare_wait(&ctx, &task, 7, "Which branch?");
    assert_eq!(wait_id, "1.1");
    fake.set("active");

    // 답이 선언한 턴의 종료보다 먼저 왔다. tell 을 미룬다.
    answer_wait(&ctx, &task, &wait_id, json!("main"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(
        fake.sent(".tell").len(),
        1,
        "told before the declaring turn ended"
    );

    // 그 턴이 끝났다. 회차의 끝이 아니다.
    end(&ctx, 7, "I asked and will wait");
    assert!(ctx.agent_turns.get(7).unwrap().ended.is_none());
    // 세션이 아직 바쁘면 보내지 않는다.
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 1);

    fake.set("idle");
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 2);
    // 한 번만 보낸다.
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    assert_eq!(fake.sent(".tell").len(), 2);
}

/// 다음 턴의 지시는 답을 싣고 새 영숫자 표지로 끝난다. 회차 토큰은 바뀌지 않는다.
#[test]
fn the_next_turn_instruction_carries_the_answer_and_a_fresh_alphanumeric_marker() {
    let (_td, ctx) = fresh_ctx();
    let (fake, mut exec, task, h) = told(&ctx, v2());
    let first_marker = ctx.agent_turns.get(7).unwrap().turn_marker;
    let wait_id = declare_wait(&ctx, &task, 7, "Which branch?");
    end(&ctx, 7, "asking");
    answer_wait(&ctx, &task, &wait_id, json!("main"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));

    let tells = fake.sent(".tell");
    let message = tells[1]["message"].as_str().unwrap();
    assert!(message.contains("\"main\""), "{message}");
    assert!(message.contains("wait 1.1"), "{message}");
    let binding = ctx.agent_turns.get(7).unwrap();
    assert_ne!(binding.turn_marker, first_marker);
    assert_eq!(binding.token, first_marker);
    // 공식 플러그인의 파서는 영숫자 토큰만 받는다.
    assert!(
        binding
            .turn_marker
            .chars()
            .all(|c| c.is_ascii_alphanumeric())
    );
    assert_eq!(binding.turn_marker.len(), first_marker.len());
    let line = format!("[tasty-task-attempt:{}]", binding.turn_marker);
    assert!(message.trim_end().ends_with(&line), "{message}");
    assert!(binding.input.is_none() && !binding.armed);
}

/// 다음 턴이 새 표지로 시작해 끝나면 같은 회차가 그 턴의 답으로 끝난다.
#[test]
fn the_turn_opened_by_an_answer_finishes_the_same_attempt() {
    let (_td, ctx) = fresh_ctx();
    let (_fake, mut exec, task, h) = told(&ctx, v2());
    let wait_id = declare_wait(&ctx, &task, 7, "Which branch?");
    end(&ctx, 7, "asking");
    answer_wait(&ctx, &task, &wait_id, json!("main"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let binding = ctx.agent_turns.get(7).unwrap();
    assert_eq!(binding.attempt, format!("{}#1", task.id));
    let started = TurnEvent::Started(StartPrompt::Seen(Some(binding.turn_marker)));
    ctx.agent_turns.report(7, "claude", started);
    end(&ctx, 7, "done on main");
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "done on main");
}

/// 종료 보고에는 표지가 없다. 본체가 가를 수 있는 것은 도착 순서뿐이다.
#[test]
fn late_and_repeated_turn_ends_do_not_become_the_next_turn_result_where_order_tells_them_apart() {
    use crate::agent_turns::ReportOutcome;
    let (_td, ctx) = fresh_ctx();
    let (_fake, mut exec, task, h) = told(&ctx, v2());
    let wait_id = declare_wait(&ctx, &task, 7, "Which branch?");
    end(&ctx, 7, "asking");
    answer_wait(&ctx, &task, &wait_id, json!("main"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let marker = ctx.agent_turns.get(7).unwrap().turn_marker;

    // (1) 새 턴의 시작 보고 전에 온 종료: 버린다.
    assert_eq!(
        end(&ctx, 7, "late end of the declaring turn"),
        ReportOutcome::Ignored("the bound turn has not started yet")
    );
    // 옛 표지의 시작도 이 턴의 시작이 아니다.
    let old = ctx.agent_turns.get(7).unwrap().token;
    assert!(matches!(
        ctx.agent_turns.report(
            7,
            "claude",
            TurnEvent::Started(StartPrompt::Seen(Some(old)))
        ),
        ReportOutcome::Ignored(_)
    ));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));

    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Started(StartPrompt::Seen(Some(marker))),
    );
    end(&ctx, 7, "the real result");
    // (2) 새 턴의 종료가 기록된 뒤에 온 종료: 버린다.
    assert_eq!(
        end(&ctx, 7, "a repeated end"),
        ReportOutcome::Ignored("the bound turn already ended")
    );
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "the real result");
}

/// 알려진 한계를 고정한다: 새 턴의 시작과 종료 사이에 온 앞 턴의 중복 종료는 지금 wire 로는 새
/// 턴의 종료와 구별할 수 없어 새 턴의 첫 종료로 저장된다. 구별할 수 있게 되면 이 시험이 알린다.
#[test]
fn a_repeated_end_between_the_next_turn_start_and_end_is_taken_as_that_turn_end() {
    let (_td, ctx) = fresh_ctx();
    let (_fake, mut exec, task, h) = told(&ctx, v2());
    let wait_id = declare_wait(&ctx, &task, 7, "Which branch?");
    end(&ctx, 7, "asking");
    answer_wait(&ctx, &task, &wait_id, json!("main"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let marker = ctx.agent_turns.get(7).unwrap().turn_marker;
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Started(StartPrompt::Seen(Some(marker))),
    );
    end(&ctx, 7, "asking");
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::FINAL_ANSWER], "asking");
}

/// 대기를 쓰는 회차의 제출은 마지막 턴에서 한 번만 생긴다: 이미 제출한 회차는 선언하지 못하고,
/// 대기가 열려 있는 동안의 제출은 거절된다.
#[test]
fn a_submission_and_an_open_wait_do_not_mix_in_one_attempt() {
    use tasty_agent::SubmissionRejection;
    let structured = || {
        contract(json!({
            "contract_version": 2,
            "output_schema": { "type": "enum", "values": ["approve", "revise"] }
        }))
    };
    // 먼저 제출한 회차의 선언.
    {
        let (_td, ctx) = fresh_ctx();
        let (_fake, _exec, task, _h) = told(&ctx, structured());
        let b = ctx.agent_turns.get(7).unwrap();
        ctx.agent_turns
            .submit(1, &task.id, &b.attempt, &b.token, json!("approve"))
            .expect("submit");
        let refused = ctx
            .agent_turns
            .declare_check(1, &task.id, &b.attempt, &b.token, Some(7))
            .expect_err("declared after a submission");
        assert_eq!(refused.0, SubmissionRejection::AlreadySubmitted);
        // 다른 세션·다른 토큰의 선언도 제출과 같은 이유로 거절된다.
        let other = ctx
            .agent_turns
            .declare_check(1, &task.id, &b.attempt, "nope", Some(7));
        assert_eq!(
            other.expect_err("wrong token").0,
            SubmissionRejection::WrongToken
        );
    }
    let (_td, ctx) = fresh_ctx();
    let (_fake, mut exec, task, h) = told(&ctx, structured());
    let b = ctx.agent_turns.get(7).unwrap();
    assert_eq!(
        ctx.agent_turns
            .declare_check(1, &task.id, &b.attempt, &b.token, Some(8))
            .expect_err("another session")
            .0,
        SubmissionRejection::NotTheSession
    );
    let wait_id = declare_wait(&ctx, &task, 7, "Approve?");
    let refused = ctx
        .agent_turns
        .submit(1, &task.id, &b.attempt, &b.token, json!("approve"))
        .expect_err("submitted while the wait is open");
    assert_eq!(refused.0, SubmissionRejection::InputWaitOpen);

    end(&ctx, 7, "asking");
    answer_wait(&ctx, &task, &wait_id, json!("looks good"));
    assert!(matches!(exec.poll(&h), PollOutcome::Active));
    let next = ctx.agent_turns.get(7).unwrap();
    ctx.agent_turns.report(
        7,
        "claude",
        TurnEvent::Started(StartPrompt::Seen(Some(next.turn_marker))),
    );
    // 마지막 턴의 제출은 회차 토큰으로 받는다.
    ctx.agent_turns
        .submit(1, &task.id, &next.attempt, &next.token, json!("approve"))
        .expect("submit in the last turn");
    end(&ctx, 7, "approved");
    let PollOutcome::Done(r) = exec.poll(&h) else {
        panic!("expected done");
    };
    assert_eq!(r.output.unwrap()[report::SUBMITTED], json!("approve"));
}

/// 지시는 입력 대기를 여는 명령을 회차 id·토큰과 함께 싣는다.
#[test]
fn the_instruction_tells_how_to_ask_for_input() {
    let (_td, ctx) = fresh_ctx();
    let (fake, _exec, task, _h) = told(&ctx, v2());
    let token = ctx.agent_turns.get(7).unwrap().token;
    let message = fake.sent(".tell")[0]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        message.contains("tasty agent task-await-input --workspace 1"),
        "{message}"
    );
    assert!(
        message.contains(&format!("--attempt-id '{}#1' --token {token}", task.id)),
        "{message}"
    );
}

#[path = "agent_session_tests.rs"]
mod session;

#[test]
fn mapped_cwd_and_structured_submission_work_for_both_providers() {
    for name in ["claude", "codex"] {
        let (_td, ctx) = fresh_ctx();
        let fake = FakeProvider::install(&ctx, "active");
        let mut exec = HostExecutor::new(ctx.clone());
        let session = serde_json::from_value(json!({"kind":"new"})).unwrap();
        let mut task = create(
            &ctx,
            session,
            contract(json!({"contract_version":2,
           "input_schema":{"type":"object","fields":{"dir":{"type":"string"}}},
           "output_schema":{"type":"enum","values":["pass","revise"]},
           "bindings":{"dir":{"literal":"my work dir"}},"input_mapping":{"cwd":"/dir"}})),
        );
        if let TaskCommand::Agent { provider, .. } = &mut task.command {
            *provider = name.into();
        }
        let h = dispatch(&mut exec, &ctx, &task);
        wait_spawned(&mut exec, &ctx, &task, &h);
        assert_eq!(fake.sent(&format!("{name}.spawn"))[0]["cwd"], "my work dir");
        let turn = ctx.agent_turns.get(42).unwrap();
        ctx.agent_turns
            .submit(1, &task.id, &turn.attempt, &turn.token, json!("pass"))
            .unwrap();
        ctx.agent_turns
            .report(42, name, TurnEvent::Ended(TurnEnd::Answer(None)));
        let PollOutcome::Done(result) = exec.poll(&h) else {
            panic!("expected {name} completion")
        };
        assert_eq!(result.output.unwrap()[report::SUBMITTED], "pass");
    }
}
