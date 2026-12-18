//! workflow 실행 제출의 전체 검증. job 마다 그래프 검증([`TaskStore::plan_graph_in`])을 하고 job 층
//! 규칙(id, `needs`, 순환, `from_job`, `result`, 크기 상한)을 더한다. 검증은 저장소를 바꾸지 않는다.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};
use tasty_memory::{ListOpts, Scope};
use tasty_utils::id::WorkspaceId;

use super::super::binding::{JobDocTypes, schema_at, source_schema_of};
use super::super::contract::{self, FailureStage, TaskFailure};
use super::super::types::{TypeDefs, TypeSchema};
use super::super::workflow::run::{
    self, JOB_KEY_PREFIX, JobSpec, MAX_RESULT_NAMES, MAX_SKELETON_BYTES, RUN_KEY_PREFIX,
    RUN_RECORD_FORMAT, ResultSource, StartWhen, WorkflowSpec,
};
use super::super::{Task, TaskId};
use super::graph_submit::{GraphPlan, JobMember, MAX_GRAPH_TASKS, PlanScope, TaskGraphSpec};
use super::{GraphDurability, TaskStore};
use crate::{AgentError, Result};

/// 검증을 통과한 workflow 실행. 아직 아무것도 저장하지 않았다.
#[derive(Debug, Clone)]
pub struct WorkflowPlan {
    pub workspace_id: WorkspaceId,
    pub run_id: String,
    pub name: Option<String>,
    pub durability: GraphDurability,
    pub request_key: Option<String>,
    pub created_at: u64,
    /// 검증한 workflow 입력 값(기본값 적용). 입력 선언이 없으면 null 이다.
    pub inputs: Value,
    /// 제출 순서의 job.
    pub jobs: Vec<JobPlan>,
    /// 제출 응답에 싣는 경고(실패가 아니다).
    pub warnings: Vec<String>,
}

/// 검증을 통과한 job 하나.
#[derive(Debug, Clone)]
pub struct JobPlan {
    pub id: String,
    pub needs: Vec<String>,
    pub start_when: StartWhen,
    pub graph: GraphPlan,
    pub result: BTreeMap<String, ResultSource>,
}

impl WorkflowPlan {
    /// 모든 job 의 task.
    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.jobs.iter().flat_map(|j| j.graph.tasks.iter())
    }
}

pub(super) fn workflow_error(
    message: impl Into<String>,
    location: impl Into<String>,
) -> AgentError {
    AgentError::TypeContract(Box::new(TaskFailure {
        location: Some(location.into()),
        ..TaskFailure::new(FailureStage::Input, message)
    }))
}

/// 하위 검증 오류의 위치 앞에 job 위치를 붙인다.
fn under_job(e: AgentError, at: &str) -> AgentError {
    match e {
        AgentError::TypeContract(mut f) => {
            let inner = f.location.take().unwrap_or_default();
            f.location = Some(format!("{at}/graph{inner}"));
            AgentError::TypeContract(f)
        }
        other => other,
    }
}

impl TaskStore<'_> {
    /// workflow 제출 전체를 검증한다. 하나라도 실패하면 아무것도 쓰지 않는다.
    pub fn plan_workflow(
        &self,
        workspace_id: WorkspaceId,
        spec: WorkflowSpec,
        now_ms: u64,
    ) -> Result<WorkflowPlan> {
        self.plan_definition(workspace_id, spec, now_ms, false)
    }

    pub(super) fn plan_definition(
        &self,
        workspace_id: WorkspaceId,
        spec: WorkflowSpec,
        now_ms: u64,
        template: bool,
    ) -> Result<WorkflowPlan> {
        if spec.contract_version != contract::TASK_CONTRACT_V2 {
            return Err(workflow_error(
                format!(
                    "unsupported contract_version {} (supported: {})",
                    spec.contract_version,
                    contract::TASK_CONTRACT_V2
                ),
                "/contract_version",
            ));
        }
        if spec.jobs.is_empty() {
            return Err(workflow_error("a workflow needs at least one job", "/jobs"));
        }
        check_jobs(&spec.jobs)?;
        let total: usize = spec.jobs.iter().map(|j| j.graph.tasks.len()).sum();
        if total > MAX_GRAPH_TASKS {
            return Err(workflow_error(
                format!(
                    "a workflow holds at most {MAX_GRAPH_TASKS} tasks across its jobs, got {total}"
                ),
                "/jobs",
            ));
        }
        let order = run::job_order(&spec.jobs).map_err(|cycle| {
            workflow_error(
                format!("job dependency cycle through: {}", cycle.join(", ")),
                "/jobs",
            )
        })?;
        let run_id = self.unused_run_id(workspace_id, now_ms)?;
        let mut spec = spec;
        run::scope_task_ids(&run_id, &mut spec.jobs);
        for j in &spec.jobs {
            crate::component_key(JOB_KEY_PREFIX, "job record", &format!("{run_id}.{}", j.id))?;
        }

        let (inputs_type, inputs) = workflow_inputs(&spec, template)?;
        let existing = self.list(workspace_id)?;
        let mut taken: HashSet<TaskId> = HashSet::new();
        let mut doc_types = JobDocTypes::new();
        let mut planned: Vec<Option<JobPlan>> = vec![None; spec.jobs.len()];
        let mut warnings = Vec::new();
        for i in order {
            let job = &spec.jobs[i];
            let at = format!("/jobs/{i}");
            let needed = run::needed_doc_types(&doc_types, &job.needs);
            let mut graph_spec = TaskGraphSpec {
                contract_version: spec.contract_version,
                types: spec.types.clone(),
                tasks: job.graph.tasks.clone(),
                durability: spec.durability,
                created_by_surface: spec.created_by_surface,
            };
            self.prepare_calls(workspace_id, now_ms, &mut graph_spec, &at)?;
            let scope = PlanScope {
                existing: &existing,
                taken: &taken,
                member: Some(JobMember {
                    run_id: &run_id,
                    job_id: &job.id,
                    jobs: &needed,
                    inputs: &inputs_type,
                }),
            };
            let graph = self
                .plan_graph_in(workspace_id, graph_spec, now_ms, &scope)
                .map_err(|e| under_job(e, &at))?;
            super::workflow_call::check_repeat_conditions(&graph.tasks, &at)?;
            let outputs = result_types(&graph.tasks, &job.result, &at)?;
            doc_types.insert(job.id.clone(), run::result_doc_type(outputs));
            for t in &graph.tasks {
                let n = run::job_inputs(t);
                if n > 1 {
                    warnings.push(format!(
                        "task {}: its input combines {n} job result documents and may reach \
                         {n} x 256 KiB; inputs over the value limit fail at the input stage",
                        t.id
                    ));
                }
            }
            taken.extend(graph.tasks.iter().map(|t| t.id.clone()));
            planned[i] = Some(JobPlan {
                id: job.id.clone(),
                needs: job.needs.clone(),
                start_when: job.start_when,
                graph,
                result: job.result.clone(),
            });
        }
        let plan = WorkflowPlan {
            workspace_id,
            run_id,
            name: spec.name,
            durability: spec.durability,
            request_key: spec.request_key,
            created_at: now_ms,
            inputs,
            jobs: planned.into_iter().flatten().collect(),
            warnings,
        };
        // 머리는 이름과 job 요약만 싣는다. 넣을 값이 정해졌으므로 여기서 크기를 잰다.
        let head = json!({
            "record_format": RUN_RECORD_FORMAT,
            "run_id": plan.run_id,
            "name": plan.name,
            "created_at": plan.created_at,
            "durability": plan.durability,
            "request_key": plan.request_key,
            "inputs": plan.inputs,
            "state": "open",
            "finished_at": u64::MAX,
            "jobs": plan.jobs.iter().map(|j| json!({
                "id": j.id, "needs": j.needs, "start_when": j.start_when,
                "graph_id": j.graph.graph_id, "result": j.result,
            })).collect::<Vec<_>>(),
        });
        let head_bytes = serde_json::to_vec(&head)
            .map(|b| b.len())
            .unwrap_or(usize::MAX);
        let limit = self.mem.config().entry_max_bytes as usize;
        if head_bytes > limit {
            return Err(workflow_error(
                format!(
                    "the workflow run record would be {head_bytes} bytes, over the memory entry \
                     limit {limit}; shorten the name or split the workflow"
                ),
                "/jobs",
            ));
        }
        Ok(plan)
    }

    /// 이 workspace 에 아직 없는 실행 id. `w-<ms>-<순번>`.
    fn unused_run_id(&self, workspace_id: WorkspaceId, now_ms: u64) -> Result<String> {
        let heads = self.mem.list(
            &Scope::Workspace(workspace_id),
            &ListOpts {
                prefix: Some(RUN_KEY_PREFIX.to_string()),
                ..Default::default()
            },
        )?;
        loop {
            let id = format!(
                "w-{now_ms}-{:06}",
                self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            );
            let key = format!("{RUN_KEY_PREFIX}{id}");
            if !heads.iter().any(|h| h.key == key) {
                return Ok(id);
            }
        }
    }
}

/// workflow 입력의 타입(object)과 이 실행의 값. 값은 선언한 타입으로 검증하고 기본값을 채운다.
/// 선언이 없으면 값도 받지 않는다.
fn workflow_inputs(spec: &WorkflowSpec, template: bool) -> Result<(TypeSchema, Value)> {
    let defs = TypeDefs::new(spec.types.clone());
    let schema = TypeSchema::from_json(&json!({"type": "object", "fields": spec.inputs}))
        .and_then(|s| defs.check_schema_at(&s, "").map(|()| s))
        .map_err(|e| workflow_error(format!("inputs: {e}"), format!("/inputs{}", e.path)))?;
    if template {
        return Ok((schema, Value::Null));
    }
    let given = spec.input_values.clone().unwrap_or_else(|| json!({}));
    if spec.inputs.is_empty() {
        return match given.as_object() {
            Some(m) if m.is_empty() => Ok((schema, Value::Null)),
            _ => Err(workflow_error(
                "the workflow declares no inputs but input values were given",
                "/inputs",
            )),
        };
    }
    let value = defs
        .validate(&schema, &given)
        .map_err(|e| workflow_error(format!("input values: {e}"), format!("/inputs{}", e.path)))?;
    Ok((schema, value))
}

/// job 층 규칙: id 형식·중복, `needs` 존재·중복·자기 참조, `result` 이름 수·형식, 골격 크기.
fn check_jobs(jobs: &[JobSpec]) -> Result<()> {
    for (i, j) in jobs.iter().enumerate() {
        let at = format!("/jobs/{i}");
        run::check_job_id(&j.id).map_err(|m| workflow_error(m, format!("{at}/id")))?;
        if jobs[..i].iter().any(|p| p.id == j.id) {
            return Err(workflow_error(
                format!("job id {} appears more than once", j.id),
                format!("{at}/id"),
            ));
        }
        if j.graph.tasks.is_empty() {
            return Err(workflow_error(
                format!("job {} needs at least one task", j.id),
                format!("{at}/graph/tasks"),
            ));
        }
        for (k, n) in j.needs.iter().enumerate() {
            let loc = format!("{at}/needs/{k}");
            if n == &j.id {
                return Err(workflow_error(
                    format!("job {} cannot need itself", j.id),
                    loc,
                ));
            }
            if !jobs.iter().any(|o| &o.id == n) {
                return Err(workflow_error(
                    format!("job {}: needs unknown job {n}", j.id),
                    loc,
                ));
            }
            if j.needs[..k].contains(n) {
                return Err(workflow_error(
                    format!("job {}: needs lists {n} more than once", j.id),
                    loc,
                ));
            }
        }
        if j.result.len() > MAX_RESULT_NAMES {
            return Err(workflow_error(
                format!(
                    "job {}: result declares {} names; at most {MAX_RESULT_NAMES}",
                    j.id,
                    j.result.len()
                ),
                format!("{at}/result"),
            ));
        }
        for name in j.result.keys() {
            run::check_result_name(name)
                .map_err(|m| workflow_error(m, format!("{at}/result/{name}")))?;
        }
        let skeleton = run::skeleton_bytes(j.result.keys());
        if skeleton > MAX_SKELETON_BYTES {
            return Err(workflow_error(
                format!(
                    "job {}: an empty result document would take {skeleton} bytes; \
                     at most {MAX_SKELETON_BYTES}",
                    j.id
                ),
                format!("{at}/result"),
            ));
        }
    }
    Ok(())
}

/// `result` 의 이름별 타입. source 는 같은 job 의 task 여야 하고 pointer 는 그 출력 타입 안이어야 한다.
pub(super) fn result_types(
    tasks: &[Task],
    result: &BTreeMap<String, ResultSource>,
    at: &str,
) -> Result<BTreeMap<String, super::super::types::TypeSchema>> {
    let mut out = BTreeMap::new();
    for (name, source) in result {
        let loc = format!("{at}/result/{name}");
        let Some(task) = tasks.iter().find(|t| t.id == source.from_task) else {
            return Err(workflow_error(
                format!(
                    "result {name}: task {} is not in this job",
                    source.from_task
                ),
                format!("{loc}/from_task"),
            ));
        };
        let (defs, schema) = source_schema_of(task, source.read)
            .map_err(|m| workflow_error(format!("result {name}: {m}"), format!("{loc}/read")))?;
        let (sub, _) = schema_at(&defs, &schema, &source.pointer).map_err(|e| {
            workflow_error(
                format!(
                    "result {name}: value of task {} at '{}': {e}",
                    source.from_task, source.pointer
                ),
                format!("{loc}/pointer"),
            )
        })?;
        out.insert(name.clone(), sub);
    }
    Ok(out)
}
