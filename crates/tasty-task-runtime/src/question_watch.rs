//! 답을 기다리는 task 를 러너 tick 마다 앞 tick 과 견주어, 새로 열리거나 닫힌 질문을 메인 루프에 알린다.
//!
//! 대기를 여닫는 쓰기는 여러 곳(선언·Running 전이·provider 보고, 답·취소·기한·회차 종결·재시작)에 있다.
//! 쓰는 자리마다 알리지 않고 커밋된 레코드를 여기 한 곳에서 견준다. 그래서 알림은 한 tick 늦을 수 있고,
//! 러너가 멈춰 있는 동안의 변화는 다시 돌 때 알린다.

mod assign;

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};

use serde_json::{Value, json};
use tasty_agent::task::input_wait::{InputWait, question_key, question_view};
use tasty_agent::{Task, TaskId};
use tasty_memory::MemoryStorage;

use crate::event_feed::AgentEvent;
use crate::runner_host::RunnerContext;

pub const DEFAULT_ANSWER_HANDOFF_MS: u64 = 600_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerSession {
    pub provider: String,
    pub surface_id: u32,
}

impl AnswerSession {
    pub(crate) fn id(&self) -> String {
        format!("{}_s{}", self.provider, self.surface_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answerer {
    pub role: String,
    pub session: Option<AnswerSession>,
    pub handoff_after_ms: u64,
}

static QUESTION_WATCH_POISONED: AtomicBool = AtomicBool::new(false);

/// task 실행이 든 workflow 자리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub workflow_run_id: String,
    /// 그 자리가 속한 job 의 id.
    pub job: Option<String>,
    pub answerer: Option<Answerer>,
    /// 이 호스트가 자기에게 맡긴 실행이면 질문은 맡긴 task에서만 알린다.
    pub asked_here: bool,
}

/// task 실행의 workflow 자리를 읽는 쪽. 호스트가 넣는다.
pub trait QuestionPlace: Send + Sync {
    /// workflow 에 들지 않았거나 읽지 못하면 없다.
    fn place(&self, mem: &dyn MemoryStorage, task_run: &str) -> Option<Place>;
}

enum Owner<'a> {
    User,
    Unbound(&'a str),
    Agent(&'a Answerer, &'a AnswerSession),
}

/// A handoff ends the session's responsibility for this wait only.
pub fn answering_session<'a>(
    wait: &InputWait,
    answerer: Option<&'a Answerer>,
) -> Option<(&'a Answerer, &'a AnswerSession)> {
    let answerer = answerer.filter(|_| wait.handoff.is_none())?;
    Some((answerer, answerer.session.as_ref()?))
}

fn owner_of<'a>(task: &Task, place: Option<&'a Place>) -> Owner<'a> {
    let Some(wait) = task.attempt.as_ref().and_then(|a| a.question_wait()) else {
        return Owner::User;
    };
    let answerer = place.and_then(|p| p.answerer.as_ref());
    if let Some((a, session)) = answering_session(wait, answerer) {
        Owner::Agent(a, session)
    } else if let Some(a) = answerer.filter(|_| wait.handoff.is_none()) {
        Owner::Unbound(&a.role)
    } else {
        Owner::User
    }
}

/// [`question_view`] 의 보기에 workflow 자리를 더한다. 목록 조회와 사건이 같은 모양을 내게 함께 쓴다.
pub fn with_place(task: &Task, mut view: Value, place: Option<&Place>) -> Value {
    view["owner"] = match owner_of(task, place) {
        Owner::User | Owner::Unbound(_) => json!({"kind":"user"}),
        Owner::Agent(answerer, session) => json!({
            "kind":"agent", "role":answerer.role, "id":session.id(), "surface_id":session.surface_id
        }),
    };
    if let Some(place) = place {
        view["workflow_run_id"] = json!(place.workflow_run_id);
        if let Some(job) = &place.job {
            view["job"] = json!(job);
        }
    }
    view
}

/// 메인 루프에 알린 열린 질문. 실행마다 많아야 하나다.
#[derive(Default)]
pub(crate) struct QuestionWatch(Mutex<HashMap<TaskId, Told>>);

struct Told {
    workspace_id: u32,
    key: String,
    announced: bool,
    delivered: bool,
    place: Option<Place>,
}

impl QuestionWatch {
    fn told(&self) -> MutexGuard<'_, HashMap<TaskId, Told>> {
        tasty_utils::poison::recover_mutex(
            self.0.lock(),
            "announced task questions",
            &QUESTION_WATCH_POISONED,
        )
    }
}

/// `snapshot` 은 그 workspace 의 끝나지 않은 실행 전부를 담아야 한다. 없는 실행의 질문은 닫힌 것으로 본다.
pub(crate) fn reconcile(ctx: &RunnerContext, workspace_id: u32, snapshot: &[Task], now_ms: u64) {
    let hub = &ctx.task_waker_hub;
    let mut open: HashMap<&TaskId, (String, &Task)> = snapshot
        .iter()
        .filter_map(|task| Some((&task.id, (question_key(task)?, task))))
        .collect();
    hub.questions.told().retain(|run_id, told| {
        if told.workspace_id != workspace_id {
            return true;
        }
        if open.get(run_id).is_some_and(|(key, _)| *key == told.key) {
            if told.announced {
                open.remove(run_id);
            }
            return true;
        }
        if told.announced {
            hub.announce(AgentEvent::QuestionClosed {
                run_id: run_id.clone(),
                key: told.key.clone(),
            });
        }
        false
    });
    for (run_id, (key, task)) in open {
        // 같은 workspace 는 한 러너만 맡는다. 저장소나 provider 응답을 기다리는 동안 허브를 잠그지 않는다.
        let previous = hub.questions.told().remove(run_id);
        let mut told = previous.unwrap_or_else(|| Told {
            workspace_id,
            key,
            announced: false,
            delivered: false,
            place: place_of(ctx, run_id),
        });
        if !told.place.as_ref().is_some_and(|p| p.asked_here)
            && let Some(question) = assign::for_user(ctx, task, &mut told, now_ms)
        {
            hub.announce(AgentEvent::QuestionOpened {
                run_id: run_id.clone(),
                key: told.key.clone(),
                question,
            });
            told.announced = true;
        }
        hub.questions.told().insert(run_id.clone(), told);
    }
}

fn place_of(ctx: &RunnerContext, task_run: &str) -> Option<Place> {
    let reader = ctx.task_waker_hub.question_place.get()?.clone();
    let task_run = task_run.to_string();
    ctx.with_memory(move |mem| reader.place(&*mem, &task_run))
}

#[cfg(test)]
#[path = "tests/question_watch_tests.rs"]
mod tests;
