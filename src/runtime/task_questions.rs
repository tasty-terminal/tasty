//! 답을 기다리는 task 의 질문을 workflow 자리와 함께 읽는다. `agent.task_questions` 와 러너가 알리는 질문
//! 사건이 같은 모양을 낸다.

use serde_json::Value;
use tasty_agent::TaskStore;
use tasty_agent::task::input_wait::question_view;
use tasty_agent::task::placed::placed_task_run;
use tasty_memory::MemoryStorage;
use tasty_task_runtime::question_watch::{
    AnswerSession, Answerer, DEFAULT_ANSWER_HANDOFF_MS, with_place,
};
use tasty_task_runtime::{Place, QuestionPlace};
use tasty_workflow_runtime::read;

pub(crate) fn answerer_of(run: &tasty_workflow_runtime::view::WorkflowRun) -> Option<Answerer> {
    let role = run.answerer.clone()?;
    let session = run.answering.sessions.get(&role).map(|s| AnswerSession {
        provider: s.provider.clone(),
        surface_id: s.surface_id,
    });
    Some(Answerer {
        role,
        session,
        handoff_after_ms: run
            .answering
            .handoff_after_ms
            .unwrap_or(DEFAULT_ANSWER_HANDOFF_MS),
    })
}

/// workflow 실행 기록에서 task 실행의 자리를 읽는다.
pub(crate) struct WorkflowPlaces;

impl QuestionPlace for WorkflowPlaces {
    fn place(&self, mem: &dyn MemoryStorage, task_run: &str) -> Option<Place> {
        let found = read::slot_of(mem, task_run).and_then(|slot| {
            let Some(slot) = slot else {
                return Ok(None);
            };
            let run = read::run(mem, &slot.run_id)?;
            let answerer = run.as_ref().and_then(answerer_of);
            let asked_here = run
                .as_ref()
                .and_then(|run| run.request_key.as_deref())
                .and_then(placed_task_run)
                .is_some_and(|id| match TaskStore::locate(mem, &id.to_owned()) {
                    Ok(record) => record.is_some(),
                    Err(error) => {
                        tracing::warn!(%error, id, "could not read the task that placed this run");
                        false
                    }
                });
            let job = run.into_iter().flat_map(|run| run.jobs).find_map(|job| {
                let holds = job.slots.iter().any(|one| one.id == slot.slot_id);
                holds.then_some(job.id)
            });
            Ok(Some(Place {
                workflow_run_id: slot.run_id,
                job,
                answerer,
                asked_here,
            }))
        });
        found.unwrap_or_else(|error| {
            tracing::debug!(%error, task_run, "the workflow of a waiting task was not read");
            None
        })
    }
}

/// 이 호스트에서 답을 기다리는 task 의 질문. 먼저 열린 것부터다. `workspace` 는 거르는 값이라 없는
/// workspace 면 비어 있다.
pub(crate) fn read_open(
    mem: &dyn MemoryStorage,
    workspace: Option<u32>,
    now_ms: u64,
) -> tasty_agent::Result<Vec<Value>> {
    let mut found: Vec<(u64, Value)> = TaskStore::open_questions(mem, workspace)?
        .iter()
        .filter_map(|task| {
            let place = WorkflowPlaces.place(mem, &task.id);
            if place.as_ref().is_some_and(|p| p.asked_here) {
                return None;
            }
            let view = question_view(task, now_ms)?;
            let since = view["awaiting_input"]["since"].as_u64().unwrap_or(0);
            Some((since, with_place(task, view, place.as_ref())))
        })
        .collect();
    // 목록은 실행 id 순으로 오므로 같은 때에 열린 것은 그 순서를 지킨다.
    found.sort_by_key(|(since, _)| *since);
    Ok(found.into_iter().map(|(_, view)| view).collect())
}
