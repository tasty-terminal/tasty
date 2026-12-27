//! 러너 tick 마다의 대조가 질문의 열림과 닫힘을 한 번씩 알린다.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use tasty_agent::task::input_wait::Responder;
use tasty_agent::task::{AgentLink, AnswerRequest, DeclareRequest, InputAnswer};
use tasty_agent::{TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage, MemoryStore};

use super::*;
use crate::test_runs::{run_in, sh, started_in};
use crate::{TaskScope, TaskService};

struct Host {
    service: TaskService,
    scope: TaskScope,
    ctx: RunnerContext,
}

impl Host {
    fn new() -> Self {
        let memory: Arc<Mutex<dyn MemoryStorage>> =
            Arc::new(Mutex::new(MemoryStore::open_in_memory().expect("memory")));
        let service = TaskService::new(
            tasty_memory::writer::MemoryAccess::inline(memory),
            Arc::new(OnceLock::new()),
            Arc::new(crate::completion::fixture::Resolver::default()),
        );
        let scope = TaskScope::new(service.runner_registry().clone());
        let ctx = service.runner_context(&scope);
        Self {
            service,
            scope,
            ctx,
        }
    }

    fn start(&self, workspace: u32, id: &str, content: Value) {
        started_in(&self.ctx, run_in(workspace, id, content, Value::Null));
    }

    fn store<T>(&self, body: impl FnOnce(&mut TaskStore<'_>) -> T) -> T {
        self.ctx
            .with_store(|mem| body(&mut TaskStore::new(mem, HOST_OWNER)))
    }

    /// 러너의 tick 처럼 그 workspace 의 끝나지 않은 실행을 읽어 견주고, 알린 사건을 꺼낸다.
    fn tick(&self, workspace: u32) -> Vec<AgentEvent> {
        let open = self.store(|s| s.list_open_in(workspace, &HashSet::new()));
        reconcile(&self.ctx, workspace, &open.expect("the open runs"), 50);
        self.scope.event_queue().take_pending().0
    }

    /// run task 가 질문을 연다. 이미 열려 있던 같은 질문이면 거짓이다.
    fn declare(&self, id: &str, prompt: &str) -> bool {
        let request = DeclareRequest {
            attempt: 1,
            token: None,
            prompt: prompt.into(),
            choices: None,
            timeout_ms: None,
        };
        let declared = self.store(|s| s.declare_input(1, &id.to_string(), request, 20));
        match declared.expect("declare") {
            tasty_agent::task::DeclareOutcome::Open { opened, .. } => opened,
            refused => panic!("not opened: {refused:?}"),
        }
    }

    fn answer(&self, id: &str, wait_id: &str) {
        let request = AnswerRequest {
            wait_id: wait_id.into(),
            answer: InputAnswer {
                answer: Some(json!("yes")),
                ..Default::default()
            },
            by: Responder::User,
            caller_surface: None,
        };
        let outcome = self.store(|s| s.answer_input(1, &id.to_string(), request, 30));
        assert!(matches!(
            outcome.expect("answer"),
            tasty_agent::task::AnswerOutcome::Accepted { .. }
        ));
    }
}

fn asks() -> Value {
    json!({"command": {"kind": "human_input", "prompt": "Ship it?"}})
}

fn opened(event: &AgentEvent) -> (&str, &str, &Value) {
    match event {
        AgentEvent::QuestionOpened {
            run_id,
            key,
            question,
        } => (run_id, key, question),
        other => panic!("not an opened question: {other:?}"),
    }
}

fn closed(run_id: &str, key: &str) -> AgentEvent {
    AgentEvent::QuestionClosed {
        run_id: run_id.into(),
        key: key.into(),
    }
}

#[test]
fn a_question_is_told_once_when_it_opens_and_once_when_it_closes() {
    let host = Host::new();
    assert!(host.tick(1).is_empty());
    host.start(1, "tr-a", asks());

    let events = host.tick(1);
    assert_eq!(events.len(), 1);
    let (run_id, key, question) = opened(&events[0]);
    assert_eq!((run_id, key), ("tr-a", "1.1"));
    assert_eq!(question["workspace_id"], 1);
    assert_eq!(question["awaiting_input"]["prompt"], "Ship it?");
    assert_eq!(question.get("workflow_run_id"), None);
    assert!(host.tick(1).is_empty());

    host.answer("tr-a", "1.1");
    assert_eq!(host.tick(1), [closed("tr-a", "1.1")]);
    assert!(host.tick(1).is_empty());
}

#[test]
fn a_declaration_sent_again_is_the_same_question_and_the_next_one_follows_the_close() {
    let host = Host::new();
    host.start(1, "tr-a", sh("true"));
    assert!(host.declare("tr-a", "first"));
    assert_eq!(host.tick(1).len(), 1);
    assert!(!host.declare("tr-a", "first"));
    assert!(host.tick(1).is_empty());

    // 두 tick 사이에 닫히고 다시 열렸다.
    host.answer("tr-a", "1.1");
    assert!(host.declare("tr-a", "second"));
    let events = host.tick(1);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], closed("tr-a", "1.1"));
    assert_eq!(opened(&events[1]).1, "1.2");
}

#[test]
fn a_question_of_another_workspace_stays_as_it_was() {
    let host = Host::new();
    host.start(1, "tr-a", asks());
    host.start(2, "tr-b", asks());
    assert_eq!(host.tick(1).len(), 1);
    let events = host.tick(2);
    assert_eq!(events.len(), 1);
    assert_eq!(opened(&events[0]).0, "tr-b");

    host.store(|s| s.set_state(2, &"tr-b".to_string(), TaskState::Cancelled, 40))
        .expect("cancel");
    assert!(host.tick(1).is_empty());
    assert_eq!(host.tick(2), [closed("tr-b", "1.1")]);
}

#[test]
fn a_session_that_asks_on_its_own_screen_is_told_too() {
    tasty_test_support::namespace_owners::publish_fixture();
    let host = Host::new();
    let session = json!({"kind": "existing", "surface_id": 7});
    host.start(
        1,
        "tr-a",
        json!({"command": {"kind": "agent", "provider": "claude", "instruction": "go",
            "session": session}}),
    );
    let link = |since| AgentLink {
        provider: "claude".into(),
        surface_id: 7,
        awaiting_input_since: since,
    };
    let set = |since| {
        let set = host.store(|s| s.set_agent_link(1, &"tr-a".to_string(), "tr-a#1", link(since)));
        assert!(set.expect("link"));
    };
    set(Some(5));
    let events = host.tick(1);
    let (_, key, question) = opened(&events[0]);
    assert_eq!(key, "provider:1:5");
    assert_eq!(question["surface_id"], 7);
    assert_eq!(question["awaiting_input"]["source"], "provider");

    set(None);
    assert_eq!(host.tick(1), [closed("tr-a", "provider:1:5")]);
}

/// 정한 자리를 그대로 돌려준다.
struct Fixed;

impl QuestionPlace for Fixed {
    fn place(&self, _: &dyn MemoryStorage, _: &str) -> Option<Place> {
        Some(Place {
            workflow_run_id: "wr-1".into(),
            job: Some("build".into()),
        })
    }
}

#[test]
fn the_event_names_the_workflow_place_of_the_task() {
    let host = Host::new();
    host.service.set_question_place(Arc::new(Fixed));
    host.start(1, "tr-a", asks());
    let events = host.tick(1);
    let question = opened(&events[0]).2;
    assert_eq!(question["workflow_run_id"], "wr-1");
    assert_eq!(question["job"], "build");
}
