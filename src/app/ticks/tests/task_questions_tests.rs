use serde_json::json;

use super::*;
use crate::intent::headless::QuestionEngine;
use crate::runtime::engine::engine_access::EngineMut;

fn opened(key: &str, question: Value) -> AgentEvent {
    AgentEvent::QuestionOpened {
        run_id: "tr-1".into(),
        key: key.into(),
        question,
    }
}

fn closed(key: &str) -> AgentEvent {
    AgentEvent::QuestionClosed {
        run_id: "tr-1".into(),
        key: key.into(),
    }
}

fn asks(prompt: &str) -> Value {
    json!({"run_id": "tr-1", "workspace_id": 999, "name": "review",
        "awaiting_input": {"source": "node", "prompt": prompt, "since": 1, "wait_id": "1.1",
            "answer_command": "tasty agent task-answer --id tr-1 --wait-id 1.1 --text <answer>"}})
}

fn handle(notices: &mut QuestionNotices, engine: &mut EngineMut<'_>, events: Vec<AgentEvent>) {
    let left = notices.handle(&mut QuestionEngine(engine), events);
    assert!(left.is_empty());
}

/// 저장된 알림의 (본문, 읽음).
fn stored(engine: &EngineMut<'_>) -> Vec<(String, bool)> {
    let all = engine.live.notifications.all();
    all.map(|n| (n.body.clone(), n.read)).collect()
}

#[test]
fn a_question_leaves_one_notice_that_becomes_read_when_it_closes() {
    let (_state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let mut notices = QuestionNotices::default();

    let event = opened("1.1", asks("Ship it?"));
    handle(
        &mut notices,
        &mut engine,
        vec![event.clone(), event.clone()],
    );
    handle(&mut notices, &mut engine, vec![event]);
    let body = "review: Ship it?\ntasty agent task-answer --id tr-1 --wait-id 1.1 --text <answer>";
    assert_eq!(stored(&engine), [(body.to_string(), false)]);

    // 바로 이어진 다음 질문은 앞 알림과 합치지 않는다.
    let next = opened("1.2", asks("And now?"));
    handle(&mut notices, &mut engine, vec![closed("1.1"), next]);
    let mut read: Vec<bool> = stored(&engine).into_iter().map(|(_, read)| read).collect();
    read.sort_unstable();
    assert_eq!(read, [false, true]);

    handle(
        &mut notices,
        &mut engine,
        vec![closed("1.2"), closed("1.2")],
    );
    assert!(stored(&engine).iter().all(|(_, read)| *read));
}

#[test]
fn a_notice_belongs_to_the_session_that_asks_then_to_the_workspace_then_to_the_host() {
    let (state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let workspace = state.active_workspace(&engine).id;
    let surface = state.active_workspace(&engine).all_surface_ids()[0];
    let place = |engine: &mut EngineMut<'_>, question: Value| {
        let notice = notice_of(&QuestionEngine(engine), &question);
        (notice.ws_id, notice.surface_id, notice.belonging)
    };
    use NotificationBelonging::{Placed, Workspace};

    let mut question = asks("Ship it?");
    assert_eq!(place(&mut engine, question.clone()), (0, 0, Placed));
    // task 의 workspace 가 아닌 곳에 열린 세션이면 그 세션의 자리다.
    question["surface_id"] = json!(surface);
    let at_session = (workspace, surface, Workspace);
    assert_eq!(place(&mut engine, question.clone()), at_session);
    question["workspace_id"] = json!(workspace);
    question["surface_id"] = json!(u32::MAX);
    assert_eq!(place(&mut engine, question), (workspace, 0, Workspace));
}

#[test]
fn the_body_shortens_a_long_question_and_names_the_task_of_a_session_question() {
    let long = "가".repeat(PROMPT_CHARS + 1);
    let body = body_of(&asks(&long));
    let first = body.lines().next().expect("a line");
    assert_eq!(first, format!("review: {}…", "가".repeat(PROMPT_CHARS)));

    let mut provider = asks("");
    provider["awaiting_input"] = json!({"source": "provider", "since": 3});
    assert_eq!(
        body_of(&provider),
        t_fmt("task_question_notice.provider_body", "review")
    );
}

/// 엔진이 생길 때까지 알림도 훅도 내지 않는 호스트.
#[derive(Default)]
struct Later {
    ready: bool,
    posted: usize,
    fired: usize,
    read: Vec<u64>,
}

impl QuestionHost for Later {
    fn ready(&self) -> bool {
        self.ready
    }
    fn workspace_of_surface(&self, _: u32) -> Option<u32> {
        None
    }
    fn has_workspace(&self, _: u32) -> bool {
        false
    }
    fn post(&mut self, _: NotificationPush) -> Option<u64> {
        self.posted += 1;
        Some(self.posted as u64)
    }
    fn mark_read(&mut self, notification: u64) {
        self.read.push(notification);
    }
    fn fire_hooks(&mut self, _: &Value) {
        self.fired += 1;
    }
}

#[test]
fn questions_wait_for_an_engine_and_other_events_pass_through() {
    let mut host = Later::default();
    let mut notices = QuestionNotices::default();
    let barrier = AgentEvent::BarrierClosed {
        name: "wave".into(),
        count_required: 2,
    };
    let events = vec![opened("1.1", asks("Ship it?")), barrier.clone()];
    assert_eq!(notices.handle(&mut host, events), [barrier]);
    assert_eq!((host.posted, host.fired), (0, 0));

    host.ready = true;
    assert!(notices.handle(&mut host, Vec::new()).is_empty());
    assert_eq!((host.posted, host.fired), (1, 1));
    let again = opened("1.1", asks("Ship it?"));
    notices.handle(&mut host, vec![again, closed("1.1")]);
    assert_eq!((host.posted, host.fired), (1, 1));
    assert_eq!(host.read, [1]);
}

#[test]
fn the_notice_includes_the_role_and_the_reason_for_handoff() {
    let mut question = asks("Proceed?");
    question["awaiting_input"]["handoff"] =
        json!({"role":"review","reason":"handed_over","note":"needs signature"});
    question["awaiting_input"]["wait_id"] = json!("1:build/1.1");
    question["awaiting_input"]["answer_command"] =
        json!("tasty agent task-answer --id tr-1 --wait-id 1:build/1.1 --text <answer>");
    let mut host = Later {
        ready: true,
        ..Default::default()
    };
    let mut notices = QuestionNotices::default();
    let event = opened("1:build/1.1", question.clone());
    notices.handle(&mut host, vec![event.clone(), event]);
    assert_eq!((host.posted, host.fired), (1, 1));
    notices.handle(&mut host, vec![closed("1:build/1.1")]);
    assert_eq!(host.read, [1]);
    let body = body_of(&question);
    assert!(
        body.contains("review")
            && body.contains("needs signature")
            && body.contains("--wait-id 1:build/1.1")
    );
}

#[test]
fn a_self_placed_provider_question_notifies_the_session_workspace_and_surface() {
    let (state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let workspace = state.active_workspace(&engine).id;
    let surface = state.active_workspace(&engine).all_surface_ids()[0];
    let task = serde_json::from_value(json!({
        "id":"tr-1","workspace_id":999,"name":"review","created_at":1,
        "command":{"kind":"custom","ipc_method":tasty_agent::task::placed::RUN_METHOD,"params":{}},
        "state":{"kind":"running"},"contract":{"contract_version":2},
        "run":{"key":"review","task_id":"review","version":"1"},
        "attempt":{"id":"tr-1#1","number":1,"started_at":2,
            "remote_waits":{"task":{"provider_since":3,"surface_id":surface}}}
    }))
    .unwrap();
    let question = tasty_agent::task::input_wait::question_view(&task, 4).unwrap();
    let notice = notice_of(&QuestionEngine(&mut engine), &question);
    assert_eq!((notice.ws_id, notice.surface_id), (workspace, surface));
    assert_eq!(notice.belonging, NotificationBelonging::Workspace);
}
