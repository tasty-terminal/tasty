//! 제출 — 정의를 검증하고, 이 머신이 실행을 만들지 마스터에 넘길지 가른다. 실행을 만들 때는 쥐고 있는 풀
//! 요소를 확보하고 엔진에 맡긴다. 파일과 엔진을 기다리므로 별도 스레드에서만 부른다.
//!
//! 위에서부터 처음 맞는 것을 따른다.
//!
//! 1. 정의가 `local` 이거나 네트워크가 이 머신에 맡긴 제출이면 이 머신에서 모든 task 를 돌린다.
//! 2. 이 머신이 마스터면 실행을 만들고 task 마다 머신을 골라 맡긴다.
//! 3. 그 밖에는 실행을 만들지 않고 제출을 넘긴다.
//!
//! 넘긴 제출을 손으로 로컬 실행으로 바꿨으면([`Origin::taken_here`]) 이 머신에서 돌리고, 같은 키로 다시 낸 같은 제출은
//! 그 실행으로 답한다.
//!
//! 아래에서 올라와 마스터가 받은 제출([`Submitter::take`])은 같은 제출의 실행이 이미 있으면 그 실행으로 답하고,
//! 없으면 이 머신이 아직 마스터일 때만 실행을 만든다. 다시 넘기지 않는다.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_agent::pool::HeldRef;
use tasty_agent::task_def::version_id;
use tasty_memory::writer::MemoryAccess;
use tasty_network_nodes::handed::LocalRun;
use tasty_network_nodes::intake::{Accepting, DECLINES_NEW};
use tasty_network_nodes::submit::{self, HandError, HandedOver, Stand, Submissions};
use tasty_task_runtime::task_runs::{Admission, HoldRefused};
use tasty_workflow::{
    Answering, DefinitionError, Error, Prepared, Refusal, SaveError, SlotState, TaskRuns, Template,
    Work,
};
use tasty_workflow_runtime::read::{self, Made};
use tasty_workflow_runtime::view::WorkflowRun;
use tasty_workflow_runtime::{Submission, WorkflowService};

use super::{Undecided, Workflows, wait_engine};
use crate::adapters::ipc::handler::pipeline::deferred::CallerWatch;
use crate::adapters::workflow_task_runs::{CheckOnly, check_installed, check_placed, only_tries};
use crate::app::services::AppServices;

/// 받지 못한 실행을 닫고 지우기를 기다리는 시간.
const WITHDRAW_WAIT: Duration = Duration::from_secs(10);
/// 호스트가 끝날 때 접수를 정하던 실행을 거두는 시간. 호스트는 러너와 엔진의 끝을 5초까지 기다린다.
const STOPPING_WAIT: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);
const RUNNER_OFF: &str = "The runner of this host is off, so this run may be delayed. \
    Run `tasty agent task-run --action start` on this host to start the runner.";

/// 저장한 task 하나를 실행하는 workflow 의 자리 id.
pub(crate) const SINGLE_SLOT: &str = "task";

pub(crate) enum Outcome<T = Started> {
    Started(T),
    /// 이 머신에 실행을 만들지 않고 마스터에 넘겼다.
    HandedOver(HandedOver),
    /// 바로 받을 수 있을 때만 받는 실행을 지금은 받지 못한다. 실행은 남지 않는다.
    Busy(String),
    /// 저장에 실패했고 실행이 남았는지 읽지도 못했다. 요청 키로 찾으면 정해진다.
    Unknown(String),
}

pub(crate) struct Started {
    pub run_id: String,
    pub name: Option<String>,
    pub warnings: Vec<String>,
    pub jobs: Value,
}

/// 제출한 쪽.
#[derive(Clone, Default)]
pub(crate) struct Origin {
    pub request_key: Option<String>,
    pub surface: Option<u32>,
    pub caller: CallerWatch,
    /// 아래에서 올라와 마스터가 받은 제출이다.
    pub from_below: bool,
    /// 넘긴 제출을 손으로 로컬 실행으로 바꿨다. 그 실행을 만드는 쪽만 적는다.
    pub taken_here: bool,
    pub answering: Option<Answering>,
}

/// 바로 받을 수 있을 때만 받는 실행의 판정.
enum Verdict {
    Admitted,
    Busy(String),
    /// 아직 정해지지 않았다. 요청했으면 그 task 실행이다.
    Pending(Option<String>),
}

/// 요청의 해시. 정의는 task 를 id 로 가리키지 않는 것([`Submitter::whole`])이다. 머신마다 저장된 task 가 달라도
/// 같은 요청이면 같다.
pub(super) fn digest(workflow: &Value, inputs: &Value) -> String {
    submission_digest(workflow, inputs, None)
}

fn submission_digest(workflow: &Value, inputs: &Value, answering: Option<&Answering>) -> String {
    let mut request = json!({ "workflow": workflow, "inputs": inputs });
    if let Some(answering) = answering {
        request["answering"] = json!(answering);
    }
    version_id(&request)
}

/// job 과 그 자리 id.
fn jobs(template: &Template) -> Value {
    let jobs = template.jobs.iter().map(|job| {
        let slots: Vec<&str> = job.slots.iter().map(|s| s.id.as_str()).collect();
        json!({"id": job.id, "slots": slots})
    });
    jobs.collect()
}

/// 요청 키 `key` 를 다른 제출이 이미 썼다.
pub(super) fn used_by_another(key: &str, run_id: &str) -> Error {
    let why = format!(
        "request key '{key}' was already used by a different submission, which became workflow run \
         {run_id}"
    );
    invalid(why, "")
}

fn invalid(message: impl Into<String>, location: &str) -> Error {
    DefinitionError::new(message, location).into()
}

/// 검증만 한다. task 도 실행도 저장하지 않는다.
pub(crate) fn check(own: &Workflows, workflow: &Value, inputs: &Value) -> Result<Value, Error> {
    let tasks = CheckOnly::new(&own.tasks);
    let prepared = Prepared::read(workflow, inputs, &tasks)?;
    only_tries(&prepared, &|task| tasks.tries(task))?;
    if prepared.template().local {
        check_installed(prepared.template(), &|task| tasks.content(task))?;
    } else {
        check_placed(&prepared, &tasks, &|task| tasks.content(task))?;
    }
    let missing = prepared
        .unfilled()
        .map(|name| format!("input '{name}' has no value; a submission must give it"));
    let warnings: Vec<String> = prepared.warnings().iter().cloned().chain(missing).collect();
    let jobs = jobs(prepared.template());
    Ok(json!({"valid": true, "warnings": warnings, "jobs": jobs}))
}

#[derive(Clone)]
pub(crate) struct Submitter {
    own: Workflows,
    memory: MemoryAccess,
    submissions: Arc<dyn Submissions>,
}

impl Submitter {
    pub(crate) fn new(core: &AppServices) -> Self {
        Self::with(
            core.workflows.clone(),
            core.memory_access().clone(),
            core.submissions.clone(),
        )
    }

    pub(crate) fn with(
        own: Workflows,
        memory: MemoryAccess,
        submissions: Arc<dyn Submissions>,
    ) -> Self {
        Self {
            own,
            memory,
            submissions,
        }
    }

    /// 아래에서 올라온 제출의 실행을 찾거나 만든다. 실행의 id 로 답한다. 오류가 `Definition` 이면 다시 해도 같은
    /// 거절이고, 그 밖의 오류는 나중에 다시 하면 달라질 수 있다.
    pub(crate) fn take(
        &self,
        key: String,
        workflow: &Value,
        inputs: &Value,
        caller: CallerWatch,
    ) -> Result<Outcome<String>, Error> {
        let Some(_deciding) = self.deciding_key(&key) else {
            let why = format!("a submission with request key '{key}' is still being decided");
            return Err(Error::Tasks(why));
        };
        match self.made_from(&key, digest(workflow, inputs))? {
            Made::Run(run_id) => return Ok(Outcome::Started(run_id)),
            Made::Other(run_id) => return Err(used_by_another(&key, &run_id)),
            Made::No => {}
        }
        let origin = Origin {
            request_key: Some(key),
            surface: None,
            caller,
            from_below: true,
            taken_here: false,
            answering: None,
        };
        Ok(match self.decide(workflow, inputs, origin)? {
            Outcome::Started(started) => Outcome::Started(started.run_id),
            Outcome::HandedOver(handed) => Outcome::HandedOver(handed),
            Outcome::Busy(why) => Outcome::Busy(why),
            Outcome::Unknown(why) => Outcome::Unknown(why),
        })
    }

    /// 이 호스트가 실행을 맡았고 러너가 꺼져 있으면 경고만 더한다. 러너를 켜거나 제출을 거절하지 않는다.
    pub(crate) fn submit(
        &self,
        workflow: &Value,
        inputs: &Value,
        origin: Origin,
    ) -> Result<Outcome, Error> {
        // 정하는 동안 같은 키로 올라온 제출이 실행을 또 만들지 않게 한다.
        let key = origin.request_key.as_deref();
        let _deciding = key.and_then(|key| self.deciding_key(key));
        let mut outcome = self.decide(workflow, inputs, origin)?;
        if let Outcome::Started(started) = &mut outcome
            && !self.own.tasks.desk().runner_on()
        {
            started.warnings.push(RUNNER_OFF.into());
        }
        Ok(outcome)
    }

    fn decide(&self, workflow: &Value, inputs: &Value, origin: Origin) -> Result<Outcome, Error> {
        // 네트워크 정의 검사가 로컬 task 를 먼저 거절하기 전에 제출 인자의 위치를 알려 준다.
        if let Some(answering) = &origin.answering {
            if origin.from_below
                || (!origin.taken_here
                    && workflow["local"] != true
                    && !matches!(
                        self.submissions.stand().map_err(Error::Tasks)?,
                        Stand::Master
                    ))
            {
                return Err(invalid(
                    "answerers require a local workflow or submission on the master",
                    "/answerers",
                ));
            }
            for (role, session) in &answering.sessions {
                tasty_agent::task::agent::check_provider(&session.provider)
                    .map_err(|e| invalid(e, &format!("/answerers/{role}/provider")))?;
            }
        }
        let entrusted = self.entrusted(&origin)?;
        let prepared = if entrusted {
            Prepared::entrusted(workflow, inputs, &self.own.tasks)?
        } else {
            Prepared::read(workflow, inputs, &self.own.tasks)?
        };
        let missing: Vec<&str> = prepared.unfilled().collect();
        if !missing.is_empty() {
            let message = format!("workflow inputs have no value: {}", missing.join(", "));
            return Err(invalid(message, "/inputs"));
        }
        let tries = only_tries(&prepared, &|task| self.own.tasks.tries(task))?;
        let here = prepared.template().local || origin.taken_here;
        let mut warnings = prepared.warnings().to_vec();
        if let Some(role) = &prepared.template().answerer
            && !origin
                .answering
                .as_ref()
                .is_some_and(|a| a.sessions.contains_key(role))
        {
            warnings.push(format!(
                "No session is bound to answerer '{role}'. Questions go to the user."
            ));
        }
        let started = |run_id| Started {
            run_id,
            name: prepared.template().name.clone(),
            warnings,
            jobs: jobs(prepared.template()),
        };
        if let Some((key, run)) = self.local_run(prepared.template(), &origin)? {
            let whole = self.whole(workflow, prepared.template())?;
            let run_id = self.run_of_taken(key, &digest(&whole, inputs), run)?;
            return Ok(Outcome::Started(started(run_id)));
        }
        if here {
            check_installed(prepared.template(), &|task| self.own.tasks.content(task))?;
        } else {
            let tasks = &self.own.tasks;
            check_placed(&prepared, tasks, &|task| tasks.content(task))?;
            match self.submissions.stand().map_err(Error::Tasks)? {
                Stand::Master if origin.from_below => {}
                Stand::Master => self.check_possible(&prepared)?,
                Stand::Member | Stand::Alone if origin.from_below => {
                    let why = "this machine is no longer the master; the submission stays here";
                    return Err(Error::Tasks(why.into()));
                }
                stand @ (Stand::Member | Stand::Alone) => {
                    if origin.answering.is_some() {
                        return Err(invalid(
                            "answerers cannot be handed to another master",
                            "/answerers",
                        ));
                    }
                    let handed = self.hand_over(workflow, inputs, &prepared, origin, stand)?;
                    return Ok(Outcome::HandedOver(handed));
                }
            }
        }
        let request_digest = match &origin.request_key {
            Some(_) => Some(submission_digest(
                &self.whole(workflow, prepared.template())?,
                inputs,
                origin.answering.as_ref(),
            )),
            None => None,
        };
        // 실행을 만들기 직전에 문을 지나고 접수가 정해질 때까지 쥔다. 임시 거부를 켠 답은 이것을 기다리고,
        // 그때까지 시작하지 않은 실행은 거둔다.
        let accepting = entrusted.then(|| self.submissions.accept()).flatten();
        if entrusted && accepting.is_none() {
            // 같은 키로 이미 접수한 실행이 있으면 새 작업이 아니다.
            let known = match (&origin.request_key, request_digest) {
                (Some(key), Some(digest)) => self.made_from(key, digest)?,
                _ => Made::No,
            };
            return match known {
                Made::Run(run_id) => Ok(Outcome::Started(started(run_id))),
                Made::Other(run_id) => {
                    let key = origin.request_key.unwrap_or_default();
                    Err(used_by_another(&key, &run_id))
                }
                Made::No => Ok(Outcome::Busy(DECLINES_NEW.into())),
            };
        }
        let started = started(WorkflowService::new_run_id());
        let run_id = started.run_id.clone();
        let held = prepared.held()?.into_iter();
        let held: Vec<HeldRef> = held.map(|(pool, id)| HeldRef { pool, id }).collect();
        // 정할 때까지 이 실행은 요청 키로 찾는 쪽에 아직 모르는 실행이다. 버려지면 정한 것이다.
        let undecided = (tries.is_some() || !held.is_empty()).then(|| self.undecided(&run_id));
        // 그동안 이 실행의 변화는 네트워크로도 올라가지 않는다.
        let reporting = tries.is_some().then(|| {
            let key = origin.request_key.as_deref();
            self.own.reports.undecided(&run_id, key)
        });
        let not_taken = |removed| {
            if let Some(reporting) = reporting {
                reporting.refused(removed);
            }
        };
        if !held.is_empty()
            && let Err(refused) = self.own.tasks.desk().hold(&run_id, &held)
        {
            not_taken(true);
            return refused_hold(refused, tries.is_some());
        }
        let submission = Submission {
            run_id: run_id.clone(),
            prepared,
            request_key: origin.request_key,
            request_digest,
            created_by_surface: origin.surface,
            local: here,
            answering: origin.answering.unwrap_or_default(),
        };
        let submitted = wait_engine(|done| self.own.engine.submit(submission, done));
        let stored = match submitted {
            Ok(_) => Ok(true),
            // 저장 실패의 답은 기록이 남지 않았다는 뜻이 아니다. 읽어서 정한다.
            Err(Error::Store(why)) => match self.view(&run_id) {
                Ok(Some(_)) => Ok(true),
                Ok(None) => Err(Error::Store(why)),
                Err(_) => Ok(false),
            },
            Err(error) => Err(error),
        };
        // 실행이 남았을 수 있으면 요소를 그대로 둔다. 다시 켤 때 실행이 없으면 풀로 돌아간다.
        if stored.is_err() && !held.is_empty() {
            self.own.tasks.desk().undo_hold(&run_id);
        }
        if !stored? {
            return Ok(Outcome::Unknown(format!(
                "workflow run {run_id} may have been stored; look it up by its request key"
            )));
        }
        if let Some(slot) = &tries
            && let Some(reason) =
                self.not_admitted(&run_id, slot, &origin.caller, accepting.as_ref())
        {
            not_taken(self.withdraw(&run_id));
            return Ok(Outcome::Busy(reason));
        }
        drop(undecided);
        // 정하는 동안 끝난 실행이 쓰지 않은 요소는 남아 있다.
        if !held.is_empty()
            && !self.own.may_be_open(&run_id)
            && let Err(error) = self.own.tasks.desk().end_hold(&run_id)
        {
            tracing::warn!(%run_id, %error, "held pool elements were not returned");
        }
        Ok(Outcome::Started(started))
    }

    /// 맡을 수 있는 머신이 없는 task 가 있으면 거절한다. 다른 머신에서 올라온 제출은 이미 접수한 것이라 실행으로
    /// 만들고, 그 task 가 머신을 고르다가 같은 까닭으로 실패한다.
    fn check_possible(&self, prepared: &Prepared) -> Result<(), Error> {
        let tasks = &self.own.tasks;
        for shared in prepared.shared(tasks)? {
            let contents = shared.tasks.iter().map(|task| tasks.content(task));
            let contents = contents.collect::<Result<Vec<_>, _>>()?;
            let Err(why) = tasks.desk().possible(&contents) else {
                continue;
            };
            return Err(invalid(why, &shared.location));
        }
        Ok(())
    }

    /// 네트워크가 이 머신에 맡긴 제출인가. 맡길 때 요청 키를 먼저 저장하므로 키로 안다.
    fn entrusted(&self, origin: &Origin) -> Result<bool, Error> {
        match &origin.request_key {
            Some(key) if !origin.from_below => {
                self.submissions.entrusted(key).map_err(Error::Tasks)
            }
            _ => Ok(false),
        }
    }

    fn made_from(&self, key: &str, digest: String) -> Result<Made, Error> {
        let key = key.to_string();
        self.memory
            .run_blocking(0, move |mem| read::made_from(&*mem, &key, &digest))
            .map_err(|e| Error::Store(e.to_string()))?
    }

    /// 같은 키로 넘겼다가 로컬 실행으로 바꾼 제출. `local` workflow 와, 그 실행을 만드는 제출과, 아래에서 올라온 제출은
    /// 그것을 다시 낸 것이 아니다.
    fn local_run<'a>(
        &self,
        template: &Template,
        origin: &'a Origin,
    ) -> Result<Option<(&'a str, LocalRun)>, Error> {
        match &origin.request_key {
            Some(key) if !template.local && !origin.taken_here && !origin.from_below => {
                let run = self.submissions.local_run(key).map_err(Error::Tasks)?;
                Ok(run.map(|run| (key.as_str(), run)))
            }
            _ => Ok(None),
        }
    }

    /// 로컬 실행으로 바꾼 제출 `run` 을 같은 키로 다시 냈다. 내용이 같으면 그 실행의 id 다. 실행을 만들지 않는다.
    fn run_of_taken(&self, key: &str, asked: &str, run: LocalRun) -> Result<String, Error> {
        let same = match &run.submission {
            Some(one) => digest(&one.workflow, &one.inputs) == asked,
            // 기록을 넣은 뒤에는 정의가 없다. 실행에 남은 해시로 본다.
            None => matches!(self.made_from(key, asked.to_string())?, Made::Run(_)),
        };
        let run_on = "that was taken off the network list to run on this machine";
        if !same {
            let why = format!(
                "request key '{key}' was already used by a different submission {run_on}; use a new key"
            );
            return Err(invalid(why, ""));
        }
        if let Some(run_id) = run.run_id {
            return Ok(run_id);
        }
        Err(match run.refused {
            Some(refused) => invalid(
                format!(
                    "request key '{key}' belongs to a submission {run_on}, and its run was refused: \
                     {refused}; `tasty tool network pending run-local` with its number tries again"
                ),
                "",
            ),
            None => Error::Tasks(format!(
                "request key '{key}' belongs to a submission {run_on}, and its run is not made yet"
            )),
        })
    }

    /// 실행을 만들지 않고 넘긴다. 다른 머신이 읽을 수 있게 저장된 task 는 그 내용을 싣는다.
    fn hand_over(
        &self,
        workflow: &Value,
        inputs: &Value,
        prepared: &Prepared,
        origin: Origin,
        stand: Stand,
    ) -> Result<HandedOver, Error> {
        if let Some((pool, id)) = prepared.held()?.first() {
            let message = format!(
                "element '{id}' of pool '{pool}' is held on this machine; only a workflow with \
                 \"local\": true can take it here"
            );
            return Err(invalid(message, "/inputs"));
        }
        let workflow = self.whole(workflow, prepared.template())?;
        let key = origin.request_key;
        let request_key = key.unwrap_or_else(WorkflowService::new_run_id);
        let one = submit::Submission {
            key: request_key.clone(),
            workflow,
            inputs: inputs.clone(),
        };
        let handed_over = self.submissions.hand_over(one).map_err(|why| match why {
            HandError::TooLarge { bytes } => invalid(
                format!("the workflow is too large to hand over ({bytes} bytes)"),
                "",
            ),
            HandError::KeyTaken => invalid(
                format!(
                    "request key '{request_key}' was already used by a different submission that \
                     has not left this machine; use a new key"
                ),
                "",
            ),
            HandError::Unavailable(why) => Error::Tasks(why),
        })?;
        Ok(HandedOver {
            handed_over,
            in_network: stand == Stand::Member,
            request_key,
            name: prepared.template().name.clone(),
            warnings: prepared.warnings().to_vec(),
            jobs: jobs(prepared.template()),
        })
    }

    /// 이 머신의 task 저장소 없이 읽을 수 있는 정의.
    fn whole(&self, workflow: &Value, template: &Template) -> Result<Value, Error> {
        let mut workflow = workflow.clone();
        self.carry_contents(&mut workflow, template)?;
        Ok(workflow)
    }

    /// 정의의 자리가 id 로 가리키는 task 를 검증할 때 고정한 판의 내용으로 바꾼다. 하위 정의도 같다.
    fn carry_contents(&self, workflow: &mut Value, template: &Template) -> Result<(), Error> {
        for (i, job) in template.jobs.iter().enumerate() {
            for (j, slot) in job.slots.iter().enumerate() {
                let at = format!("/jobs/{i}/graph/tasks/{j}");
                match &slot.work {
                    Work::Task(task) => {
                        if let Some(written) = workflow.pointer_mut(&format!("{at}/task"))
                            && written.is_string()
                        {
                            *written = self.own.tasks.content(task)?;
                        }
                    }
                    Work::Call(call) => {
                        let child = workflow.pointer_mut(&format!("{at}/call/definition"));
                        let child = child.ok_or_else(|| {
                            Error::Unreadable(format!("no called definition at {at}"))
                        })?;
                        self.carry_contents(child, &call.template)?;
                    }
                    Work::Given(_) => {}
                }
            }
        }
        Ok(())
    }

    /// 이 키의 제출을 처리하는 동안의 표지. 이미 처리하고 있으면 없다.
    fn deciding_key(&self, key: &str) -> Option<Deciding> {
        let submitting = &self.own.submitting;
        submitting
            .begin(key)
            .then(|| Deciding(submitting.clone(), key.to_string()))
    }

    fn undecided(&self, run_id: &str) -> Deciding {
        self.own.undecided.begin(run_id);
        Deciding(self.own.undecided.clone(), run_id.to_string())
    }

    pub(crate) fn view(&self, run_id: &str) -> Result<Option<WorkflowRun>, Error> {
        let id = run_id.to_string();
        self.memory
            .run_blocking(0, move |mem| read::run(&*mem, &id))
            .map_err(|e| Error::Store(e.to_string()))?
    }

    /// 자원을 받을 수 있는지 정해질 때까지 기다린다. 받지 못했으면 그 까닭이고, 받았으면 없다. 기다릴 수 없게
    /// 되거나, 네트워크가 맡긴 제출(`accepting`)인데 임시 거부가 켜지면 아직 시작하지 않은 실행만 취소하고 그 까닭을
    /// 돌려준다. 시작하는 중이면 정해질 때까지 더 본다.
    fn not_admitted(
        &self,
        run_id: &str,
        slot: &str,
        caller: &CallerWatch,
        accepting: Option<&Accepting>,
    ) -> Option<String> {
        let mut stopping_until = None;
        let mut declined = false;
        loop {
            let task_run = match self.verdict(run_id, slot) {
                Verdict::Admitted => return None,
                Verdict::Busy(reason) => return Some(reason),
                Verdict::Pending(task_run) => task_run,
            };
            let desk = self.own.tasks.desk();
            let stopping = self.own.stopping.load(Ordering::Acquire);
            let leaving = if stopping {
                Some("the host is shutting down")
            } else if caller.left() {
                Some("the caller left before the submission was decided")
            } else {
                None
            };
            match (leaving, task_run) {
                (Some(_), None) => self.cancel_open(run_id),
                (why, Some(task_run)) => {
                    let off = || "the runner of this host is off, so nothing can be admitted";
                    let why = why.or_else(|| (!desk.runner_on()).then(off));
                    let why = why.or_else(|| declined.then_some(DECLINES_NEW));
                    if let Some(why) = why
                        && matches!(desk.cancel_unstarted(&task_run), Ok(true))
                    {
                        return Some(why.into());
                    }
                }
                (None, None) => {}
            }
            // 엔진이나 저장소가 답하지 않아도 호스트의 끝을 붙잡지 않는다. 실행은 저장된 채로 남는다.
            if stopping {
                let until = *stopping_until.get_or_insert_with(|| Instant::now() + STOPPING_WAIT);
                if Instant::now() >= until {
                    return None;
                }
            }
            // 켜지면 바로 깨어난다. 이미 켜진 것을 알고도 거두지 못했으면 다음 차례까지 쉰다.
            match accepting {
                Some(accepting) if !declined => declined = accepting.declined_within(POLL),
                _ => {
                    tasty_utils::time::sleep(POLL);
                    declined = accepting.is_some_and(|one| one.declined_within(Duration::ZERO));
                }
            }
        }
    }

    /// 바로 받을 수 있을 때만 받는 자리의 지금 판정.
    fn verdict(&self, run_id: &str, slot_id: &str) -> Verdict {
        let slot = match self.view(run_id) {
            Ok(Some(view)) => {
                let mut slots = view.jobs.into_iter().flat_map(|j| j.slots);
                slots.find(|slot| slot.id == slot_id)
            }
            Ok(None) => return Verdict::Admitted,
            Err(_) => return Verdict::Pending(None),
        };
        let Some(slot) = slot else {
            return Verdict::Admitted;
        };
        let Some(task_run) = slot.task_run else {
            return match slot.state {
                SlotState::Cancelled => {
                    Verdict::Busy("the run was cancelled before it started".into())
                }
                state if state.is_terminal() => Verdict::Admitted,
                _ => Verdict::Pending(None),
            };
        };
        match self.own.tasks.desk().admission(&task_run) {
            Ok(Admission::Busy { reason }) => Verdict::Busy(reason),
            Ok(Admission::Admitted) => Verdict::Admitted,
            Ok(Admission::Pending) | Err(_) => Verdict::Pending(Some(task_run)),
        }
    }

    /// 시작하지 않고 끝난 실행을 닫고 지운다. 요소는 원래 쥐던 쪽으로 돌아간다. 지웠으면 참이다.
    pub(super) fn withdraw(&self, run_id: &str) -> bool {
        self.own.tasks.desk().undo_hold(run_id);
        let stopping = self.own.stopping.load(Ordering::Acquire);
        let until = Instant::now()
            + if stopping {
                STOPPING_WAIT
            } else {
                WITHDRAW_WAIT
            };
        loop {
            match self.delete(run_id, false) {
                Ok(_) => return true,
                Err(Error::Refused {
                    reason: Refusal::RunOpen,
                    ..
                }) if Instant::now() < until => self.cancel_open(run_id),
                Err(Error::Definition(_)) if Instant::now() < until => {}
                Err(error) => {
                    tracing::warn!(%run_id, %error, "a run that was not admitted stays recorded");
                    return false;
                }
            }
            tasty_utils::time::sleep(POLL);
        }
    }

    fn cancel_open(&self, run_id: &str) {
        if let Err(error) = self.own.stop_run(run_id) {
            tracing::debug!(%run_id, %error, "a run that was not admitted was not cancelled");
        }
    }

    /// 끝난 실행과 하위 실행을 지운다. 프로세스나 요소의 정리가 남았으면 거절한다. 반환: 지운 실행 id.
    pub(crate) fn delete(&self, run_id: &str, dry_run: bool) -> Result<Vec<String>, Error> {
        let delete =
            |dry| wait_engine(|done| self.own.engine.delete_run(run_id.to_string(), dry, done));
        let found = delete(true)?;
        let mut task_runs = Vec::new();
        for id in &found {
            let view = self.view(id)?;
            let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
            task_runs.extend(slots.filter_map(|s| s.task_run));
        }
        let desk = self.own.tasks.desk();
        for task_run in &task_runs {
            if !desk.settled(task_run).map_err(|e| Error::Tasks(e.0))? {
                let why = format!(
                    "task run {task_run} of workflow run {run_id} is still being cleaned up; \
                     delete the run again later"
                );
                return Err(invalid(why, "/run_id"));
            }
        }
        if dry_run {
            return Ok(found);
        }
        let deleted = delete(false)?;
        for task_run in &task_runs {
            // 남은 기록은 오래되면 task 쪽이 지운다.
            if let Err(error) = desk.delete(task_run) {
                tracing::debug!(%task_run, %error, "the record of a task run stays");
            }
        }
        Ok(deleted)
    }

    /// 저장된 task 하나를 실행하는 정의. `task` 는 task id 이거나 내용이고, 내용이면 저장한다. task 가 `local`
    /// 이면 정의도 `local` 이다.
    pub(crate) fn single(&self, task: &Value) -> Result<Value, Error> {
        let tasks = &self.own.tasks;
        let (id, name) = match task {
            Value::String(id) => (id.clone(), None),
            content => {
                let id = tasks.save(content).map_err(|e| match e {
                    SaveError::Invalid { message, location } => {
                        invalid(message, &format!("/task{location}"))
                    }
                    SaveError::Unavailable(e) => e.into(),
                })?;
                (id, content.get("name").and_then(Value::as_str))
            }
        };
        let pinned = tasks
            .pin(&id)?
            .ok_or_else(|| invalid(format!("no task {id} is stored"), "/task"))?;
        let input = tasks.contract(&pinned)?.input;
        let local = tasks.content(&pinned)?.get("local") == Some(&json!(true));
        Ok(tasty_workflow::single(&id, &input, name, local)?)
    }

    /// 자리 하나짜리 실행의 task 실행 id 와 고정한 task.
    pub(crate) fn single_slot(&self, run_id: &str) -> Result<Value, Error> {
        let view = self.view(run_id)?;
        let slots = view.into_iter().flat_map(|v| v.jobs).flat_map(|j| j.slots);
        let slot = slots
            .into_iter()
            .find(|s| s.id == SINGLE_SLOT)
            .ok_or_else(|| Error::RunNotFound(run_id.to_string()))?;
        let tasty_workflow_runtime::view::SlotWork::Task(task) = slot.work else {
            return Err(Error::Unreadable(format!(
                "workflow run {run_id} runs no task"
            )));
        };
        Ok(json!({
            "run_id": run_id, "slot": SINGLE_SLOT, "task_run": slot.task_run,
            "task_id": task.task_id, "task_version": task.version,
        }))
    }
}

/// 접수나 요청 키의 제출을 정하는 중이라는 표지. 버려지면 내려간다.
struct Deciding(Undecided, String);

impl Drop for Deciding {
    fn drop(&mut self) {
        self.0.end(&self.1);
    }
}

fn refused_hold(refused: HoldRefused, tries: bool) -> Result<Outcome, Error> {
    let error = match refused {
        HoldRefused::NotHeld { pool, id } => invalid(
            format!("element '{id}' of pool '{pool}' is not held by a terminal"),
            "/inputs",
        ),
        HoldRefused::Unanswered(why) => Error::Tasks(why),
    };
    if tries {
        return Ok(Outcome::Busy(error.to_string()));
    }
    Err(error)
}
