//! 손으로 하는 로컬 실행을 만들고 그 기록을 옮긴다. 돈 머신에서는 실행을 만들고 끝난 실행의 기록을 읽는다
//! ([`finished`]). 마스터에서는 올라온 기록을 실행 없이 끝난 실행으로 저장한다. 저장소와 엔진을 기다리므로 메인
//! 루프에서 부르지 않는다.

use serde_json::{Value, json};
use tasty_network_nodes::handed::{LocalRunRecord, RunRecords};
use tasty_network_nodes::submit::{Submission, Verdict};
use tasty_workflow::{Error, FinishedRun, Prepared, Refusal};
use tasty_workflow_runtime::read::{self, Made};
use tasty_workflow_runtime::{Arrived, WorkflowService};

use super::entrusted::Entrusted;
use super::submission::{Origin, Outcome, Submitter, digest, used_by_another};
use super::{Workflows, not_admitted, wait_engine};

/// 끝난 실행 `run_id`에서 옮길 것. 끝나지 않았으면 거절한다.
pub(crate) fn finished(own: &Workflows, run_id: &str) -> Result<Value, Error> {
    let id = run_id.to_string();
    let found = own
        .memory
        .run_blocking(0, move |mem| read::finished(&*mem, &id))
        .map_err(|error| Error::Store(error.to_string()))??;
    match found {
        Some(Some(run)) => Ok(json!(run)),
        Some(None) => Err(Error::Refused {
            reason: Refusal::RunOpen,
            detail: format!("workflow run {run_id} has not finished"),
        }),
        None => Err(Error::RunNotFound(run_id.to_string())),
    }
}

/// 로컬 실행을 만들고, 올라온 기록을 마스터의 실행 기록에 두는 쪽.
pub(crate) struct LocalRuns {
    pub(crate) own: Workflows,
    pub(crate) submitter: Submitter,
}

/// 정의나 기록이 틀린 것은 다시 해도 같으므로 거절이고, 그 밖의 오류는 지금 하지 못한 것이다.
fn settled(error: Error) -> Result<Verdict, String> {
    match error {
        Error::Definition(_) => Ok(Verdict::Refused(error.to_string())),
        error => Err(error.to_string()),
    }
}

impl LocalRuns {
    /// 그 키로 이미 만든 실행. 접수를 정하다 꺼져 남은, 자원을 받지 못하고 끝난 실행은 지우고 없는 것으로 본다.
    fn run_of(&self, key: &str) -> Result<Option<String>, Error> {
        let Some(run) = Entrusted::new(self.own.clone()).run_of(key)? else {
            return Ok(None);
        };
        let run_id = run.run_id;
        let desk = self.own.tasks.desk();
        if !not_admitted(&self.own.memory, desk, &run_id).map_err(Error::Tasks)? {
            return Ok(Some(run_id));
        }
        if !self.submitter.withdraw(&run_id) {
            let why = format!("workflow run {run_id}, which was not admitted, is not removed yet");
            return Err(Error::Tasks(why));
        }
        Ok(None)
    }

    fn store(&self, ran_on: &str, record: &LocalRunRecord) -> Result<String, Error> {
        let submission = &record.submission;
        let request_digest = digest(&submission.workflow, &submission.inputs);
        let (key, asked) = (submission.key.clone(), request_digest.clone());
        let made = self
            .own
            .memory
            .run_blocking(0, move |mem| read::made_from(&*mem, &key, &asked))
            .map_err(|error| Error::Store(error.to_string()))??;
        match made {
            Made::Run(run_id) => return Ok(run_id),
            Made::Other(run_id) => return Err(used_by_another(&submission.key, &run_id)),
            Made::No => {}
        }
        let run: FinishedRun = serde_json::from_value(record.run.clone()).map_err(|error| {
            tasty_workflow::DefinitionError::new(
                format!("the record is not readable: {error}"),
                "/run",
            )
        })?;
        let prepared = Prepared::read(&submission.workflow, &submission.inputs, &self.own.tasks)?;
        let arrived = Arrived {
            run_id: WorkflowService::new_run_id(),
            request_key: submission.key.clone(),
            request_digest,
            prepared,
            finished: run,
            ran_on: ran_on.to_string(),
            recorded_at: record.recorded_at_ms,
        };
        let run_id = arrived.run_id.clone();
        wait_engine(|done| self.own.engine.keep_finished(arrived, done))?;
        Ok(run_id)
    }
}

impl RunRecords for LocalRuns {
    fn start(&self, submission: &Submission) -> Result<Verdict, String> {
        let made = self.run_of(&submission.key).and_then(|known| match known {
            Some(run_id) => Ok(Verdict::RunId(run_id)),
            None => {
                let origin = Origin {
                    request_key: Some(submission.key.clone()),
                    taken_here: true,
                    ..Default::default()
                };
                let (workflow, inputs) = (&submission.workflow, &submission.inputs);
                match self.submitter.submit(workflow, inputs, origin)? {
                    Outcome::Started(started) => Ok(Verdict::RunId(started.run_id)),
                    // 바로 받을 수 있을 때만 받는 제출이다. 지금 받지 못한 것이 그 제출의 결과다.
                    Outcome::Busy(why) => Ok(Verdict::Refused(why)),
                    Outcome::Unknown(why) => Err(Error::Store(why)),
                    Outcome::HandedOver(_) => {
                        Err(Error::Tasks("the submission was handed over again".into()))
                    }
                }
            }
        });
        made.or_else(settled)
    }

    fn keep(&self, ran_on: &str, record: &LocalRunRecord) -> Result<Verdict, String> {
        self.store(ran_on, record)
            .map(Verdict::RunId)
            .or_else(settled)
    }
}
