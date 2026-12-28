//! 네트워크로 맡은 실행을 요청 키로 찾아 멈춘다. 네트워크에서 벗은 뒤의 멈춤([`super::restart`])이 쓴다.

use tasty_workflow::{Error, Refusal, RunState, SlotState};
use tasty_workflow_runtime::view::{SlotView, WorkflowRun};
use tasty_workflow_runtime::{RunChange, read};

use super::{Workflows, wait_engine};

/// 멈추는 실행이 지금 어디까지 왔는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// 끝나지 않았거나 프로세스나 요소의 정리가 남았다.
    Open,
    /// 프로세스와 요소의 정리까지 끝났다.
    Settled,
    /// 시작했는지나 끝났는지 모르는 자리가 있다. 사람이 손대기 전에는 바뀌지 않는다.
    Unknown,
}

/// 요청 키로 가리키는 실행. 저장소와 엔진을 기다리므로 메인 루프에서 부르지 않는다.
pub(crate) struct Entrusted {
    own: Workflows,
}

impl Entrusted {
    pub(crate) fn new(own: Workflows) -> Self {
        Self { own }
    }

    /// 요청 키의 실행. 없으면 `None`이다. 읽지 못한 기록이 그 실행일 수 있으면 [`Error::Unreadable`]이다.
    pub(crate) fn run_of(&self, key: &str) -> Result<Option<RunChange>, Error> {
        let key = key.to_string();
        self.own
            .memory
            .run_blocking(0, move |mem| read::change_by_request_key(&*mem, &key))
            .map_err(|error| Error::Store(error.to_string()))?
    }

    /// 요청 키의 읽은 실행 전부. 읽지 못한 기록도 그 키의 실행일 수 있으면 [`Error::Unreadable`]을 함께 준다.
    fn runs_of(&self, key: &str) -> Result<(Vec<WorkflowRun>, Option<Error>), Error> {
        let key = key.to_string();
        let found = self
            .own
            .memory
            .run_blocking(0, move |mem| read::by_request_key(&*mem, &key))
            .map_err(|error| Error::Store(error.to_string()))??;
        Ok(found.known())
    }

    /// 그 실행의 자리. 실행이 없으면 비어 있다.
    fn slots(&self, run_id: &str) -> Result<Vec<SlotView>, Error> {
        let id = run_id.to_string();
        let view = self
            .own
            .memory
            .run_blocking(0, move |mem| read::run(&*mem, &id))
            .map_err(|error| Error::Store(error.to_string()))??;
        let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
        Ok(slots.collect())
    }

    /// 그 키의 열린 실행을 모두 취소한다. 취소가 저장된 뒤에 돌아온다. 읽지 못한 기록이 그 키의 실행일 수 있으면
    /// 읽은 것을 취소한 뒤 [`Error::Unreadable`]이다.
    pub(crate) fn cancel(&self, key: &str) -> Result<(), Error> {
        let (runs, unread) = self.runs_of(key)?;
        for run in runs.into_iter().filter(|run| run.state == RunState::Open) {
            self.own.stop_run(&run.run_id)?;
        }
        unread.map_or(Ok(()), Err)
    }

    /// 그 키의 실행이 어디까지 멈췄는가. 하위 실행까지 본다. 실행이 여럿이면 끝나지 않은 것, 모르는 것의 순서로 앞선
    /// 것을 따른다. 실행이 없으면 멈춘 것이다. 끝나지 않은 것이 없어도 읽지 못한 기록이 그 키의 실행일 수 있으면
    /// [`Error::Unreadable`]이다.
    pub(crate) fn end_of(&self, key: &str) -> Result<End, Error> {
        let (runs, unread) = self.runs_of(key)?;
        let mut end = End::Settled;
        for run in runs {
            match self.end_of_run(run.run_id)? {
                End::Open => return Ok(End::Open),
                End::Unknown => end = End::Unknown,
                End::Settled => {}
            }
        }
        unread.map_or(Ok(end), Err)
    }

    fn end_of_run(&self, run_id: String) -> Result<End, Error> {
        let slots = self.slots(&run_id)?;
        if slots.iter().any(|slot| slot.state == SlotState::Unknown) {
            return Ok(End::Unknown);
        }
        let engine = &self.own.engine;
        let found = match wait_engine(|done| engine.delete_run(run_id, true, done)) {
            Ok(found) => found,
            Err(Error::Refused {
                reason: Refusal::RunOpen,
                ..
            }) => return Ok(End::Open),
            Err(error) => return Err(error),
        };
        let desk = self.own.tasks.desk();
        for id in found {
            let slots = self.slots(&id)?;
            for task_run in slots.into_iter().filter_map(|slot| slot.task_run) {
                if !desk
                    .settled(&task_run)
                    .map_err(|error| Error::Tasks(error.0))?
                {
                    return Ok(End::Open);
                }
            }
        }
        Ok(End::Settled)
    }
}
