//! 저장되는 workflow 실행의 정의 형식과 job 층 규칙.
//!
//! 실행은 job 여럿이고 job 하나는 제출 그래프 하나다. job 은 `needs` 로 같은 실행의 다른 job 을
//! 기다리고 `start_when` 으로 시작 조건을 선언한다. 엔진은 앞 job 의 결과 문서를 넘기고 시작 조건만
//! 판정한다. 실패를 어떻게 다룰지는 뒤 job 의 task 가 정한다. 설계는 docs/dev-guide/agent-runner.md
//! "workflow 실행" 절.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::binding::{InputBinding, JobDocTypes, SourceRead};
use super::super::store::{GraphDurability, GraphTaskSpec};
use super::super::types::{FieldSchema, TypeKind, TypeSchema};
use super::super::{OnFailure, Task, TaskCommand, TaskId, referenced_task_ids};

/// 실행 머리 레코드의 memory 키 접두사. 키는 `<접두사><실행 id>`.
pub const RUN_KEY_PREFIX: &str = "tasty.agent.workflow_run.";
/// job 레코드의 memory 키 접두사. 키는 `<접두사><실행 id>.<job id>`.
pub const JOB_KEY_PREFIX: &str = "tasty.agent.workflow_job.";
/// 실행 머리 레코드의 형식 표지.
pub const RUN_RECORD_FORMAT: &str = "tasty.workflow_run/v1";
/// job 레코드의 형식 표지.
pub const JOB_RECORD_FORMAT: &str = "tasty.workflow_job/v1";

/// 실행에 속한 task 의 metadata 키. 엔진만 쓴다.
pub const META_RUN: &str = "workflow_run";
/// 실행에 속한 task 의 job id metadata 키. 엔진만 쓴다.
pub const META_JOB: &str = "workflow_job";

/// job id 의 길이 상한.
pub const MAX_JOB_ID_LEN: usize = 64;
/// job 하나의 `result` 이름 수 상한.
pub const MAX_RESULT_NAMES: usize = 64;
/// `result` 이름의 길이 상한.
pub const MAX_RESULT_NAME_LEN: usize = 64;
/// 모든 출력을 비운 결과 문서(골격)의 크기 상한.
pub const MAX_SKELETON_BYTES: usize = 64 * 1024;

/// 제출 본문. 모든 job 의 task 는 같은 `types` 를 쓴다.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowSpec {
    pub contract_version: u32,
    #[serde(default)]
    pub name: Option<String>,
    /// 정의의 버전. 저장한 정의를 구분하는 이름표이고 실행에는 쓰지 않는다.
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub types: BTreeMap<String, TypeSchema>,
    /// 실행할 때 값을 받는 입력. 이름 → object 필드 선언(`type`·`optional`·`default`). task 는
    /// `from_input` binding 으로 읽는다.
    #[serde(default)]
    pub inputs: serde_json::Map<String, Value>,
    pub jobs: Vec<JobSpec>,
    #[serde(default)]
    pub durability: GraphDurability,
    /// 이 실행에 준 입력 값(이름 → 값). 본문으로는 받지 않고 호스트가 제출 요청의 `inputs` 로 채운다.
    #[serde(skip)]
    pub input_values: Option<Value>,
    /// 제출한 surface. 본문으로는 받지 않고 호스트가 채운다.
    #[serde(skip)]
    pub created_by_surface: Option<u32>,
    /// 제출 요청의 멱등 키. 본문으로는 받지 않고 호스트가 채운다. 실행 머리에 남아 응답을 잃은
    /// 호출자가 실행을 찾는 데 쓴다.
    #[serde(skip)]
    pub request_key: Option<String>,
}

/// job 정의 하나.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSpec {
    pub id: String,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub start_when: StartWhen,
    pub graph: JobGraphSpec,
    #[serde(default)]
    pub result: BTreeMap<String, ResultSource>,
}

/// job 의 그래프. task 형식은 `task-graph-submit` 과 같다.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobGraphSpec {
    pub tasks: Vec<GraphTaskSpec>,
}

/// 뒤 job 의 시작 조건. `needs` 가 모두 종결된 뒤에만 판정한다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartWhen {
    /// `needs` 가 모두 succeeded 일 때만 연다. 아니면 job 을 `not_started` 로 끝낸다.
    #[default]
    AllSucceeded,
    /// `needs` 가 모두 종결되면 결과와 관계없이 연다.
    AllFinished,
}

/// job 결과 문서의 출력 하나를 채울 source task 의 값 위치. `read` 가 `session` 이면 그 agent
/// task 가 쓴 세션을 싣는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultSource {
    pub from_task: TaskId,
    #[serde(default, skip_serializing_if = "SourceRead::is_output")]
    pub read: SourceRead,
    #[serde(default)]
    pub pointer: String,
}

/// job 상태. 종결은 `succeeded`·`failed`·`cancelled`·`not_started` 다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// `needs` 를 기다린다. 그래프는 아직 활성화되지 않았다.
    Pending,
    /// 그래프가 활성화됐다.
    Active,
    Succeeded,
    Failed,
    Cancelled,
    /// 시작 조건이 거짓으로 정해져 그래프를 열지 않았다.
    NotStarted,
}

impl JobState {
    pub fn name(self) -> &'static str {
        match self {
            JobState::Pending => "pending",
            JobState::Active => "active",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
            JobState::NotStarted => "not_started",
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, JobState::Pending | JobState::Active)
    }
}

/// 결과 문서의 `output_missing` 이유.
pub const MISSING_REASONS: [&str; 5] = [
    "not_succeeded",
    "no_session",
    "absent",
    "job_not_started",
    "too_large",
];

/// 결과 문서의 `state` 값. job 의 종결 상태다.
pub const DOC_STATES: [&str; 4] = ["succeeded", "failed", "cancelled", "not_started"];

/// metadata 에 예약 키가 있으면 그 키.
pub fn reserved_key_in(metadata: &Value) -> Option<&'static str> {
    [META_RUN, META_JOB]
        .into_iter()
        .find(|k| metadata.get(k).is_some())
}

/// 예약 키 거절 문구.
pub fn reserved_key_message(key: &str) -> String {
    format!(
        "metadata.{key} is reserved: the workflow engine sets it on tasks of a workflow run; \
         submit the tasks with workflow-submit instead"
    )
}

/// task 가 속한 실행 id. 실행 밖 task 면 없다.
pub fn run_of(task: &Task) -> Option<&str> {
    task.metadata.get(META_RUN).and_then(|v| v.as_str())
}

/// task 가 속한 job id. 실행 밖 task 면 없다.
pub fn job_of(task: &Task) -> Option<&str> {
    task.metadata.get(META_JOB).and_then(|v| v.as_str())
}

/// 두 task 의 실행·job 소속이 같은가(둘 다 실행 밖이면 같다).
pub fn same_membership(a: &Task, b: &Task) -> bool {
    (run_of(a), job_of(a)) == (run_of(b), job_of(b))
}

/// `on_failure.inline` 정의(중첩 포함)의 metadata 에 든 예약 키와 그 위치(`/on_failure/...`).
/// inline 정의는 실패 때 task 가 되므로 생성 때 같은 규칙으로 거절한다.
pub fn reserved_inline_key(on_failure: &OnFailure) -> Option<(&'static str, String)> {
    let mut at = String::from("/on_failure");
    let mut cur = on_failure;
    while let OnFailure::Fallback {
        inline: Some(spec), ..
    } = cur
    {
        at.push_str("/inline");
        if let Some(key) = reserved_key_in(&spec.metadata) {
            return Some((key, format!("{at}/metadata/{key}")));
        }
        at.push_str("/on_failure");
        cur = &spec.on_failure;
    }
    None
}

/// `on_failure.inline` 정의(중첩 포함)가 가리키는 task id. 실패 때 만들어질 task 의 참조다.
/// `depends_on_override` 가 없으면 main 의 `depends_on` 을 물려받으므로 따로 세지 않는다.
pub fn inline_referenced_task_ids(on_failure: &OnFailure) -> Vec<TaskId> {
    let mut out = Vec::new();
    let mut cur = on_failure;
    while let OnFailure::Fallback {
        inline: Some(spec), ..
    } = cur
    {
        out.extend(spec.depends_on_override.iter().flatten().cloned());
        if let TaskCommand::Reduce { inputs, .. } = &spec.command {
            out.extend(inputs.iter().cloned());
        }
        if let OnFailure::Fallback { task: Some(fb), .. } = &spec.on_failure {
            out.push(fb.clone());
        }
        cur = &spec.on_failure;
    }
    out
}

/// task 의 참조가 실행 경계를 넘으면 거절 문구. `existing` 은 저장된 task 다. inline fallback 정의의
/// 참조도 본다. 실행 밖 task 는 실행에 속한 task 를, 실행에 속한 task 는 다른 job 이나 실행 밖 task 를
/// 가리키지 못한다.
pub fn reject_run_references(task: &Task, existing: &[Task]) -> Result<(), String> {
    let own = run_of(task).map(|run| (run, job_of(task)));
    let mut ids = referenced_task_ids(task);
    ids.extend(inline_referenced_task_ids(&task.on_failure));
    for id in ids {
        let Some(target) = existing.iter().find(|t| t.id == id) else {
            continue;
        };
        let theirs = run_of(target).map(|run| (run, job_of(target)));
        if theirs == own {
            continue;
        }
        return Err(match (own, theirs) {
            (None, Some((run, _))) => format!(
                "task {}: task {id} belongs to workflow run {run}; tasks outside the run cannot \
                 reference it",
                task.id
            ),
            (Some((_, job)), _) => format!(
                "task {}: task {id} is outside job {}; a job reads other jobs only through from_job",
                task.id,
                job.unwrap_or("-")
            ),
            (None, None) => continue,
        });
    }
    Ok(())
}

/// job id 규칙: `[a-z0-9_-]`, 1~64자. `.` 은 저장 키에서 실행 id 와 job id 의 경계라 받지 않는다.
pub fn check_job_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_JOB_ID_LEN {
        return Err(format!(
            "job id {id:?} must be 1..={MAX_JOB_ID_LEN} characters"
        ));
    }
    if let Some(c) = id
        .chars()
        .find(|c| !matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
    {
        return Err(format!(
            "job id {id:?} has {c:?}; allowed: lowercase letters, digits, '_' and '-'"
        ));
    }
    Ok(())
}

/// `result` 이름 규칙: `[a-z0-9_]`, 1~64자.
pub fn check_result_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > MAX_RESULT_NAME_LEN
        || !name
            .chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
    {
        return Err(format!(
            "result name {name:?} must be 1..={MAX_RESULT_NAME_LEN} of lowercase letters, digits and '_'"
        ));
    }
    Ok(())
}

/// job 들을 `needs` 순서로 놓는다. 순환이 있으면 그 순환에 든 job id.
pub fn job_order(jobs: &[JobSpec]) -> Result<Vec<usize>, Vec<String>> {
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut order = Vec::with_capacity(jobs.len());
    while order.len() < jobs.len() {
        let before = order.len();
        for (i, j) in jobs.iter().enumerate() {
            if done.contains(j.id.as_str()) {
                continue;
            }
            if j.needs.iter().all(|n| done.contains(n.as_str())) {
                done.insert(j.id.as_str());
                order.push(i);
            }
        }
        if order.len() == before {
            return Err(jobs
                .iter()
                .filter(|j| !done.contains(j.id.as_str()))
                .map(|j| j.id.clone())
                .collect());
        }
    }
    Ok(order)
}

/// job 결과 문서의 타입. `outputs` 의 각 값은 source 타입의 nullable 이다.
pub fn result_doc_type(outputs: BTreeMap<String, TypeSchema>) -> TypeSchema {
    let required = |schema| FieldSchema {
        schema,
        optional: false,
        default: None,
    };
    let enumerated = |values: &[&str]| {
        TypeSchema::new(TypeKind::Enum {
            values: values.iter().map(|v| v.to_string()).collect(),
        })
    };
    let outputs = outputs
        .into_iter()
        .map(|(name, mut schema)| {
            schema.nullable = true;
            (name, required(schema))
        })
        .collect();
    let missing = TypeSchema::new(TypeKind::Object {
        fields: BTreeMap::from([
            ("name".to_string(), required(TypeSchema::string())),
            ("reason".to_string(), required(enumerated(&MISSING_REASONS))),
            (
                "bytes".to_string(),
                FieldSchema {
                    schema: TypeSchema::int64(),
                    optional: true,
                    default: None,
                },
            ),
        ]),
    });
    TypeSchema::new(TypeKind::Object {
        fields: BTreeMap::from([
            ("state".to_string(), required(enumerated(&DOC_STATES))),
            (
                "outputs".to_string(),
                required(TypeSchema::new(TypeKind::Object { fields: outputs })),
            ),
            (
                "output_missing".to_string(),
                required(TypeSchema::new(TypeKind::List {
                    items: Box::new(missing),
                    max_len: None,
                })),
            ),
        ]),
    })
}

/// 모든 출력을 비우고 모든 이름을 가장 긴 이유로 `output_missing` 에 넣은 결과 문서의 크기.
/// 값을 비워도 결과가 상한 안에 드는지 제출 때 확인하는 데 쓴다.
pub fn skeleton_bytes<'n>(names: impl IntoIterator<Item = &'n String>) -> usize {
    let longest = MISSING_REASONS.iter().max_by_key(|r| r.len()).copied();
    let (mut outputs, mut missing) = (serde_json::Map::new(), Vec::new());
    for name in names {
        outputs.insert(name.clone(), Value::Null);
        missing.push(json!({"name": name, "reason": longest, "bytes": u64::MAX}));
    }
    let doc = json!({"state": "not_started", "outputs": outputs, "output_missing": missing});
    serde_json::to_vec(&doc)
        .map(|b| b.len())
        .unwrap_or(usize::MAX)
}

/// 이 task 가 읽는 job 결과 문서 수. 둘 이상이면 입력 합계가 커질 수 있다.
pub fn job_inputs(task: &Task) -> usize {
    let jobs: BTreeSet<&str> = task
        .contract
        .iter()
        .flat_map(|c| c.bindings.values())
        .filter_map(|b| b.job_source().map(|s| s.from_job.as_str()))
        .collect();
    jobs.len()
}

/// `needs` 에 있는 job 들의 결과 문서 타입만 남긴다.
pub fn needed_doc_types(all: &JobDocTypes, needs: &[String]) -> JobDocTypes {
    needs
        .iter()
        .filter_map(|n| all.get(n).map(|t| (n.clone(), t.clone())))
        .collect()
}

/// 실행에 속한 task 의 저장 id. 정의가 적은 id 앞에 실행 id 를 붙인다.
pub fn scoped_task_id(run_id: &str, id: &str) -> TaskId {
    format!("{run_id}.{id}")
}

/// 정의가 적은 task id 를 실행마다 다른 저장 id 로 바꾼다. 같은 정의를 다시 실행해도 저장된 task 와
/// id 가 겹치지 않는다. 정의 안의 참조(`depends_on`·binding·세션·reduce 입력·fallback·전이 대상·
/// `result`)도 함께 바꾼다. 이 실행이 선언하지 않은 id 는 그대로 둬서 뒤의 검증이 그 이름으로
/// 거절하게 한다.
pub fn scope_task_ids(run_id: &str, jobs: &mut [JobSpec]) {
    let declared: BTreeSet<TaskId> = jobs
        .iter()
        .flat_map(|j| j.graph.tasks.iter().map(|t| t.id.clone()))
        .collect();
    let rename = |id: &mut TaskId| {
        if declared.contains(id) {
            *id = scoped_task_id(run_id, id);
        }
    };
    for job in jobs {
        for task in &mut job.graph.tasks {
            rename(&mut task.id);
            task.depends_on.iter_mut().for_each(rename);
            scope_command(&mut task.command, &rename);
            scope_on_failure(&mut task.on_failure, &rename);
            for binding in task.bindings.values_mut() {
                match binding {
                    InputBinding::FromTask { source, .. } => rename(&mut source.from_task),
                    InputBinding::OneOf { sources, .. } => {
                        sources.iter_mut().for_each(|s| rename(&mut s.from_task));
                    }
                    InputBinding::Literal(_)
                    | InputBinding::FromJob { .. }
                    | InputBinding::FromInput { .. }
                    | InputBinding::Take { .. } => {}
                }
            }
            if let Some(transitions) = &mut task.transitions {
                for case in &mut transitions.cases {
                    case.to.iter_mut().for_each(rename);
                }
                transitions.otherwise.iter_mut().flatten().for_each(rename);
            }
        }
        for source in job.result.values_mut() {
            rename(&mut source.from_task);
        }
    }
}

fn scope_command(command: &mut TaskCommand, rename: &impl Fn(&mut TaskId)) {
    match command {
        TaskCommand::Reduce { inputs, .. } => inputs.iter_mut().for_each(rename),
        TaskCommand::Agent {
            session: super::super::AgentSession::FromTask { task },
            ..
        } => rename(task),
        _ => {}
    }
}

fn scope_on_failure(on_failure: &mut OnFailure, rename: &impl Fn(&mut TaskId)) {
    let mut cur = on_failure;
    while let OnFailure::Fallback { task, inline } = cur {
        if let Some(task) = task {
            rename(task);
        }
        let Some(spec) = inline else {
            break;
        };
        spec.depends_on_override
            .iter_mut()
            .flatten()
            .for_each(rename);
        scope_command(&mut spec.command, rename);
        cur = &mut spec.on_failure;
    }
}
