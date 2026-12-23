//! 자리가 둘 이상인 묶음([`crate::Bundle`])을 다른 머신의 실행 하나로 맡길 정의를 만든다.
//!
//! 안의 자리는 연결까지 그대로 옮기고, 밖의 자리는 결과만 받는 자리([`crate::Given`])로 둔다. 실행 입력과 앞 job 의
//! 결과 문서는 맡길 때 모두 정해져 있으므로 맡길 정의의 실행 입력이 된다. 그 이름에는 자리 id 에 쓸 수 없는 `:` 이
//! 들어가 끝난 모양의 이름과 겹치지 않는다.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tasty_contract::types::{FieldSchema, TypeDefs};

use crate::binding::{InputBinding, InputSource, SourceRead};
use crate::definition::{CONTRACT_VERSION, OnFailure};
use crate::element::source_from_value;
use crate::error::{Error, Result};
use crate::given::{Given, Outcome};
use crate::graph::{JobGraph, Judge, Readiness};
use crate::network::split;
use crate::plan::{Job, Slot, Template, Work, contract_of, job_document, run_input_schema};
use crate::ports::{BundleRequest, BundleTask, ElementFrom, TaskRuns};
use crate::record::{BundleRecord, JobRecord, RunView, SlotRecord, SlotState};
use crate::slot_types::{fields_of, inlined, object, required};

/// 한 머신에 함께 맡길 자리들. 제출 때 정하고 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundlePlan {
    /// 정의에 적힌 순서다. 첫 자리의 id 로 묶음을 가리킨다.
    pub slots: Vec<String>,
    /// 끝난 모양을 알려 줄 밖의 자리.
    pub outside: BTreeSet<String>,
    /// 맡길 정의의 실행 입력 선언.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub inputs: Map<String, Value>,
}

impl BundlePlan {
    pub fn id(&self) -> &str {
        self.slots.first().map_or("", String::as_str)
    }

    pub(crate) fn has(&self, slot_id: &str) -> bool {
        self.slots.iter().any(|s| s == slot_id)
    }
}

fn input_name(name: &str) -> String {
    format!("input:{name}")
}

fn job_name(job: &str) -> String {
    format!("job:{job}")
}

fn element_name(slot: &str, field: &str) -> String {
    format!("element:{slot}.{field}")
}

/// 정의에서 자리가 둘 이상인 묶음. 혼자인 자리는 자리 하나짜리 요청으로 맡긴다.
/// `inputs` 는 실행 입력의 값이다.
pub(crate) fn plans(
    template: &Template,
    inputs: &Value,
    tasks: &dyn TaskRuns,
) -> Result<Vec<BundlePlan>> {
    let mut out = Vec::new();
    for job in &template.jobs {
        // 자리 하나로는 묶이지 않으므로 task 의 내용을 읽지 않는다.
        if job.slots.len() < 2 {
            continue;
        }
        for bundle in split(job, inputs, tasks)?
            .into_iter()
            .filter(|b| b.slots.len() > 1)
        {
            let declared = declared(template, job, &bundle.slots, tasks)?;
            out.push(BundlePlan {
                slots: bundle.slots,
                outside: bundle.outside,
                inputs: declared,
            });
        }
    }
    Ok(out)
}

/// 안의 자리가 읽는 실행 입력과 앞 job 의 결과 문서의 타입.
fn declared(
    template: &Template,
    job: &Job,
    inside: &[String],
    tasks: &dyn TaskRuns,
) -> Result<Map<String, Value>> {
    let unreadable = |e: &dyn std::fmt::Display| Error::Unreadable(e.to_string());
    let defs = TypeDefs::new(template.types.clone());
    let schema = run_input_schema(&defs, &template.inputs)?;
    let mut fields = BTreeMap::new();
    let slots = job.slots.iter().filter(|s| inside.contains(&s.id));
    for binding in slots.flat_map(|s| s.bindings.values()) {
        match binding {
            InputBinding::FromInput { source, .. } => {
                let name = &source.from_input;
                let Some(field) = fields_of(&defs, &schema).and_then(|f| f.get(name)) else {
                    continue;
                };
                let field = FieldSchema {
                    schema: inlined(&defs, &field.schema).map_err(|e| unreadable(&e))?,
                    optional: field.optional,
                    default: field.default.clone(),
                };
                fields.insert(input_name(name), field);
            }
            InputBinding::FromJob { source, .. } => {
                let from = template.jobs.iter().find(|j| j.id == source.from_job);
                if let Some(from) = from {
                    let doc = job_document(from, tasks, "")?;
                    fields.insert(job_name(&source.from_job), required(doc));
                }
            }
            _ => {}
        }
    }
    let mut schema = serde_json::to_value(object(fields)).map_err(|e| unreadable(&e))?;
    Ok(match schema["fields"].take() {
        Value::Object(fields) => fields,
        _ => Map::new(),
    })
}

/// 묶음 밖에서 출력을 읽는 자리. 밖의 자리의 입력과 job 의 결과가 읽는다.
fn read_outside<'j>(job: &'j Job, plan: &BundlePlan) -> BTreeSet<&'j str> {
    let mut out = BTreeSet::new();
    for binding in job
        .slots
        .iter()
        .filter(|slot| !plan.has(&slot.id))
        .flat_map(|slot| slot.bindings.values())
    {
        let sources = binding.sources().iter();
        let outputs = sources.filter(|s| s.read == SourceRead::Output);
        out.extend(outputs.map(|s| s.from_task.as_str()));
        if let InputBinding::RecordsOf { slots } = binding {
            out.extend(slots.iter().map(String::as_str));
        }
    }
    let results = job.result.values();
    let outputs = results.filter(|s| s.read == SourceRead::Output);
    out.extend(outputs.map(|s| s.from_task.as_str()));
    out
}

/// 밖의 자리가 맡긴 정의 안에서 고를 수 있는 자리.
fn selects(slot: &Slot, plan: &BundlePlan) -> Vec<String> {
    let kept = |id: &String| plan.has(id) || plan.outside.contains(id);
    slot.selects().into_iter().filter(kept).collect()
}

/// 이미 끝난 밖의 자리 가운데 `known` 에 없는 것의 끝난 모양. 전하던 모양을 남겨 두었으면 그것이다.
pub(crate) fn outcomes(
    view: &RunView,
    plan: &BundlePlan,
    rec: &BundleRecord,
    known: &BTreeSet<String>,
) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for id in plan.outside.iter().filter(|id| !known.contains(*id)) {
        let Some(slot) = view.slot(id) else {
            continue;
        };
        let now = || view.slots.get(id).and_then(Outcome::of);
        let Some(mut outcome) = rec.kept.get(id).cloned().or_else(now) else {
            continue;
        };
        // 안의 자리와 상관없는 경로다. 맡은 쪽은 고를 자리가 없는 경로를 받지 않는다.
        if selects(slot, plan).is_empty() {
            outcome.route = None;
        }
        out.insert(id.clone(), crate::record::encode(&outcome)?);
    }
    Ok(out)
}

/// 맡길 정의에 옮겨 적을, 실행이 지금까지 아는 것.
struct Known<'a> {
    inputs: &'a Value,
    jobs: &'a BTreeMap<String, JobRecord>,
    slots: &'a BTreeMap<String, SlotRecord>,
}

/// 저장된 기록으로 맡길 요청을 만든다. 맡기기 전에 끝난 안의 자리는 끝난 모양을 함께 보낸다.
pub(crate) fn request(
    view: &RunView,
    plan: &BundlePlan,
    rec: &BundleRecord,
    key: &str,
    tasks: &dyn TaskRuns,
) -> Result<BundleRequest> {
    let missing = || Error::Unreadable(format!("no job holds task {}", plan.id()));
    let (j, _) = view.locate(plan.id()).ok_or_else(missing)?;
    let mut inputs = outcomes(view, plan, rec, &BTreeSet::new())?;
    for id in &rec.ended {
        if let Some(outcome) = view.slots.get(id).and_then(Outcome::of) {
            inputs.insert(id.clone(), crate::record::encode(&outcome)?);
        }
    }
    let known = Known {
        inputs: &view.run.inputs,
        jobs: &view.jobs,
        slots: &view.slots,
    };
    let mut request = written(&view.run.jobs[j], plan, &known, inputs, tasks)?;
    request.key = key.to_string();
    request.again = rec.round > 0;
    for (id, task) in &mut request.tasks {
        task.ended = rec.ended.contains(id);
    }
    Ok(request)
}

/// 제출한 쪽이 쥔 요소를 받는 안의 자리와 그 입력 필드. 그런 요소는 묶음을 다시 맡길 때 받을 수 없다.
pub(crate) fn takes_held(view: &RunView, plan: &BundlePlan) -> Option<(String, String)> {
    let held = |binding: &InputBinding| {
        let InputBinding::FromInput { source, .. } = binding else {
            return false;
        };
        let declared = plan.inputs.get(&input_name(&source.from_input));
        let value = view.run.inputs.get(&source.from_input);
        declared.is_some_and(|d| d["type"] == "pool_element")
            && value
                .and_then(|v| source_from_value(v).ok())
                .is_some_and(|from| matches!(from, ElementFrom::Held { .. }))
    };
    plan.slots.iter().find_map(|id| {
        let mut fields = view.slot(id)?.bindings.iter();
        let (field, _) = fields.find(|(_, binding)| held(binding))?;
        Some((id.clone(), field.clone()))
    })
}

/// 제출할 때 아는 것만으로 적은, 묶음 하나를 맡길 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// 안의 자리마다의, 정의 안의 위치. 정의에 적힌 순서다.
    pub locations: Vec<String>,
    pub request: BundleRequest,
}

/// 정의와 하위 정의의, 자리가 둘 이상인 묶음마다의 요청. 입력의 값은 싣지 않는다. `inputs` 는 묶음을 나누는 데만
/// 쓴다. 이 머신에서만 도는 정의면 없다.
pub(crate) fn planned(
    template: &Template,
    inputs: &Value,
    tasks: &dyn TaskRuns,
) -> Result<Vec<Planned>> {
    let mut out = Vec::new();
    if template.local {
        return Ok(out);
    }
    let plans = plans(template, inputs, tasks)?;
    for (i, job) in template.jobs.iter().enumerate() {
        let pending = |slot: &Slot| (slot.id.clone(), SlotRecord::pending("", &slot.id));
        let slots = job.slots.iter().map(pending).collect();
        let known = Known {
            inputs: &Value::Null,
            jobs: &BTreeMap::new(),
            slots: &slots,
        };
        let at = |j: usize| format!("/jobs/{i}/graph/tasks/{j}");
        for (j, slot) in job.slots.iter().enumerate() {
            if let Some(plan) = plans.iter().find(|plan| plan.id() == slot.id) {
                let inside = job.slots.iter().enumerate();
                let inside = inside.filter(|(_, slot)| plan.has(&slot.id));
                out.push(Planned {
                    locations: inside.map(|(j, _)| at(j)).collect(),
                    request: written(job, plan, &known, Map::new(), tasks)?,
                });
            }
            if let Work::Call(call) = &slot.work {
                let within = |inner: &String| format!("{}/call/definition{inner}", at(j));
                let inner = planned(&call.template, &Value::Null, tasks)?.into_iter();
                out.extend(inner.map(|p| Planned {
                    locations: p.locations.iter().map(within).collect(),
                    ..p
                }));
            }
        }
    }
    Ok(out)
}

/// 묶음을 맡길 정의와 자리마다의 task 를 적는다. `inputs` 는 함께 보낼 끝난 모양이고, 여기에 실행 입력을 더한다.
fn written(
    job: &Job,
    plan: &BundlePlan,
    known: &Known<'_>,
    mut inputs: Map<String, Value>,
    tasks: &dyn TaskRuns,
) -> Result<BundleRequest> {
    let mut declared = plan.inputs.clone();
    let mut request = BundleRequest {
        key: String::new(),
        definition: Value::Null,
        tasks: BTreeMap::new(),
        inputs: Value::Null,
        elements: BTreeMap::new(),
        again: false,
    };
    let opens = opens(known.slots, job, plan);
    let read = read_outside(job, plan);
    let mut slots = Vec::new();
    for slot in &job.slots {
        if plan.has(&slot.id) {
            let (mut written, mut task) = inside(
                known,
                slot,
                &mut declared,
                &mut inputs,
                &mut request.elements,
            )?;
            task.opens = opens.contains(&slot.id);
            if read.contains(slot.id.as_str()) {
                written["read_outside"] = json!(true);
            }
            request.tasks.insert(slot.id.clone(), task);
            slots.push(written);
        } else if plan.outside.contains(&slot.id) {
            slots.push(outside(slot, plan, tasks)?);
        }
    }
    request.definition = json!({
        "contract_version": CONTRACT_VERSION,
        "inputs": declared,
        "jobs": [{"id": job.id, "graph": {"tasks": slots}}],
    });
    request.inputs = Value::Object(inputs);
    Ok(request)
}

/// 맡기자마자 열리는 자리.
fn opens(slots: &BTreeMap<String, SlotRecord>, job: &Job, plan: &BundlePlan) -> BTreeSet<String> {
    let graph = JobGraph::new(job.slots.iter());
    let judge = Judge {
        graph: &graph,
        slots,
    };
    let waits = |id: &String| {
        slots
            .get(id)
            .is_some_and(|r| !r.state.is_terminal() && r.state != SlotState::Unknown)
    };
    let open = |id: &&String| waits(id) && judge.readiness(id) == Some(Readiness::Open);
    plan.slots.iter().filter(open).cloned().collect()
}

fn inside(
    known: &Known<'_>,
    slot: &Slot,
    declared: &mut Map<String, Value>,
    inputs: &mut Map<String, Value>,
    elements: &mut BTreeMap<String, ElementFrom>,
) -> Result<(Value, BundleTask)> {
    let Work::Task(task) = &slot.work else {
        return Err(Error::Unreadable(format!("task {} names no task", slot.id)));
    };
    let mut asked = BundleTask {
        task: task.clone(),
        values: BTreeSet::new(),
        pools: BTreeSet::new(),
        sessions: BTreeSet::new(),
        opens: false,
        ended: false,
    };
    let mut bindings = slot.bindings.clone();
    for (field, binding) in &mut bindings {
        let sources = binding.sources().iter();
        let sessions = sources.filter(|s| s.read == SourceRead::Session);
        asked.sessions.extend(sessions.map(|s| s.from_task.clone()));
        match binding {
            InputBinding::Take { pool, .. } => {
                asked.pools.insert(pool.clone());
            }
            InputBinding::FromInput { source, .. } => {
                let name = input_name(&source.from_input);
                let value = known.inputs.get(&source.from_input);
                let element = declared
                    .get(&name)
                    .is_some_and(|d| d["type"] == "pool_element");
                let from = value
                    .filter(|_| element)
                    .and_then(|v| source_from_value(v).ok());
                if let Some(ElementFrom::Take { pool, .. }) = &from {
                    asked.pools.insert(pool.clone());
                }
                if let Some(held @ ElementFrom::Held { .. }) = from {
                    // 제출한 머신이 쥔 요소라 맡은 머신에는 그 내용만 값으로 간다.
                    declared.remove(&name);
                    let name = element_name(&slot.id, field);
                    declared.insert(name.clone(), json!({"type": "json"}));
                    elements.insert(name.clone(), held);
                    asked.values.insert(field.clone());
                    source.from_input = name;
                    continue;
                }
                if let Some(value) = value {
                    inputs.insert(name.clone(), value.clone());
                }
                source.from_input = name;
            }
            InputBinding::FromJob { source, convert } => {
                let name = job_name(&source.from_job);
                let result = known
                    .jobs
                    .get(&source.from_job)
                    .and_then(|j| j.result.clone());
                if let Some(result) = result {
                    inputs.insert(name.clone(), result);
                }
                *binding = InputBinding::FromInput {
                    source: InputSource {
                        from_input: name,
                        pointer: std::mem::take(&mut source.pointer),
                    },
                    convert: *convert,
                };
            }
            _ => {}
        }
    }
    let mut out = json!({
        "id": slot.id,
        "task": task.task_id,
        "depends_on": slot.depends_on,
        "on_failure": slot.on_failure,
        "bindings": bindings,
    });
    if let Some(transitions) = &slot.transitions {
        out["transitions"] = crate::record::encode(transitions)?;
    }
    Ok((out, asked))
}

fn outside(slot: &Slot, plan: &BundlePlan, tasks: &dyn TaskRuns) -> Result<Value> {
    let contract = contract_of(&slot.work, tasks)?;
    let output = inlined(&contract.types, &contract.output)
        .map_err(|e| Error::Unreadable(format!("task {}: output: {e}", slot.id)))?;
    let given = Given {
        output,
        selects: selects(slot, plan),
    };
    let mut out = json!({"id": slot.id, "given": given});
    if let OnFailure::Fallback { task } = &slot.on_failure
        && (plan.has(task) || plan.outside.contains(task))
    {
        out["on_failure"] = crate::record::encode(&slot.on_failure)?;
    }
    Ok(out)
}
