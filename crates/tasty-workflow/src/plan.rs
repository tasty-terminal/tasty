//! 정의를 고정한 구조로 만든다 — task 의 지금 판을 적고, job 층 규칙과 자리 사이의 연결을 검증한다.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tasty_contract::pointer::schema_at;
use tasty_contract::types::{TypeDefs, TypeSchema};

use crate::binding::{InputBinding, SourceRead};
use crate::call::{self, CallDef, Each, Repeat};
use crate::check::{self, JobTypes};
use crate::condition;
use crate::definition::{Definition, JobDef, OnFailure, ResultSource, SlotDef, StartWhen, WorkDef};
use crate::element::{self, Receivers};
use crate::error::{DefinitionError, Error, Result};
use crate::given::Given;
use crate::ports::{PinnedTask, TaskContract, TaskRuns};
use crate::result;
use crate::slot_types::{SlotTypes, TypedSlot, inlined};
use crate::transition::Transitions;

pub(crate) const MAX_JOB_ID_LEN: usize = 64;
pub(crate) const MAX_SLOT_ID_LEN: usize = 128;
const MAX_RESULT_NAMES: usize = 64;
const MAX_RESULT_NAME_LEN: usize = 64;
const MAX_SKELETON_BYTES: usize = 64 * 1024;
/// 정의 하나의 자리 수 상한.
pub(crate) const MAX_SLOTS: usize = 1000;

/// 검증하고 판을 고정한 정의. 실행 기록이 그대로 싣는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 제출받은 머신에서만 돈다. 하위 정의에 없어도 부르는 실행이 그렇다면 함께 그렇다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answerer: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub types: BTreeMap<String, TypeSchema>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub inputs: Map<String, Value>,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub slots: Vec<Slot>,
    pub result: BTreeMap<String, ResultSource>,
}

/// 자리. id 는 실행 하나 안에서 겹치지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub id: String,
    pub work: Work,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// 이 자리와 같은 머신에서 돌아야 하는 앞 자리. 실행이 이 머신에만 있으면 늘 그렇다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_machine_as: Option<String>,
    #[serde(default)]
    pub on_failure: OnFailure,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, InputBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transitions: Option<Transitions>,
    /// 연결한 입력 필드 가운데 값이 없어도 되는 것(optional 이거나 기본값이 있다).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub may_be_absent: BTreeSet<String>,
    /// 뒤 자리가 넘겨받을 요소 필드. 실행이 성공해도 풀에 돌려주지 않게 한다.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub keep: BTreeSet<String>,
    /// 맡긴 쪽이 이 자리의 출력을 읽는다. 결과를 줄여야 하면 이 출력을 나중에 비운다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_outside: bool,
}

impl Slot {
    /// 여기서 돌지 않고 결과만 받는가.
    pub fn is_given(&self) -> bool {
        matches!(self.work, Work::Given(_))
    }

    /// 전이로 고를 수 있는 자리.
    pub fn selects(&self) -> Vec<String> {
        match &self.work {
            Work::Given(given) => given.selects.clone(),
            _ => self
                .transitions
                .as_ref()
                .map(Transitions::targets)
                .unwrap_or_default(),
        }
    }

    /// 레코드 목록으로 읽는 자리.
    pub(crate) fn record_slots(&self) -> impl Iterator<Item = &String> {
        self.bindings.values().flat_map(|b| match b {
            InputBinding::RecordsOf { slots } => slots.as_slice(),
            _ => &[],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Work {
    Task(PinnedTask),
    Call(Box<Call>),
    /// 여기서 돌지 않고 결과만 받는다.
    Given(Given),
}

/// 고정한 호출. 하위 정의도 판까지 고정했으므로 실행 중에 다시 읽지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub template: Template,
    pub job: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreach: Option<Each>,
    pub input: TypeSchema,
    pub output: TypeSchema,
}

/// 검증 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub template: Template,
    /// 거절할 일은 아니지만 알릴 것.
    pub warnings: Vec<String>,
}

/// 자리의 입력·출력 타입.
pub(crate) fn contract_of(work: &Work, tasks: &dyn TaskRuns) -> Result<Rc<TaskContract>> {
    Ok(Rc::new(match work {
        Work::Task(pinned) => tasks.contract(pinned)?,
        Work::Call(call) => TaskContract {
            types: TypeDefs::default(),
            input: call.input.clone(),
            output: call.output.clone(),
            session: None,
        },
        Work::Given(given) => TaskContract {
            types: TypeDefs::default(),
            input: TypeSchema::unit(),
            output: given.output.clone(),
            session: None,
        },
    }))
}

/// 실행 입력 선언의 타입(object).
pub(crate) fn run_input_schema(
    defs: &TypeDefs,
    inputs: &Map<String, Value>,
) -> std::result::Result<TypeSchema, DefinitionError> {
    TypeSchema::from_json(&json!({"type": "object", "fields": inputs}))
        .and_then(|s| defs.check_schema_at(&s, "").map(|()| s))
        .map_err(|e| DefinitionError::new(format!("inputs: {e}"), format!("/inputs{}", e.path)))
}

/// 직접 적은 task 를 꺼낸 정의를 검증한다. 저장소를 바꾸지 않는다.
pub fn plan(definition: &Definition, tasks: &dyn TaskRuns) -> Result<Plan> {
    let mut warnings = Vec::new();
    let template = plan_template(definition, tasks, &mut warnings)?;
    Ok(Plan { template, warnings })
}

fn plan_template(
    definition: &Definition,
    tasks: &dyn TaskRuns,
    warnings: &mut Vec<String>,
) -> Result<Template> {
    let planner = Planner::new(definition, tasks)?;
    let order = check_jobs(&definition.jobs)?;
    let mut jobs: Vec<Option<Job>> = vec![None; definition.jobs.len()];
    let mut docs = BTreeMap::new();
    let mut receivers = Receivers::default();
    for i in order {
        let (job, doc) = planner.plan_job(i, &docs, &mut receivers, warnings)?;
        docs.insert(job.id.clone(), doc);
        jobs[i] = Some(job);
    }
    Ok(Template {
        name: definition.name.clone(),
        version: definition.version.clone(),
        local: definition.local,
        answerer: definition.answerer.clone(),
        types: definition.types.clone(),
        inputs: definition.inputs.clone(),
        jobs: jobs.into_iter().flatten().collect(),
    })
}

struct Planner<'d> {
    definition: &'d Definition,
    tasks: &'d dyn TaskRuns,
    defs: TypeDefs,
    inputs: TypeSchema,
    /// 자리 id → job 순번.
    owners: BTreeMap<&'d str, usize>,
}

impl<'d> Planner<'d> {
    fn new(definition: &'d Definition, tasks: &'d dyn TaskRuns) -> Result<Self> {
        let defs = TypeDefs::new(definition.types.clone());
        defs.check()
            .map_err(|e| DefinitionError::new(format!("types: {e}"), e.path.clone()))?;
        let inputs = run_input_schema(&defs, &definition.inputs)?;
        element::check_run_inputs(&defs, &inputs)
            .map_err(|why| DefinitionError::new(format!("inputs: {why}"), "/inputs"))?;
        Ok(Self {
            definition,
            tasks,
            defs,
            inputs,
            owners: slot_owners(&definition.jobs)?,
        })
    }

    fn plan_job(
        &self,
        index: usize,
        docs: &BTreeMap<String, TypeSchema>,
        receivers: &mut Receivers,
        warnings: &mut Vec<String>,
    ) -> Result<(Job, TypeSchema)> {
        let def = &self.definition.jobs[index];
        let at = format!("/jobs/{index}");
        let slots_at = format!("{at}/graph/tasks");
        for (i, slot) in def.slots.iter().enumerate() {
            check::references(slot, &format!("{slots_at}/{i}"), |id| {
                self.reference(index, id)
            })?;
        }
        let mut slots = Vec::with_capacity(def.slots.len());
        for (i, slot) in def.slots.iter().enumerate() {
            slots.push(self.pin_slot(slot, &format!("{slots_at}/{i}"), warnings)?);
        }
        let contracts = slots
            .iter()
            .map(|s| contract_of(&s.work, self.tasks))
            .collect::<Result<Vec<_>>>()?;
        let types = SlotTypes::new(
            slots
                .iter()
                .zip(&contracts)
                .map(|(def, contract)| TypedSlot {
                    def,
                    contract: contract.clone(),
                })
                .collect(),
        );
        let needed = def
            .needs
            .iter()
            .filter_map(|n| docs.get(n).map(|t| (n.clone(), t.clone())))
            .collect();
        let outer = JobTypes {
            docs: &needed,
            defs: &self.defs,
            inputs: &self.inputs,
        };
        check::job(&types, &slots_at, &outer)?;
        check_repeats(&types, &slots_at)?;
        receivers.add(&types, &slots_at)?;
        warnings.extend(types.slots().filter_map(|s| combined_documents(s.def)));
        let doc = result::doc_type(result_types(&types, def, &at)?);
        let absent: Vec<_> = types.slots().map(check::absent_fields).collect();
        let kept = check::kept_fields(&types);
        drop(types);
        for (slot, may_be_absent) in slots.iter_mut().zip(absent) {
            slot.may_be_absent = may_be_absent;
            slot.keep = kept.get(&slot.id).cloned().unwrap_or_default();
        }
        let job = Job {
            id: def.id.clone(),
            needs: def.needs.clone(),
            start_when: def.start_when,
            slots,
            result: def.result.clone(),
        };
        Ok((job, doc))
    }

    /// 같은 job 의 자리인지 본다. 아니면 까닭.
    fn reference(&self, job: usize, id: &str) -> std::result::Result<(), String> {
        match self.owners.get(id) {
            Some(&owner) if owner == job => Ok(()),
            Some(_) => Err(format!(
                "{id} is outside job {}; a job reads other jobs only through from_job",
                self.definition.jobs[job].id
            )),
            None => Err(format!("not found: {id}")),
        }
    }

    fn pin_slot(&self, slot: &SlotDef, at: &str, warnings: &mut Vec<String>) -> Result<Slot> {
        let work = match &slot.work {
            WorkDef::Task(id) => Work::Task(self.tasks.pin(id)?.ok_or_else(|| {
                DefinitionError::new(
                    format!("task {}: no stored task {id}", slot.id),
                    format!("{at}/task"),
                )
            })?),
            WorkDef::Call(def) => Work::Call(Box::new(self.pin_call(
                def,
                &format!("{at}/call"),
                warnings,
            )?)),
            WorkDef::Given(given) => {
                TypeDefs::default()
                    .check_schema_at(&given.output, "")
                    .map_err(|e| {
                        let message = format!("task {}: output: {e}", slot.id);
                        DefinitionError::new(message, format!("{at}/given/output{}", e.path))
                    })?;
                Work::Given(given.clone())
            }
        };
        Ok(Slot {
            id: slot.id.clone(),
            work,
            depends_on: slot.depends_on.clone(),
            same_machine_as: slot.same_machine_as.clone(),
            on_failure: slot.on_failure.clone(),
            bindings: slot.bindings.clone(),
            transitions: slot.transitions.clone(),
            may_be_absent: BTreeSet::new(),
            keep: BTreeSet::new(),
            read_outside: slot.read_outside,
        })
    }

    fn pin_call(&self, def: &CallDef, at: &str, warnings: &mut Vec<String>) -> Result<Call> {
        let nested = format!("{at}/definition");
        let child = Definition::from_json(&def.definition).map_err(|e| e.under(&nested))?;
        let template = plan_template(&child, self.tasks, warnings).map_err(|e| match e {
            Error::Definition(e) => Error::Definition(e.under(&nested)),
            other => other,
        })?;
        let input = call::input_type(def, &template, at)?;
        let doc = self.child_document(&template, &def.job, at)?;
        let output = call::output_type(def, doc);
        call::check_previous(def, &input, &output, at)?;
        Ok(Call {
            template,
            job: def.job.clone(),
            repeat: def.repeat.clone(),
            foreach: def.foreach.clone(),
            input,
            output,
        })
    }

    /// 하위 정의에서 고른 job 의 결과 문서 타입.
    fn child_document(&self, child: &Template, job: &str, at: &str) -> Result<TypeSchema> {
        let Some(job) = child.jobs.iter().find(|j| j.id == job) else {
            return Err(DefinitionError::new(
                format!("no such child job: {job}"),
                format!("{at}/job"),
            )
            .into());
        };
        job_document(job, self.tasks, at)
    }
}

/// 고정한 job 의 결과 문서 타입.
pub(crate) fn job_document(job: &Job, tasks: &dyn TaskRuns, at: &str) -> Result<TypeSchema> {
    let slots = job
        .slots
        .iter()
        .map(|def| {
            Ok(TypedSlot {
                def,
                contract: contract_of(&def.work, tasks)?,
            })
        })
        .collect::<Result<_>>()?;
    let outputs = result_fields(&SlotTypes::new(slots), &job.result, at)?;
    Ok(result::doc_type(outputs))
}

/// `repeat.until` 은 호출 자신의 출력을 읽는다.
fn check_repeats(types: &SlotTypes<'_>, at: &str) -> std::result::Result<(), DefinitionError> {
    for (i, slot) in types.slots().enumerate() {
        if let Work::Call(call) = &slot.def.work
            && let Some(repeat) = &call.repeat
        {
            let at = format!("{at}/{i}/call/repeat/until");
            condition::check(slot, &repeat.until, &at, types)?;
        }
    }
    Ok(())
}

fn combined_documents(slot: &Slot) -> Option<String> {
    let jobs: BTreeSet<&str> = slot
        .bindings
        .values()
        .filter_map(|b| match b {
            InputBinding::FromJob { source, .. } => Some(source.from_job.as_str()),
            _ => None,
        })
        .collect();
    let n = jobs.len();
    (n > 1).then(|| {
        format!(
            "task {}: its input combines {n} job result documents and may reach {n} x 256 KiB; \
             inputs over the value limit fail at the input stage",
            slot.id
        )
    })
}

type Checked<T> = std::result::Result<T, DefinitionError>;

fn result_types(
    types: &SlotTypes<'_>,
    job: &JobDef,
    at: &str,
) -> Checked<BTreeMap<String, TypeSchema>> {
    result_fields(types, &job.result, &format!("{at}/result"))
}

/// 결과 이름마다의 타입. 자리는 같은 job 에 있어야 하고 위치는 그 값의 타입 안이어야 한다.
fn result_fields(
    types: &SlotTypes<'_>,
    sources: &BTreeMap<String, ResultSource>,
    at: &str,
) -> Checked<BTreeMap<String, TypeSchema>> {
    let mut out = BTreeMap::new();
    for (name, source) in sources {
        let fail = |m: String, key: &str| {
            DefinitionError::new(format!("result {name}: {m}"), format!("{at}/{name}/{key}"))
        };
        let Some(slot) = types.get(&source.from_task) else {
            let message = format!("task {} is not in this job", source.from_task);
            return Err(fail(message, "from_task"));
        };
        if slot.def.is_given() {
            let message = format!("task {} does not run here", source.from_task);
            return Err(fail(message, "from_task"));
        }
        if source.read == SourceRead::Element {
            let message = "a pool element is not a job result; it goes back to the pool when the \
                           last task holding it ends";
            return Err(fail(message.into(), "read"));
        }
        let schema = check::source_schema(slot, source.read).map_err(|m| fail(m, "read"))?;
        let defs = &slot.contract.types;
        let typed = schema_at(defs, &schema, &source.pointer)
            .and_then(|(at, _)| inlined(defs, &at))
            .map_err(|e| {
                let message = format!(
                    "value of task {} at '{}': {e}",
                    source.from_task, source.pointer
                );
                fail(message, "pointer")
            })?;
        out.insert(name.clone(), typed);
    }
    Ok(out)
}

// ── job 층 규칙 ─────────────────────────────────────────────────────────────

/// job 층 규칙을 검사하고 `needs` 순서를 준다.
fn check_jobs(jobs: &[JobDef]) -> Checked<Vec<usize>> {
    if jobs.is_empty() {
        return Err(DefinitionError::new(
            "a workflow needs at least one job",
            "/jobs",
        ));
    }
    for (i, job) in jobs.iter().enumerate() {
        let at = format!("/jobs/{i}");
        check_id("job", &job.id, MAX_JOB_ID_LEN, "_-")
            .map_err(|m| DefinitionError::new(m, format!("{at}/id")))?;
        if jobs[..i].iter().any(|p| p.id == job.id) {
            return Err(DefinitionError::new(
                format!("job id {} appears more than once", job.id),
                format!("{at}/id"),
            ));
        }
        if job.slots.is_empty() {
            return Err(DefinitionError::new(
                format!("job {} needs at least one task", job.id),
                format!("{at}/graph/tasks"),
            ));
        }
        check_needs(jobs, job, &at)?;
        check_result_names(job, &format!("{at}/result"))?;
    }
    let total: usize = jobs.iter().map(|j| j.slots.len()).sum();
    if total > MAX_SLOTS {
        return Err(DefinitionError::new(
            format!("a workflow holds at most {MAX_SLOTS} tasks across its jobs, got {total}"),
            "/jobs",
        ));
    }
    job_order(jobs)
}

pub fn check_answerer(role: &str) -> std::result::Result<(), String> {
    check_id("answerer", role, MAX_JOB_ID_LEN, "_-")
}

fn check_id(what: &str, id: &str, max: usize, extra: &str) -> std::result::Result<(), String> {
    if id.is_empty() || id.len() > max {
        return Err(format!("{what} id {id:?} must be 1..={max} characters"));
    }
    let bad = id
        .chars()
        .find(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit() && !extra.contains(*c));
    match bad {
        Some(c) => Err(format!(
            "{what} id {id:?} has {c:?}; allowed: lowercase letters, digits and {}",
            extra
                .chars()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(" ")
        )),
        None => Ok(()),
    }
}

fn check_needs(jobs: &[JobDef], job: &JobDef, at: &str) -> Checked<()> {
    for (k, need) in job.needs.iter().enumerate() {
        let message = if *need == job.id {
            format!("job {} cannot need itself", job.id)
        } else if !jobs.iter().any(|o| o.id == *need) {
            format!("job {}: needs unknown job {need}", job.id)
        } else if job.needs[..k].contains(need) {
            format!("job {}: needs lists {need} more than once", job.id)
        } else {
            continue;
        };
        return Err(DefinitionError::new(message, format!("{at}/needs/{k}")));
    }
    Ok(())
}

fn check_result_names(job: &JobDef, at: &str) -> Checked<()> {
    if job.result.len() > MAX_RESULT_NAMES {
        return Err(DefinitionError::new(
            format!(
                "job {}: result declares {} names; at most {MAX_RESULT_NAMES}",
                job.id,
                job.result.len()
            ),
            at,
        ));
    }
    for name in job.result.keys() {
        check_id("result", name, MAX_RESULT_NAME_LEN, "_")
            .map_err(|m| DefinitionError::new(m, format!("{at}/{name}")))?;
    }
    let skeleton = result::skeleton_bytes(job.result.keys());
    if skeleton > MAX_SKELETON_BYTES {
        return Err(DefinitionError::new(
            format!(
                "job {}: an empty result document would take {skeleton} bytes; at most \
                 {MAX_SKELETON_BYTES}",
                job.id
            ),
            at,
        ));
    }
    Ok(())
}

fn job_order(jobs: &[JobDef]) -> Checked<Vec<usize>> {
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut order = Vec::with_capacity(jobs.len());
    while order.len() < jobs.len() {
        let before = order.len();
        for (i, job) in jobs.iter().enumerate() {
            let ready = job.needs.iter().all(|n| done.contains(n.as_str()));
            if ready && !done.contains(job.id.as_str()) {
                done.insert(&job.id);
                order.push(i);
            }
        }
        if order.len() == before {
            let cycle: Vec<&str> = jobs
                .iter()
                .map(|j| j.id.as_str())
                .filter(|id| !done.contains(id))
                .collect();
            return Err(DefinitionError::new(
                format!("job dependency cycle through: {}", cycle.join(", ")),
                "/jobs",
            ));
        }
    }
    Ok(order)
}

/// 자리마다 속한 job. 자리 id 는 정의 하나 안에서 겹치지 않는다.
fn slot_owners(jobs: &[JobDef]) -> Checked<BTreeMap<&str, usize>> {
    let mut owners = BTreeMap::new();
    for (i, job) in jobs.iter().enumerate() {
        for (j, slot) in job.slots.iter().enumerate() {
            let at = format!("/jobs/{i}/graph/tasks/{j}/id");
            check_id("task", &slot.id, MAX_SLOT_ID_LEN, "._-")
                .map_err(|m| DefinitionError::new(m, at.clone()))?;
            let message = match owners.insert(slot.id.as_str(), i) {
                None => continue,
                Some(owner) if owner == i => {
                    format!("task id {} appears more than once in the job", slot.id)
                }
                Some(_) => format!(
                    "task id {} is already used by another job of this workflow",
                    slot.id
                ),
            };
            return Err(DefinitionError::new(message, at));
        }
    }
    Ok(owners)
}
