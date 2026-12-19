//! 입력 대기 — human_input task 의 대기 열기, 답 받기와 거절, 기한, 닫는 쓰기.

use std::sync::atomic::AtomicU64;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_memory::MemoryStore;
use tempfile::TempDir;

use super::input_wait::{Responder, WaitClosed, WaitSource};
use super::*;

fn fresh() -> (TempDir, MemoryStore, AtomicU64) {
    let td = tempfile::tempdir().expect("tempdir");
    let mem = MemoryStore::open(&td.path().join_local("mem.db")).expect("mem");
    (td, mem, AtomicU64::new(0))
}

fn custom() -> Value {
    json!({"kind": "custom", "ipc_method": "system.ping", "params": {}})
}

/// 선택지 대기 `ask` 와 그 답으로 고르는 `ship`·`fix`.
fn review_graph(timeout_ms: Option<u64>) -> Value {
    let mut ask = json!({"kind": "human_input", "prompt": "Ship it?",
        "choices": [{"key": "pass", "label": "Ship"}, {"key": "revise"}]});
    if let Some(t) = timeout_ms {
        ask["timeout_ms"] = json!(t);
    }
    json!({"contract_version": 2, "tasks": [
        {"id": "ask", "command": ask, "transitions": {"cases": [
            {"when": {"compare": {"path": "/choice", "op": "eq", "value": "pass"}}, "to": ["ship"]},
            {"when": {"compare": {"path": "/choice", "op": "eq", "value": "revise"}}, "to": ["fix"]}],
          "no_match": "finish"}},
        {"id": "ship", "command": custom()},
        {"id": "fix", "command": custom()}
    ]})
}

fn submit(store: &mut TaskStore, graph: Value) {
    let spec: TaskGraphSpec = serde_json::from_value(graph).expect("spec");
    store.submit_graph(1, spec, 0).expect("submit");
}

fn refused_submit(store: &mut TaskStore, graph: Value) -> String {
    let spec: TaskGraphSpec = serde_json::from_value(graph).expect("spec");
    store
        .submit_graph(1, spec, 0)
        .expect_err("refused")
        .to_string()
}

fn get(store: &TaskStore, id: &str) -> Task {
    store.get(1, &id.to_string()).unwrap().expect("task")
}

fn start(store: &mut TaskStore, id: &str, now: u64) {
    store
        .set_state(1, &id.to_string(), TaskState::Running, now)
        .expect("running");
}

fn choice(wait_id: &str, key: &str) -> AnswerRequest {
    AnswerRequest {
        wait_id: wait_id.into(),
        answer: InputAnswer {
            choice: Some(key.into()),
            ..Default::default()
        },
        by: Responder::User,
        caller_surface: None,
    }
}

fn free(wait_id: &str, value: Value) -> AnswerRequest {
    AnswerRequest {
        wait_id: wait_id.into(),
        answer: InputAnswer {
            answer: Some(value),
            ..Default::default()
        },
        by: Responder::User,
        caller_surface: None,
    }
}

fn answer(store: &mut TaskStore, id: &str, request: AnswerRequest, now: u64) -> AnswerOutcome {
    store
        .answer_input(1, &id.to_string(), request, now)
        .expect("answer_input")
}

fn refusal(outcome: AnswerOutcome) -> AnswerRefusal {
    match outcome {
        AnswerOutcome::Refused(r) => r,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_running_write_opens_the_wait_and_the_answer_becomes_the_output_and_picks_the_route() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store, review_graph(Some(1_000)));
    assert!(get(&store, "ask").attempt.is_none());

    start(&mut store, "ask", 10);
    let attempt = get(&store, "ask").attempt.expect("attempt");
    let wait = attempt.input_wait.expect("open wait");
    assert_eq!(wait.wait_id, "1.1");
    assert_eq!(wait.source, WaitSource::Node);
    assert_eq!(wait.prompt, "Ship it?");
    assert_eq!(wait.opened_at, 10);
    assert_eq!(wait.deadline_ms, Some(1_010));
    assert_eq!(wait.choices.expect("choices").len(), 2);

    let mut request = choice("1.1", "revise");
    request.answer.comment = Some("rename the flag".into());
    request.by = Responder::Agent { id: "7".into() };
    let AnswerOutcome::Accepted {
        task,
        transitioned,
        answer: recorded,
    } = answer(&mut store, "ask", request, 500)
    else {
        panic!("the answer was refused");
    };
    assert_eq!(
        recorded,
        json!({"choice": "revise", "comment": "rename the flag"})
    );
    assert_eq!(task.state, TaskState::Succeeded);
    assert_eq!(task.finished_at, Some(500));
    let typed = task.typed_result.as_ref().expect("typed result");
    assert_eq!(typed.output.to_wire(), recorded);
    assert_eq!(typed.provenance.output_source, "human_input.answer");
    let attempt = task.attempt.as_ref().expect("attempt");
    assert!(attempt.input_wait.is_none());
    assert_eq!(attempt.input_waits_closed.len(), 1);
    assert_eq!(attempt.input_waits_closed[0].closed, WaitClosed::Answered);
    assert_eq!(
        attempt.input_waits_closed[0].by,
        Some(Responder::Agent { id: "7".into() })
    );
    assert!(attempt.completion.is_some());

    let states: Vec<(String, String)> = transitioned
        .iter()
        .map(|t| (t.id.clone(), t.state.name().to_string()))
        .collect();
    assert!(
        states.contains(&("fix".into(), "ready".into())),
        "{states:?}"
    );
    assert_eq!(get(&store, "ship").state, TaskState::Skipped);
}

#[test]
fn an_answer_is_refused_by_the_state_of_the_wait_it_names() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store, review_graph(None));

    // Running 전에는 대기가 없다.
    assert_eq!(
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 1)),
        AnswerRefusal::NotWaiting
    );
    start(&mut store, "ask", 10);
    assert_eq!(
        get(&store, "ask")
            .attempt
            .unwrap()
            .input_wait
            .unwrap()
            .deadline_ms,
        None
    );
    assert_eq!(
        refusal(answer(&mut store, "ask", choice("1.2", "pass"), 11)),
        AnswerRefusal::NotWaiting
    );
    assert!(matches!(
        refusal(answer(&mut store, "ask", choice("1.1", "maybe"), 11)),
        AnswerRefusal::InvalidAnswer(why) if why.contains("pass, revise")
    ));
    assert!(matches!(
        refusal(answer(&mut store, "ask", free("1.1", json!("pass")), 11)),
        AnswerRefusal::InvalidAnswer(_)
    ));
    // 거절은 아무것도 쓰지 않는다.
    assert!(get(&store, "ask").attempt.unwrap().input_wait.is_some());

    assert!(matches!(
        answer(&mut store, "ask", choice("1.1", "pass"), 12),
        AnswerOutcome::Accepted { .. }
    ));
    // 같은 답이든 다른 답이든 두 번째는 기록된 답과 함께 거절된다.
    for key in ["pass", "revise"] {
        assert_eq!(
            refusal(answer(&mut store, "ask", choice("1.1", key), 13)),
            AnswerRefusal::AlreadyAnswered {
                answer: Some(json!({"choice": "pass"})),
                by: Some(Responder::User),
            }
        );
    }
    assert_eq!(
        get(&store, "ask").typed_result.unwrap().output.to_wire(),
        json!({"choice": "pass"})
    );
}

#[test]
fn a_free_form_answer_is_checked_against_the_declared_output_type() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(
        &mut store,
        json!({"contract_version": 2, "tasks": [
            {"id": "ask", "command": {"kind": "human_input", "prompt": "How many?"},
             "output_schema": {"type": "object", "fields": {"n": {"type": "int64"}}}}]}),
    );
    start(&mut store, "ask", 1);
    assert!(matches!(
        refusal(answer(&mut store, "ask", free("1.1", json!({"n": "many"})), 2)),
        AnswerRefusal::InvalidAnswer(why) if why.contains("output type")
    ));
    assert!(matches!(
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 2)),
        AnswerRefusal::InvalidAnswer(_)
    ));
    assert_eq!(get(&store, "ask").state, TaskState::Running);
    assert!(matches!(
        answer(&mut store, "ask", free("1.1", json!({"n": 3})), 3),
        AnswerOutcome::Accepted { .. }
    ));
    assert_eq!(get(&store, "ask").state, TaskState::Succeeded);
}

#[test]
fn an_answer_after_the_deadline_closes_the_wait_as_timed_out_and_fails_the_task() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store, review_graph(Some(100)));
    start(&mut store, "ask", 10);

    // 기한(110) 직전의 답은 받는다는 것은 다른 시험이 본다. 여기서는 기한에 닿은 답이다.
    let AnswerRefusal::WaitClosed { reason, settled } =
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 110))
    else {
        panic!("expected wait_closed");
    };
    assert_eq!(reason, WaitClosed::InputTimeout);
    let (task, _) = settled.expect("the refusal settled the task");
    assert!(matches!(task.state, TaskState::Failed { .. }));

    let stored = get(&store, "ask");
    let failure = stored
        .typed_result
        .as_ref()
        .and_then(|t| t.error.as_ref())
        .expect("failure");
    assert_eq!(failure.code, Some(FailureCode::InputTimeout));
    let closed = &stored.attempt.as_ref().unwrap().input_waits_closed;
    assert_eq!(closed[0].closed, WaitClosed::InputTimeout);
    assert_eq!(closed[0].answer, None);
    // 닫힌 뒤의 답은 같은 이유로 거절되고 아무것도 다시 쓰지 않는다.
    assert_eq!(
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 120)),
        AnswerRefusal::WaitClosed {
            reason: WaitClosed::InputTimeout,
            settled: None
        }
    );
    // 실패한 대기는 뒤 task 를 고르지 않는다.
    assert_eq!(get(&store, "ship").state, TaskState::Skipped);
}

#[test]
fn an_answer_just_before_the_deadline_is_taken() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store, review_graph(Some(100)));
    start(&mut store, "ask", 10);
    assert!(matches!(
        answer(&mut store, "ask", choice("1.1", "pass"), 109),
        AnswerOutcome::Accepted { .. }
    ));
}

#[test]
fn leaving_running_closes_the_wait_with_the_reason_it_ended() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let ask = "ask".to_string();

    // 취소.
    submit(&mut store, review_graph(Some(100)));
    start(&mut store, "ask", 10);
    store
        .set_state(1, &ask, TaskState::Cancelled, 20)
        .expect("cancel");
    let closed = get(&store, "ask").attempt.unwrap();
    assert!(closed.input_wait.is_none());
    assert_eq!(closed.input_waits_closed[0].closed, WaitClosed::Cancelled);
    assert_eq!(
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 21)),
        AnswerRefusal::WaitClosed {
            reason: WaitClosed::Cancelled,
            settled: None
        }
    );
}

#[test]
fn a_completion_report_closes_the_wait_and_judges_the_deadline_at_that_write() {
    for (now, expected) in [
        (50, WaitClosed::AttemptEnded),
        (110, WaitClosed::InputTimeout),
    ] {
        let (_td, mut mem, seq) = fresh();
        let mut store = TaskStore::new(&mut mem, "_host", &seq);
        submit(&mut store, review_graph(Some(100)));
        start(&mut store, "ask", 10);
        store
            .complete(
                1,
                &"ask".to_string(),
                Completion::failed(Some("ask#1".into()), "stopped".into()),
                now,
            )
            .expect("complete");
        let attempt = get(&store, "ask").attempt.unwrap();
        assert!(attempt.input_wait.is_none());
        assert_eq!(attempt.input_waits_closed[0].closed, expected, "now {now}");
    }
}

#[test]
fn the_closed_list_keeps_the_most_recent_waits() {
    let mut attempt = attempt::TaskAttempt {
        id: "t#1".into(),
        number: 1,
        started_at: 0,
        completion: None,
        postprocess: None,
        agent: None,
        input_wait: None,
        input_waits_closed: Vec::new(),
        input_waits_opened: 0,
        clock: None,
    };
    for i in 0..(input_wait::CLOSED_WAITS_KEPT as u64 + 3) {
        let id = input_wait::open(
            &mut attempt,
            WaitSource::Declared,
            "q".into(),
            None,
            None,
            i,
        );
        assert_eq!(id, format!("1.{}", i + 1));
        input_wait::close(&mut attempt, WaitClosed::Cancelled, None, i);
    }
    assert_eq!(
        attempt.input_waits_closed.len(),
        input_wait::CLOSED_WAITS_KEPT
    );
    assert_eq!(attempt.input_waits_closed[0].wait_id, "1.4");
    // 옛 레코드에는 대기 필드가 없다.
    let old: attempt::TaskAttempt =
        serde_json::from_value(json!({"id": "t#1", "number": 1, "started_at": 0})).expect("old");
    assert!(old.input_wait.is_none() && old.input_waits_closed.is_empty());
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        json!({"id": "t#1", "number": 1, "started_at": 0})
    );
}

#[test]
fn the_view_names_the_source_the_question_and_a_pasteable_answer_command() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    submit(&mut store, review_graph(Some(100)));
    assert_eq!(input_wait::awaiting_view(&get(&store, "ask"), 5), None);
    start(&mut store, "ask", 10);
    let task = get(&store, "ask");
    assert_eq!(task.phase(), Some("awaiting_input"));
    let view = input_wait::awaiting_view(&task, 50).expect("view");
    assert_eq!(view["source"], json!("node"));
    assert_eq!(view["since"], json!(10));
    assert_eq!(view["deadline_ms"], json!(110));
    assert_eq!(view["deadline_passed"], json!(false));
    assert_eq!(
        view["answer_command"],
        json!(
            "tasty agent task-answer --workspace 1 --id ask --wait-id 1.1 --choice <pass|revise>"
        )
    );
    // 기한이 지났지만 아직 아무 쓰기도 닫지 않았다.
    assert_eq!(
        input_wait::awaiting_view(&task, 110).unwrap()["deadline_passed"],
        json!(true)
    );

    // 선택지가 없으면 답 자리는 자유 형식이고, 셸에 그대로 못 쓰는 id 는 따옴표로 감싼다.
    let mut free_form = task.clone();
    free_form.id = "it's".into();
    if let Some(wait) = free_form
        .attempt
        .as_mut()
        .and_then(|a| a.input_wait.as_mut())
    {
        wait.choices = None;
        wait.deadline_ms = None;
    }
    let view = input_wait::awaiting_view(&free_form, 50).expect("view");
    assert_eq!(
        view["answer_command"],
        json!(
            "tasty agent task-answer --workspace 1 --id 'it'\\''s' --wait-id 1.1 --text <answer>"
        )
    );
    assert_eq!(view.get("deadline_passed"), None);
}

#[test]
fn human_input_is_a_v2_kind_with_a_checked_definition() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    let v1 = store.create(TaskCreateOpts {
        workspace_id: 1,
        name: "ask".into(),
        command: serde_json::from_value(json!({"kind": "human_input", "prompt": "?"})).unwrap(),
        depends_on: Vec::new(),
        on_failure: OnFailure::Abort,
        metadata: json!({}),
        now_ms: 0,
        created_by_surface: None,
    });
    assert!(
        v1.expect_err("v1")
            .to_string()
            .contains("contract_version 2")
    );

    let one = |command: Value, extra: Value| {
        let mut task = json!({"id": "ask", "command": command});
        if let (Some(t), Value::Object(e)) = (task.as_object_mut(), extra) {
            t.extend(e);
        }
        json!({"contract_version": 2, "tasks": [task]})
    };
    let cases = [
        (
            json!({"kind": "human_input", "prompt": "  "}),
            json!({}),
            "needs a prompt",
        ),
        (
            json!({"kind": "human_input", "prompt": "?", "choices": []}),
            json!({}),
            "must not be empty",
        ),
        (
            json!({"kind": "human_input", "prompt": "?", "choices": [{"key": "a"}, {"key": "a"}]}),
            json!({}),
            "duplicate choice key",
        ),
        (
            json!({"kind": "human_input", "prompt": "?", "choices": [{"key": "a"}]}),
            json!({"output_schema": {"type": "string"}}),
            "fixed output",
        ),
        (
            json!({"kind": "human_input", "prompt": "?", "timeout_ms": 0}),
            json!({}),
            "greater than 0",
        ),
    ];
    for (command, extra, expected) in cases {
        let message = refused_submit(&mut store, one(command, extra));
        assert!(message.contains(expected), "{message}");
    }
    assert_eq!(contract::command_kind(&get_command()), "human_input");
}

fn get_command() -> TaskCommand {
    serde_json::from_value(json!({"kind": "human_input", "prompt": "?"})).expect("command")
}

/// run task `job` 을 제출하고 러너의 dispatch(회차 토큰 발급)와 Running 전이를 만든다.
fn running_run(store: &mut TaskStore) {
    submit(
        store,
        json!({"contract_version": 2, "tasks": [
            {"id": "job", "command": {"kind": "run", "workspace_id": 1, "command": ["true"]}},
            {"id": "ping", "command": custom()}]}),
    );
    store
        .issue_report_token(
            1,
            &"job".to_string(),
            report::ReportToken {
                attempt: 1,
                token: "tok".into(),
            },
        )
        .expect("token");
    start(store, "job", 10);
}

fn declare(prompt: &str, timeout_ms: Option<u64>) -> DeclareRequest {
    DeclareRequest {
        attempt: 1,
        token: Some("tok".into()),
        prompt: prompt.into(),
        choices: None,
        timeout_ms,
    }
}

fn declared(store: &mut TaskStore, id: &str, request: DeclareRequest, now: u64) -> DeclareOutcome {
    store
        .declare_input(1, &id.to_string(), request, now)
        .expect("declare_input")
}

#[test]
fn a_running_task_declares_a_wait_and_an_answer_closes_it_without_ending_the_attempt() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    running_run(&mut store);

    let opened = declared(&mut store, "job", declare("Deploy to prod?", None), 20);
    assert_eq!(
        opened,
        DeclareOutcome::Open {
            wait_id: "1.1".into(),
            opened: true
        }
    );
    let task = get(&store, "job");
    assert_eq!(task.phase(), Some("awaiting_input"));
    assert_eq!(task.activity().timing(25).executing_ms, 10);
    let view = input_wait::awaiting_view(&task, 21).expect("view");
    assert_eq!(view["source"], json!("declared"));
    assert_eq!(wait_status(&task, "1.1"), WaitStatus::Open);

    // 응답을 받지 못한 선언의 재전송은 같은 대기를 돌려준다. 다른 내용은 거절한다.
    assert_eq!(
        declared(&mut store, "job", declare("Deploy to prod?", None), 22),
        DeclareOutcome::Open {
            wait_id: "1.1".into(),
            opened: false
        }
    );
    assert_eq!(
        declared(&mut store, "job", declare("Something else?", None), 22),
        DeclareOutcome::Refused(DeclareRefusal::InputWaitOpen {
            wait_id: "1.1".into()
        })
    );

    let AnswerOutcome::Accepted {
        task, transitioned, ..
    } = answer(&mut store, "job", free("1.1", json!("yes")), 30)
    else {
        panic!("the answer was refused");
    };
    assert_eq!(task.state, TaskState::Running, "the attempt goes on");
    assert!(transitioned.is_empty());
    assert_eq!(task.phase(), Some("executing"));
    assert_eq!(task.activity().timing(35).executing_ms, 15);
    let WaitStatus::Closed(closed) = wait_status(&task, "1.1") else {
        panic!("expected a closed wait");
    };
    assert_eq!(closed.closed, WaitClosed::Answered);
    assert_eq!(closed.answer, Some(json!("yes")));

    // 같은 회차의 다음 선언은 새 wait id 를 받고, 옛 wait id 는 닫힌 기록에서 읽힌다.
    assert_eq!(
        declared(&mut store, "job", declare("And staging?", None), 40),
        DeclareOutcome::Open {
            wait_id: "1.2".into(),
            opened: true
        }
    );
    let task = get(&store, "job");
    assert!(matches!(wait_status(&task, "1.1"), WaitStatus::Closed(_)));
    assert_eq!(wait_status(&task, "1.2"), WaitStatus::Open);
    assert_eq!(wait_status(&task, "7.1"), WaitStatus::Superseded);
}

#[test]
fn a_declaration_is_refused_for_the_wrong_attempt_kind_state_or_content() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    running_run(&mut store);
    let refused = |store: &mut TaskStore, id: &str, request: DeclareRequest| match declared(
        store, id, request, 20,
    ) {
        DeclareOutcome::Refused(r) => r,
        other => panic!("expected a refusal, got {other:?}"),
    };

    let mut wrong_token = declare("?", None);
    wrong_token.token = Some("other".into());
    assert_eq!(
        refused(&mut store, "job", wrong_token),
        DeclareRefusal::StaleAttempt
    );
    let mut wrong_attempt = declare("?", None);
    wrong_attempt.attempt = 2;
    assert_eq!(
        refused(&mut store, "job", wrong_attempt),
        DeclareRefusal::StaleAttempt
    );
    assert!(matches!(
        refused(&mut store, "job", declare("  ", None)),
        DeclareRefusal::Invalid(_)
    ));
    assert!(matches!(
        refused(&mut store, "job", declare("?", Some(0))),
        DeclareRefusal::Invalid(_)
    ));
    let mut dup = declare("?", None);
    dup.choices = Some(vec![
        input_wait::InputChoice {
            key: "a".into(),
            label: None,
        },
        input_wait::InputChoice {
            key: "a".into(),
            label: None,
        },
    ]);
    assert!(matches!(
        refused(&mut store, "job", dup),
        DeclareRefusal::Invalid(_)
    ));
    // custom task 는 선언하지 못한다.
    start(&mut store, "ping", 10);
    let mut other = declare("?", None);
    other.token = None;
    assert_eq!(
        refused(&mut store, "ping", other),
        DeclareRefusal::UnsupportedKind
    );
    // 거절은 아무 대기도 열지 않는다.
    assert!(get(&store, "job").attempt.unwrap().input_wait.is_none());

    store
        .set_state(1, &"job".to_string(), TaskState::Cancelled, 30)
        .expect("cancel");
    assert_eq!(
        refused(&mut store, "job", declare("?", None)),
        DeclareRefusal::NotRunning
    );
}

#[test]
fn a_declared_wait_past_its_deadline_fails_the_task_on_the_late_answer() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    running_run(&mut store);
    declared(&mut store, "job", declare("Deploy?", Some(100)), 20);
    assert!(matches!(
        refusal(answer(&mut store, "job", free("1.1", json!("yes")), 120)),
        AnswerRefusal::WaitClosed {
            reason: WaitClosed::InputTimeout,
            settled: Some(_)
        }
    ));
    let task = get(&store, "job");
    assert!(matches!(task.state, TaskState::Failed { .. }));
    assert_eq!(
        task.typed_result.and_then(|t| t.error).and_then(|e| e.code),
        Some(FailureCode::InputTimeout)
    );
}

#[test]
fn the_session_that_opened_a_wait_cannot_answer_it() {
    let (_td, mut mem, seq) = fresh();
    let mut store = TaskStore::new(&mut mem, "_host", &seq);
    running_run(&mut store);
    declared(&mut store, "job", declare("Deploy?", None), 20);
    // 회차가 세션에 묶인 모양을 레코드에 만든다(agent task 는 러너가 이 연결을 쓴다).
    let mut task = get(&store, "job");
    task.attempt.as_mut().unwrap().agent = Some(AgentLink {
        provider: "claude".into(),
        surface_id: 7,
        awaiting_input_since: None,
    });
    store.put(&task).expect("put");

    let mut own = free("1.1", json!("yes"));
    own.by = Responder::Agent {
        id: "claude_s7".into(),
    };
    own.caller_surface = Some(7);
    assert_eq!(
        refusal(answer(&mut store, "job", own, 21)),
        AnswerRefusal::SelfAnswer
    );
    let mut other = free("1.1", json!("yes"));
    other.caller_surface = Some(8);
    assert!(matches!(
        answer(&mut store, "job", other, 22),
        AnswerOutcome::Accepted { .. }
    ));
}

#[test]
fn an_input_address_round_trips_and_is_not_a_report_address() {
    let address = input_wait::InputAddress {
        workspace_id: 3,
        task_id: "a/b".into(),
        attempt: 2,
        token: "tok".into(),
    };
    let value = address.to_env_value();
    assert_eq!(value, "3/2/tok/a/b");
    assert_eq!(input_wait::InputAddress::parse(&value), Ok(address));
    assert!(input_wait::InputAddress::parse("3/x/tok/a").is_err());
    assert!(input_wait::InputAddress::parse("3/2/tok").is_err());
    // report 주소(`<ws>/<회차>/<source>/<토큰>/<task>`)를 넣으면 토큰 자리에 source 가 와서 회차 검사에 걸린다.
    let report = report::ReportAddress::parse("3/2/run/tok/a").expect("report address");
    assert_eq!(
        input_wait::InputAddress::parse(&report.to_env_value())
            .unwrap()
            .token,
        "run"
    );
}
