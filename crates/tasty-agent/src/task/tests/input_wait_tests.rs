//! 입력 대기 — human_input task 의 대기 열기, 답 받기와 거절, 기한, 닫는 쓰기.

use serde_json::{Value, json};
use tasty_memory::{MemoryStorage, MemoryValue, PutOpts, Scope};

use super::input_wait::{Responder, WaitClosed, WaitSource};
use super::runs::{create, echo, fresh_store, ping, run_of};
use super::*;

/// 선택지 대기 `ask`.
fn ask(store: &mut TaskStore, timeout_ms: Option<u64>) {
    let mut ask = json!({"kind": "human_input", "prompt": "Ship it?",
        "choices": [{"key": "pass", "label": "Ship"}, {"key": "revise"}]});
    if let Some(t) = timeout_ms {
        ask["timeout_ms"] = json!(t);
    }
    create(store, "ask", ask, Value::Null);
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
fn the_running_write_opens_the_wait_and_the_answer_becomes_the_output() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, Some(1_000));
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
}

#[test]
fn an_answer_is_refused_by_the_state_of_the_wait_it_names() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, None);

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
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    create(
        &mut store,
        "ask",
        json!({"kind": "human_input", "prompt": "How many?"}),
        json!({"output_schema": {"type": "object", "fields": {"n": {"type": "int64"}}}}),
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
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, Some(100));
    start(&mut store, "ask", 10);

    // 기한(110) 직전의 답은 받는다는 것은 다른 시험이 본다. 여기서는 기한에 닿은 답이다.
    let AnswerRefusal::WaitClosed { reason, settled } =
        refusal(answer(&mut store, "ask", choice("1.1", "pass"), 110))
    else {
        panic!("expected wait_closed");
    };
    assert_eq!(reason, WaitClosed::InputTimeout);
    let task = settled.expect("the refusal settled the task");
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
}

#[test]
fn an_answer_just_before_the_deadline_is_taken() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, Some(100));
    start(&mut store, "ask", 10);
    assert!(matches!(
        answer(&mut store, "ask", choice("1.1", "pass"), 109),
        AnswerOutcome::Accepted { .. }
    ));
}

#[test]
fn leaving_running_closes_the_wait_with_the_reason_it_ended() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, Some(100));
    start(&mut store, "ask", 10);
    store
        .set_state(1, &"ask".to_string(), TaskState::Cancelled, 20)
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
        let (_td, mut mem) = fresh_store();
        let mut store = TaskStore::new(&mut mem, "_host");
        ask(&mut store, Some(100));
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
        remote_waits: Default::default(),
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
    // 대기를 연 적 없는 회차는 대기 필드를 싣지 않는다.
    let old: attempt::TaskAttempt =
        serde_json::from_value(json!({"id": "t#1", "number": 1, "started_at": 0}))
            .expect("attempt");
    assert!(old.input_wait.is_none() && old.input_waits_closed.is_empty());
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        json!({"id": "t#1", "number": 1, "started_at": 0})
    );
}

#[test]
fn the_view_names_the_source_the_question_and_a_pasteable_answer_command() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, Some(100));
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
        json!("tasty agent task-answer --id ask --wait-id 1.1 --choice <pass|revise>")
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
        json!("tasty agent task-answer --id 'it'\\''s' --wait-id 1.1 --text <answer>")
    );
    assert_eq!(view.get("deadline_passed"), None);
}

#[test]
fn a_human_input_definition_is_checked() {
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
        let refused = run_of("ask", command, extra).run.refused;
        let message = refused.expect("a refusal").message;
        assert!(message.contains(expected), "{message}");
    }
    assert_eq!(contract::command_kind(&get_command()), "human_input");
}

fn get_command() -> TaskCommand {
    serde_json::from_value(json!({"kind": "human_input", "prompt": "?"})).expect("command")
}

/// run 실행 `deploy` 를 만들고 러너의 dispatch(회차 토큰 발급)와 Running 전이를 만든다.
fn running_run(store: &mut TaskStore) {
    create(store, "deploy", echo(), Value::Null);
    create(store, "ping", ping(), Value::Null);
    store
        .issue_report_token(
            1,
            &"deploy".to_string(),
            report::ReportToken {
                attempt: 1,
                token: "tok".into(),
            },
        )
        .expect("token");
    start(store, "deploy", 10);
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
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    running_run(&mut store);

    let opened = declared(&mut store, "deploy", declare("Deploy to prod?", None), 20);
    assert_eq!(
        opened,
        DeclareOutcome::Open {
            wait_id: "1.1".into(),
            opened: true
        }
    );
    let task = get(&store, "deploy");
    assert_eq!(task.phase(), Some("awaiting_input"));
    assert_eq!(task.activity().timing(25).executing_ms, 10);
    let view = input_wait::awaiting_view(&task, 21).expect("view");
    assert_eq!(view["source"], json!("declared"));
    assert_eq!(wait_status(&task, "1.1"), WaitStatus::Open);

    // 응답을 받지 못한 선언의 재전송은 같은 대기를 돌려준다. 다른 내용은 거절한다.
    assert_eq!(
        declared(&mut store, "deploy", declare("Deploy to prod?", None), 22),
        DeclareOutcome::Open {
            wait_id: "1.1".into(),
            opened: false
        }
    );
    assert_eq!(
        declared(&mut store, "deploy", declare("Something else?", None), 22),
        DeclareOutcome::Refused(DeclareRefusal::InputWaitOpen {
            wait_id: "1.1".into()
        })
    );

    let AnswerOutcome::Accepted { task, .. } =
        answer(&mut store, "deploy", free("1.1", json!("yes")), 30)
    else {
        panic!("the answer was refused");
    };
    assert_eq!(task.state, TaskState::Running, "the attempt goes on");
    assert_eq!(task.phase(), Some("executing"));
    assert_eq!(task.activity().timing(35).executing_ms, 15);
    let WaitStatus::Closed(closed) = wait_status(&task, "1.1") else {
        panic!("expected a closed wait");
    };
    assert_eq!(closed.closed, WaitClosed::Answered);
    assert_eq!(closed.answer, Some(json!("yes")));

    // 같은 회차의 다음 선언은 새 wait id 를 받고, 옛 wait id 는 닫힌 기록에서 읽힌다.
    assert_eq!(
        declared(&mut store, "deploy", declare("And staging?", None), 40),
        DeclareOutcome::Open {
            wait_id: "1.2".into(),
            opened: true
        }
    );
    let task = get(&store, "deploy");
    assert!(matches!(wait_status(&task, "1.1"), WaitStatus::Closed(_)));
    assert_eq!(wait_status(&task, "1.2"), WaitStatus::Open);
    assert_eq!(wait_status(&task, "7.1"), WaitStatus::Superseded);
}

#[test]
fn a_declaration_is_refused_for_the_wrong_attempt_kind_state_or_content() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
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
        refused(&mut store, "deploy", wrong_token),
        DeclareRefusal::StaleAttempt
    );
    let mut wrong_attempt = declare("?", None);
    wrong_attempt.attempt = 2;
    assert_eq!(
        refused(&mut store, "deploy", wrong_attempt),
        DeclareRefusal::StaleAttempt
    );
    assert!(matches!(
        refused(&mut store, "deploy", declare("  ", None)),
        DeclareRefusal::Invalid(_)
    ));
    assert!(matches!(
        refused(&mut store, "deploy", declare("?", Some(0))),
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
        refused(&mut store, "deploy", dup),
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
    assert!(get(&store, "deploy").attempt.unwrap().input_wait.is_none());

    store
        .set_state(1, &"deploy".to_string(), TaskState::Cancelled, 30)
        .expect("cancel");
    assert_eq!(
        refused(&mut store, "deploy", declare("?", None)),
        DeclareRefusal::NotRunning
    );
}

#[test]
fn a_declared_wait_past_its_deadline_fails_the_task_on_the_late_answer() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    running_run(&mut store);
    declared(&mut store, "deploy", declare("Deploy?", Some(100)), 20);
    assert!(matches!(
        refusal(answer(&mut store, "deploy", free("1.1", json!("yes")), 120)),
        AnswerRefusal::WaitClosed {
            reason: WaitClosed::InputTimeout,
            settled: Some(_)
        }
    ));
    let task = get(&store, "deploy");
    assert!(matches!(task.state, TaskState::Failed { .. }));
    assert_eq!(
        task.typed_result.and_then(|t| t.error).and_then(|e| e.code),
        Some(FailureCode::InputTimeout)
    );
}

#[test]
fn the_session_that_opened_a_wait_cannot_answer_it() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    running_run(&mut store);
    declared(&mut store, "deploy", declare("Deploy?", None), 20);
    // 회차가 세션에 묶인 모양을 레코드에 만든다(agent task 는 러너가 이 연결을 쓴다).
    let mut task = get(&store, "deploy");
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
        refusal(answer(&mut store, "deploy", own, 21)),
        AnswerRefusal::SelfAnswer
    );
    let mut other = free("1.1", json!("yes"));
    other.caller_surface = Some(8);
    assert!(matches!(
        answer(&mut store, "deploy", other, 22),
        AnswerOutcome::Accepted { .. }
    ));
}

#[test]
fn an_input_address_round_trips_and_is_not_a_report_address() {
    let address = input_wait::InputAddress {
        task_id: "tr-a".into(),
        attempt: 2,
        token: "tok".into(),
    };
    let value = address.to_env_value();
    assert_eq!(value, "tr-a.2.tok");
    assert_eq!(input_wait::InputAddress::parse(&value), Ok(address));
    assert!(input_wait::InputAddress::parse("tr-a.x.tok").is_err());
    assert!(input_wait::InputAddress::parse("tr-a.2").is_err());
    // report 주소는 칸이 하나 더 있어 서로의 자리에 넣으면 해석되지 않는다.
    let report = "tr-a.2.tok.run";
    assert!(report::ReportAddress::parse(report).is_ok());
    assert!(input_wait::InputAddress::parse(report).is_err());
    assert!(report::ReportAddress::parse(&value).is_err());
}

fn question_ids(mem: &dyn MemoryStorage, workspace: Option<u32>) -> Vec<String> {
    let found = TaskStore::open_questions(mem, workspace).expect("open questions");
    found.into_iter().map(|task| task.id).collect()
}

/// 열린 세션 7 에서 도는 agent task.
fn session_task(store: &mut TaskStore, id: &str) {
    tasty_test_support::namespace_owners::publish_fixture();
    let agent = json!({"kind": "agent", "provider": "claude", "instruction": "go",
        "session": {"kind": "existing", "surface_id": 7}});
    create(store, id, agent, Value::Null);
}

fn declaration(prompt: &str) -> DeclareRequest {
    DeclareRequest {
        attempt: 1,
        token: None,
        prompt: prompt.into(),
        choices: None,
        timeout_ms: None,
    }
}

/// agent task 의 세션이 `since` 부터 자기 화면에서 묻고 있다고 적는다.
fn provider_asks(store: &mut TaskStore, id: &str, since: u64) {
    let link = AgentLink {
        provider: "claude".into(),
        surface_id: 7,
        awaiting_input_since: Some(since),
    };
    let attempt = format!("{id}#1");
    let set = store.set_agent_link(1, &id.to_string(), &attempt, link);
    assert!(set.expect("link"));
}

#[test]
fn open_questions_are_the_running_tasks_that_wait_and_an_answered_one_leaves() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, None);
    create(&mut store, "busy", echo(), Value::Null);
    create(&mut store, "declared", echo(), Value::Null);
    session_task(&mut store, "session");
    for id in ["busy", "declared", "session"] {
        start(&mut store, id, 10);
    }
    // 시작하지 않은 human_input 은 아직 묻지 않는다.
    assert!(question_ids(&mem, None).is_empty());

    let mut store = TaskStore::new(&mut mem, "_host");
    start(&mut store, "ask", 10);
    let request = declaration("Which one?");
    let declared = store.declare_input(1, &"declared".to_string(), request, 20);
    assert!(matches!(
        declared.expect("declare"),
        DeclareOutcome::Open { opened: true, .. }
    ));
    provider_asks(&mut store, "session", 30);

    assert_eq!(question_ids(&mem, None), ["ask", "declared", "session"]);
    assert_eq!(question_ids(&mem, Some(1)).len(), 3);
    assert!(question_ids(&mem, Some(2)).is_empty());

    let mut store = TaskStore::new(&mut mem, "_host");
    assert!(matches!(
        answer(&mut store, "ask", choice("1.1", "pass"), 40),
        AnswerOutcome::Accepted { .. }
    ));
    assert_eq!(question_ids(&mem, None), ["declared", "session"]);
}

#[test]
fn listing_open_questions_reads_no_record_of_an_ended_run() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    create(&mut store, "ended", echo(), Value::Null);
    start(&mut store, "ended", 1);
    store
        .set_state(1, &"ended".to_string(), TaskState::Cancelled, 2)
        .expect("cancel");
    ask(&mut store, None);
    start(&mut store, "ask", 3);
    let broken = MemoryValue::Json(json!({"not": "a task"}));
    let key = task_run::run_key(&"ended".to_string()).expect("key");
    mem.put("_host", &Scope::Global, &key, &broken, &PutOpts::default())
        .expect("break the record");
    assert!(TaskStore::locate(&mem, &"ended".to_string()).is_err());

    assert_eq!(question_ids(&mem, None), ["ask"]);
}

#[test]
fn a_question_keeps_its_key_while_it_is_open_and_the_next_one_has_another() {
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    session_task(&mut store, "session");
    start(&mut store, "session", 1);
    let key = |store: &TaskStore| input_wait::question_key(&get(store, "session"));
    assert_eq!(key(&store), None);

    let mut seen = Vec::new();
    for since in [10, 20] {
        provider_asks(&mut store, "session", since);
        seen.extend(key(&store));
    }
    let view = input_wait::question_view(&get(&store, "session"), 50).expect("a question");
    assert_eq!(
        view,
        json!({"run_id": "session", "workspace_id": 1, "name": view["name"], "surface_id": 7,
            "awaiting_input": {"source": "provider", "since": 20}})
    );
    for prompt in ["first", "second"] {
        let request = declaration(prompt);
        let id = "session".to_string();
        let opened = store.declare_input(1, &id, request.clone(), 30);
        assert!(matches!(
            opened,
            Ok(DeclareOutcome::Open { opened: true, .. })
        ));
        let open = key(&store).expect("open");
        // 같은 선언을 다시 보내도 같은 질문이다.
        let again = store.declare_input(1, &id, request, 31);
        assert!(matches!(
            again,
            Ok(DeclareOutcome::Open { opened: false, .. })
        ));
        assert_eq!(key(&store), Some(open.clone()));
        let answered = answer(&mut store, "session", free(&open, json!("x")), 32);
        assert!(matches!(answered, AnswerOutcome::Accepted { .. }));
        seen.push(open);
    }
    let distinct: std::collections::BTreeSet<_> = seen.iter().collect();
    assert_eq!(distinct.len(), 4, "{seen:?}");
}

#[test]
fn only_the_first_handoff_of_an_open_wait_is_recorded() {
    use input_wait::{Handoff, HandoffReason, InputWait};
    let (_td, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    ask(&mut store, None);
    start(&mut store, "ask", 10);
    let old = get(&store, "ask").attempt.unwrap().input_wait.unwrap();
    let value = json!(old);
    assert!(value.get("handoff").is_none());
    assert_eq!(serde_json::from_value::<InputWait>(value).unwrap(), old);
    let give = |store: &mut TaskStore, id: &str, at| {
        store
            .hand_over_input(
                1,
                &"ask".into(),
                id,
                Handoff {
                    reason: HandoffReason::Timeout,
                    role: "review".into(),
                    at,
                    note: None,
                    by: None,
                },
                at,
            )
            .unwrap()
    };
    assert!(matches!(
        give(&mut store, "2.1", 11),
        HandoffOutcome::NotWaiting
    ));
    assert!(matches!(
        give(&mut store, "1.1", 12),
        HandoffOutcome::Changed(_)
    ));
    assert!(matches!(
        give(&mut store, "1.1", 13),
        HandoffOutcome::Already
    ));
    let view = input_wait::awaiting_view(&get(&store, "ask"), 13).unwrap();
    assert_eq!(
        view["handoff"],
        json!({"reason":"timeout","role":"review","at":12})
    );
    answer(&mut store, "ask", choice("1.1", "pass"), 14);
    assert!(matches!(
        give(&mut store, "1.1", 15),
        HandoffOutcome::WaitClosed
    ));
}

#[test]
fn remote_questions_keep_master_handoffs_and_end_with_the_attempt() {
    use super::input_wait::{Handoff, HandoffReason, RemoteWait, awaiting_view, question_key};
    let (_dir, mut mem) = fresh_store();
    let mut store = TaskStore::new(&mut mem, "_host");
    let id = "tr-master".to_string();
    let mut task = run_of(&id, echo(), Value::Null);
    task.command = serde_json::from_value(json!({
        "kind":"custom","ipc_method":placed::RUN_METHOD,"params":{"inputs":{}}
    }))
    .unwrap();
    store.create_run(&task).unwrap();
    start(&mut store, &id, 1);
    let wait: input_wait::InputWait = serde_json::from_value(json!({
        "wait_id":"1.1","source":"declared","prompt":"ship?", "opened_at":10,
        "handoff":{"role":"other","at":11,"reason":"timeout"}
    }))
    .unwrap();
    let waits = || {
        [
            (
                "a".into(),
                RemoteWait {
                    wait: Some(wait.clone()),
                    provider_since: None,
                    surface_id: Some(7),
                },
            ),
            (
                "b".into(),
                RemoteWait {
                    wait: None,
                    provider_since: Some(20),
                    surface_id: Some(8),
                },
            ),
        ]
        .into()
    };
    assert!(!store.sync_remote_waits(&id, "old", waits(), 21).unwrap());
    assert!(
        store
            .sync_remote_waits(&id, "tr-master#1", waits(), 21)
            .unwrap()
    );
    let task = get(&store, &id);
    assert_eq!(task.phase(), Some("awaiting_input"));
    assert_eq!(question_key(&task).as_deref(), Some("1:a/1.1"));
    assert_eq!(
        input_wait::question_view(&task, 22).unwrap()["surface_id"],
        7
    );
    let view = awaiting_view(&task, 22).unwrap();
    assert!(view.get("handoff").is_none());
    assert_eq!(
        view["answer_command"],
        "tasty agent task-answer --id tr-master --wait-id 1:a/1.1 --text <answer>"
    );
    let handoff = Handoff {
        reason: HandoffReason::HandedOver,
        role: "review".into(),
        at: 23,
        note: Some("ok".into()),
        by: None,
    };
    store
        .hand_over_input(1, &id, "1:a/1.1", handoff.clone(), 23)
        .unwrap();
    assert!(
        !store
            .sync_remote_waits(&id, "tr-master#1", waits(), 24)
            .unwrap()
    );
    assert_eq!(
        awaiting_view(&get(&store, &id), 24).unwrap()["handoff"],
        json!(handoff)
    );
    let next = store
        .clear_remote_wait(&id, "tr-master#1", "1:a/1.1", 25)
        .unwrap();
    assert_eq!(
        awaiting_view(&next, 25),
        Some(json!({"source":"provider","since":20}))
    );
    assert_eq!(
        input_wait::question_view(&next, 25).unwrap()["surface_id"],
        8
    );
    let done = store.cancel(1, &id, 26).unwrap();
    assert!(done.attempt.unwrap().remote_waits.is_empty());
}

#[test]
fn remote_wait_ids_round_trip_only_for_the_current_attempt_and_placement() {
    use super::input_wait::{leaf_wait_id, remote_wait_id};
    let slot = "phase/a b's";
    let id = remote_wait_id(3, Some(slot), "2.4");
    assert_eq!(leaf_wait_id(3, true, &id), Some((slot, "2.4")));
    assert_eq!(leaf_wait_id(2, true, &id), None);
    assert_eq!(leaf_wait_id(3, false, &id), None);
    let id = remote_wait_id(3, None, "2.4");
    assert_eq!(
        leaf_wait_id(3, false, &id),
        Some((placed::REMOTE_TASK, "2.4"))
    );
    assert_eq!(leaf_wait_id(3, true, &id), None);
    for malformed in [
        "3:/2.4",
        "3:a/",
        "3:a/0.1",
        "3:a/1.02",
        "3:a/1.x",
        "3:a/1.1.1",
    ] {
        assert_eq!(leaf_wait_id(3, true, malformed), None);
    }
}
