//! v2 task 입력 binding — 선언 형식, 생성 시 검증, 실행 직전 해석.
//!
//! binding 은 입력 object 의 필드 하나를 상수(`literal`) 또는 선행 task 출력의 JSON
//! Pointer(`from_task` + `pointer`)로 채운다. task ID 와 pointer 를 별도 필드로 받으므로
//! ID 에 점이 있어도 모호하지 않고 문자열 placeholder 를 파싱하지 않는다. 해석한 값은
//! [`InputSnapshot`] 에 고정하며 실행 인자에는 [`InputMapping`] 이 지정한 자리에만 값으로
//! 넣는다. 값 안의 placeholder·셸 구문은 다시 해석하지 않는다.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::contract::{FailureStage, TaskContract, TaskFailure};
use super::types::{
    FieldSchema, TypeDefs, TypeError, TypeErrorKind, TypeKind, TypeSchema, TypedValue,
};
use super::{Task, TaskCommand, TaskId, TaskState};
pub use tasty_contract::convert::Conversion;
use tasty_contract::convert::convert_value;

mod format;
mod mapping;
mod pool;
#[cfg(all(test, unix))]
use mapping::check_readable_file;
pub use mapping::{ArgSource, FileArg, InputMapping, ResolvedExecution};
use mapping::{check_mapping, resolve_execution};
pub use pool::{
    RunValues, check_element_inputs, element_fields, element_inputs, element_schema, is_element,
    shared_element,
};
use tasty_contract::pointer::{is_array_index, value_at};
pub use tasty_contract::pointer::{pointer_tokens, schema_at};

/// 입력 필드 하나를 채우는 방법.
#[derive(Debug, Clone, PartialEq)]
pub enum InputBinding {
    /// 상수. 생성 시 대상 필드 타입으로 검증한다.
    Literal(Value),
    /// 선행 task 출력의 한 위치. 그 task 자신이 성공해야 값이 있다. fallback 의 성공은
    /// 이 task 의 출력을 대신하지 않는다.
    FromTask {
        source: BindingSource,
        convert: Option<Conversion>,
    },
    /// 여러 source 중 실제로 성공한 정확히 하나의 출력. main 과 fallback 처럼 둘 중
    /// 하나만 성공하는 경로에서 값을 받을 때 쓴다. 모든 source 가 종결된 뒤 해석한다.
    OneOf {
        sources: Vec<BindingSource>,
        convert: Option<Conversion>,
    },
    /// 같은 workflow 실행에서 이 job 의 `needs` 에 있는 job 의 결과 문서 한 위치. job 이 실패해도
    /// 결과 문서는 있다. job 은 `needs` 가 모두 종결된 뒤에만 열리므로 대기 판정이 없다.
    FromJob {
        source: JobSource,
        convert: Option<Conversion>,
    },
    /// 이 task 가 속한 workflow 실행의 입력 하나. 값은 제출 때 정해져 실행 내내 같다.
    FromInput {
        source: InputSource,
        convert: Option<Conversion>,
    },
    /// 자원 풀에서 요소 하나를 새로 받는다. 요소 타입(`pool_element`) 입력 필드만 채운다. 받은 요소는
    /// task 가 끝날 때 뒤 task 로 넘어가거나 풀로 돌아간다.
    Take { request: crate::pool::TakeRequest },
}

/// `from_input` 이 읽는 workflow 입력. `pointer` 는 그 입력 값 안의 위치이고 빈 문자열은 값 전체다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSource {
    pub from_input: String,
    #[serde(default)]
    pub pointer: String,
}

impl InputSource {
    /// 입력 전체(object) 안에서 이 source 가 가리키는 위치.
    fn pointer_in_inputs(&self) -> String {
        format!("/{}{}", escape(&self.from_input), self.pointer)
    }
}

/// workflow 실행에 속한 task 의 타입 문맥.
#[derive(Clone, Copy)]
pub struct RunTypes<'a> {
    /// 이 job 의 `needs` 에 있는 job 의 결과 문서 타입.
    pub jobs: &'a JobDocTypes,
    /// workflow 입력의 타입(object). 필드가 입력 이름이다.
    pub inputs: &'a TypeSchema,
}

/// `from_job` 이 읽는 결과 문서 위치. `pointer` 는 RFC 6901 JSON Pointer 이며 빈 문자열은 문서 전체다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSource {
    pub from_job: String,
    #[serde(default)]
    pub pointer: String,
}

/// job 결과 문서의 타입 문맥. 키는 job id, 값은 그 job 결과 문서의 타입이다. 타입은 workflow 의
/// `types` 를 쓰므로 받는 task 의 계약과 같은 이름 공간에 있다.
pub type JobDocTypes = std::collections::BTreeMap<String, TypeSchema>;

/// binding 이 읽는 출력 위치. `pointer` 는 RFC 6901 JSON Pointer 이며 빈 문자열은 출력 전체다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingSource {
    pub from_task: TaskId,
    /// source task 에서 읽을 값. 없으면 출력이다.
    #[serde(default, skip_serializing_if = "SourceRead::is_output")]
    pub read: SourceRead,
    #[serde(default)]
    pub pointer: String,
}

/// source task 에서 읽는 값의 종류.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRead {
    /// task 의 출력. 그 task 가 성공해야 값이 있다.
    #[default]
    Output,
    /// agent task 가 쓴 세션(`{provider, surface_id}`). 그 task 가 세션에 닿았으면 값이 있다.
    Session,
    /// task 가 성공으로 끝날 때 그 task 에 이어져 있던 풀 요소(요소 타입 입력 필드 → 요소 문서). 값은
    /// task 기록이 아니라 풀 배정에서 오고, 넘겨받은 task 가 그 요소의 새 주인이 된다.
    Element,
}

impl SourceRead {
    pub fn is_output(&self) -> bool {
        matches!(self, SourceRead::Output)
    }
}

/// source task 에서 읽는 값의 타입. 세션은 agent task 에서만 읽는다.
pub fn source_schema_of(task: &Task, read: SourceRead) -> Result<(TypeDefs, TypeSchema), String> {
    match read {
        SourceRead::Output => Ok(output_schema_of(task)),
        SourceRead::Session if super::agent::closes_session(task) => Err(format!(
            "task {} closes its session when it ends (close_when_done) and has no session to read",
            task.id
        )),
        SourceRead::Session if matches!(task.command, TaskCommand::Agent { .. }) => {
            Ok((TypeDefs::default(), super::agent::session_schema()))
        }
        SourceRead::Session => Err(format!(
            "task {} is not an agent task and has no session",
            task.id
        )),
        SourceRead::Element => element_schema(task),
    }
}

/// source task 에서 읽는 값. 아직 없으면 `None` 이다.
pub fn source_value(task: &Task, read: SourceRead) -> Option<Value> {
    match read {
        SourceRead::Output => producer_output(task),
        SourceRead::Session => super::agent::session_value(task),
        // 넘겨받은 요소는 풀 배정에서 읽는다(`RunValues::elements`).
        SourceRead::Element => None,
    }
}

impl InputBinding {
    /// 이 binding 이 읽는 source 전체.
    pub fn sources(&self) -> &[BindingSource] {
        match self {
            InputBinding::Literal(_)
            | InputBinding::FromJob { .. }
            | InputBinding::FromInput { .. }
            | InputBinding::Take { .. } => &[],
            InputBinding::FromTask { source, .. } => std::slice::from_ref(source),
            InputBinding::OneOf { sources, .. } => sources,
        }
    }

    /// 이 binding 이 읽는 job 결과 문서. `from_job` 이 아니면 없다.
    pub fn job_source(&self) -> Option<&JobSource> {
        match self {
            InputBinding::FromJob { source, .. } => Some(source),
            _ => None,
        }
    }

    /// 풀에서 요소를 새로 받는 요청. `take` 가 아니면 없다.
    pub fn take_request(&self) -> Option<&crate::pool::TakeRequest> {
        match self {
            InputBinding::Take { request } => Some(request),
            _ => None,
        }
    }

    fn convert(&self) -> Option<Conversion> {
        match self {
            InputBinding::Literal(_) | InputBinding::Take { .. } => None,
            InputBinding::FromTask { convert, .. }
            | InputBinding::OneOf { convert, .. }
            | InputBinding::FromJob { convert, .. }
            | InputBinding::FromInput { convert, .. } => *convert,
        }
    }
}

// ── 입력 snapshot ────────────────────────────────────────────────────────────

/// 한 실행 직전에 해석한 입력. 원본 정의(계약의 binding, command)와 따로 저장한다.
/// 실행 중 upstream 이 재시도돼도 이 값은 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InputSnapshot {
    pub resolved_at: u64,
    /// 검증을 마친 입력(default 적용). 해석에 실패하면 null 이다.
    pub value: TypedValue,
    /// 값을 읽은 producer 와 그 회차 식별.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourcePin>,
    /// 실행에 넘긴 값. 원본 command 는 바꾸지 않는다.
    #[serde(default, skip_serializing_if = "ResolvedExecution::is_empty")]
    pub execution: ResolvedExecution,
    /// 해석 실패. 있으면 실행하지 않았다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TaskFailure>,
}

/// binding 이 읽은 producer 하나. producer 의 회차 id 로 어느 실행의 결과인지 고정한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePin {
    pub field: String,
    pub from_task: TaskId,
    #[serde(default, skip_serializing_if = "SourceRead::is_output")]
    pub read: SourceRead,
    pub pointer: String,
    /// 값을 읽은 producer 회차([`super::TaskAttempt::id`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_attempt: Option<String>,
}

/// 직렬화된 [`InputSnapshot`]. 값은 계약의 입력 스키마로 typed 값이 된다.
#[derive(Deserialize)]
pub(crate) struct InputSnapshotWire {
    resolved_at: u64,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    sources: Vec<SourcePin>,
    #[serde(default)]
    execution: ResolvedExecution,
    #[serde(default)]
    failure: Option<TaskFailure>,
}

impl InputSnapshot {
    pub(crate) fn from_wire(
        wire: InputSnapshotWire,
        defs: &TypeDefs,
        schema: &TypeSchema,
    ) -> Result<Self, TypeError> {
        let value = if wire.failure.is_some() {
            TypedValue::Null
        } else {
            defs.typed_value(schema, &wire.value)?
        };
        Ok(Self {
            resolved_at: wire.resolved_at,
            value,
            sources: wire.sources,
            execution: wire.execution,
            failure: wire.failure,
        })
    }
}

/// 입력 필드가 빠져도 되는가(optional 이거나 default 가 있다).
pub fn field_may_be_absent(contract: &TaskContract, field: &str) -> bool {
    let defs = contract.defs();
    let input = contract.input_schema();
    match defs.resolve(&input).map(|r| r.kind) {
        Ok(TypeKind::Object { fields }) => fields
            .get(field)
            .is_some_and(|f| f.optional || f.default.is_some()),
        _ => false,
    }
}

/// 실행 기록의 정의에서 입력·출력 타입과 mapping 을 검사한다. 값은 요청이 주므로 필드를 채우는 자리는
/// 보지 않는다.
pub(crate) fn check_run_inputs(
    task_id: &str,
    contract: &TaskContract,
    command: &TaskCommand,
) -> Result<(), TaskFailure> {
    let (defs, input) = (contract.defs(), contract.input_schema());
    check_element_inputs(&defs, &input)
        .map_err(|why| input_failure(why, "/input_schema".into()))?;
    if let Some(why) = contract
        .output_schema
        .as_ref()
        .and_then(|output| pool::misplaced_element(&defs, output, false))
    {
        return Err(input_failure(why, "/output_schema".into()));
    }
    // reduce 의 입력은 합칠 레코드이고 러너가 바로 읽는다.
    if matches!(command, TaskCommand::Reduce { .. }) {
        return match &contract.input_mapping {
            Some(mapping) if !mapping.is_empty() => Err(input_failure(
                "a reduce task has no input mapping",
                "/input_mapping".into(),
            )),
            _ => Ok(()),
        };
    }
    check_mapping(&task_id.to_string(), &defs, &input, contract, command, "")
}

/// 실행 기록의 입력을 해석한다. 요청이 준 값에 이 실행에 이어진 풀 요소의 문서를 더해 검증한다.
/// 실행할 수 없는 정의면 그 까닭으로 실패한다.
pub fn resolve_run_input(
    task: &Task,
    contract: &TaskContract,
    origin: &super::task_run::RunOrigin,
    now_ms: u64,
    elements: &impl Fn(&str) -> Option<Value>,
) -> InputSnapshot {
    let base_params = match &task.command {
        TaskCommand::Custom { params, .. } => Some(params),
        _ => None,
    };
    let resolved = run_value(task, contract, origin, elements).and_then(|value| {
        let execution = resolve_execution(task, contract, &value, base_params)?;
        Ok((value, execution))
    });
    let (value, execution, failure) = match resolved {
        Ok((value, execution)) => (value, execution, None),
        Err(failure) => (
            TypedValue::Null,
            ResolvedExecution::default(),
            Some(failure),
        ),
    };
    InputSnapshot {
        resolved_at: now_ms,
        value,
        sources: Vec::new(),
        execution,
        failure,
    }
}

fn run_value(
    task: &Task,
    contract: &TaskContract,
    origin: &super::task_run::RunOrigin,
    elements: &impl Fn(&str) -> Option<Value>,
) -> Result<TypedValue, TaskFailure> {
    if let Some(why) = &origin.refused {
        return Err(why.clone());
    }
    let mut value = origin.input.clone();
    for field in origin.elements.keys() {
        let at = format!("/input/{}", escape(field));
        let document = pool::read(&task.id, elements, field, &at)?;
        if value.is_null() {
            value = Value::Object(Map::new());
        }
        let Value::Object(fields) = &mut value else {
            return Err(input_failure(
                format!("task {}: the input is not an object", task.id),
                "/input".into(),
            ));
        };
        fields.insert(field.clone(), document);
    }
    contract
        .defs()
        .validate_typed(&contract.input_schema(), &value)
        .map_err(|mut e| {
            e.path = format!("/input{}", e.path);
            let at = e.path.clone();
            typed_failure(Some(&task.id), e, at, None)
        })
}

/// 이 task 가 실행 전에 입력을 해석해야 하는가. unit 입력에 binding·mapping 이 없으면
/// 해석할 것이 없다.
pub fn needs_input(contract: &TaskContract) -> bool {
    !contract.bindings.is_empty()
        || contract
            .input_mapping
            .as_ref()
            .is_some_and(|m| !m.is_empty())
        || contract.input_schema.is_some()
}

/// 출력 스키마. v1 task 의 출력은 구조가 정해지지 않은 json 이다.
pub fn output_schema_of(task: &Task) -> (TypeDefs, TypeSchema) {
    match &task.contract {
        Some(c) => (c.defs(), c.output_schema(&task.command)),
        None => (TypeDefs::default(), TypeSchema::json()),
    }
}

// ── 생성 시 검증 ─────────────────────────────────────────────────────────────

fn input_failure(message: impl Into<String>, location: String) -> TaskFailure {
    TaskFailure {
        location: Some(location),
        ..TaskFailure::new(FailureStage::Input, message)
    }
}

fn typed_failure(
    task_id: Option<&TaskId>,
    e: TypeError,
    location: String,
    message: Option<String>,
) -> TaskFailure {
    let mut f = TaskFailure::typed(FailureStage::Input, task_id.cloned(), e);
    if let Some(m) = message {
        f.message = m;
    }
    f.location = Some(location);
    f
}

/// 입력 스키마·binding·mapping 을 검사한다. `lookup` 은 source task 를 찾는다(같은 그래프의
/// 새 task 포함). `at` 은 오류 위치의 접두사다(예: `/tasks/2`).
pub fn check_inputs<'a>(
    task_id: &TaskId,
    contract: &TaskContract,
    command: &TaskCommand,
    at: &str,
    lookup: &impl Fn(&TaskId) -> Option<&'a Task>,
    run: Option<RunTypes<'_>>,
) -> Result<(), TaskFailure> {
    let defs = contract.defs();
    let input = contract.input_schema();
    let typed = |e: TypeError, loc: String| typed_failure(Some(task_id), e, loc, None);
    let resolved = defs
        .resolve(&input)
        .map_err(|e| typed(e, format!("{at}/input_schema")))?;
    let fields = match resolved.kind {
        TypeKind::Object { fields } | TypeKind::PoolElement { fields, .. } => Some(fields),
        _ => None,
    };

    if let Some(why) = pool::misplaced_element(&defs, &input, true) {
        return Err(input_failure(
            format!("task {task_id}: {why}"),
            format!("{at}/input_schema"),
        ));
    }
    if let Some(why) = contract
        .output_schema
        .as_ref()
        .and_then(|output| pool::misplaced_element(&defs, output, false))
    {
        return Err(input_failure(
            format!(
                "task {task_id}: {why} (a later task receives an element with from_task and read \"element\")"
            ),
            format!("{at}/output_schema"),
        ));
    }
    if fields.is_none() && !contract.bindings.is_empty() {
        return Err(input_failure(
            format!(
                "task {task_id}: bindings fill object input fields; input_schema is {}",
                input.describe()
            ),
            format!("{at}/bindings"),
        ));
    }
    match fields {
        Some(fields) => {
            for name in contract.bindings.keys() {
                if !fields.contains_key(name) {
                    return Err(input_failure(
                        format!("task {task_id}: binding for undeclared input field '{name}'"),
                        format!("{at}/bindings/{}", escape(name)),
                    ));
                }
            }
            for (name, field) in fields {
                let loc = format!("{at}/bindings/{}", escape(name));
                match contract.bindings.get(name) {
                    Some(b) => check_binding(task_id, &defs, field, b, &loc, lookup, run)?,
                    None if field.optional || field.default.is_some() => {}
                    None => {
                        return Err(input_failure(
                            format!(
                                "task {task_id}: required input field '{name}' ({}) has no binding or default",
                                field.schema.describe()
                            ),
                            loc,
                        ));
                    }
                }
            }
        }
        None => {
            // binding 이 없는 비object 입력은 기본값이 없으면 채울 수 없다(unit 은 null).
            defs.validate(&input, &Value::Null).map_err(|mut e| {
                e.path = format!("/input{}", e.path);
                typed(e, format!("{at}/input_schema"))
            })?;
        }
    }
    check_mapping(task_id, &defs, &input, contract, command, at)
}

fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn check_binding<'a>(
    task_id: &TaskId,
    defs: &TypeDefs,
    field: &FieldSchema,
    binding: &InputBinding,
    loc: &str,
    lookup: &impl Fn(&TaskId) -> Option<&'a Task>,
    run: Option<RunTypes<'_>>,
) -> Result<(), TaskFailure> {
    let target = &field.schema;
    let jobs = run.map(|r| r.jobs);
    let field_may_be_absent = field.optional || field.default.is_some();
    pool::check_element_binding(task_id, defs, field, binding, loc)?;
    match binding {
        InputBinding::Take { .. } => Ok(()),
        InputBinding::Literal(v) => defs.validate(target, v).map(|_| ()).map_err(|mut e| {
            e.path = format!("/literal{}", e.path);
            typed_failure(Some(task_id), e, loc.to_string(), None)
        }),
        InputBinding::FromTask { source, convert } => check_source(
            task_id,
            defs,
            target,
            field_may_be_absent,
            source,
            *convert,
            loc,
            lookup,
        ),
        InputBinding::FromJob { source, convert } => {
            let Some(doc) = jobs.and_then(|j| j.get(&source.from_job)) else {
                let why = if jobs.is_some() {
                    "is not in this job's needs"
                } else {
                    "can only be read by a task in a workflow job"
                };
                return Err(input_failure(
                    format!("task {task_id}: from_job {} {why}", source.from_job),
                    format!("{loc}/from_job"),
                ));
            };
            let source_at = SourceAt {
                defs,
                schema: doc,
                pointer: &source.pointer,
                describe: format!(
                    "task {task_id}: input from job {} at '{}'",
                    source.from_job, source.pointer
                ),
            };
            check_typed_source(
                task_id,
                defs,
                target,
                field_may_be_absent,
                source_at,
                *convert,
                loc,
            )
        }
        InputBinding::FromInput { source, convert } => {
            let Some(run) = run else {
                return Err(input_failure(
                    format!(
                        "task {task_id}: from_input {} can only be read by a task in a workflow job",
                        source.from_input
                    ),
                    format!("{loc}/from_input"),
                ));
            };
            let declared = matches!(
                defs.resolve(run.inputs).map(|r| r.kind.clone()),
                Ok(TypeKind::Object { fields }) if fields.contains_key(&source.from_input)
            );
            if !declared {
                return Err(input_failure(
                    format!(
                        "task {task_id}: the workflow declares no input '{}'",
                        source.from_input
                    ),
                    format!("{loc}/from_input"),
                ));
            }
            let pointer = source.pointer_in_inputs();
            let source_at = SourceAt {
                defs,
                schema: run.inputs,
                pointer: &pointer,
                describe: format!(
                    "task {task_id}: workflow input {} at '{}'",
                    source.from_input, source.pointer
                ),
            };
            check_typed_source(
                task_id,
                defs,
                target,
                field_may_be_absent,
                source_at,
                *convert,
                loc,
            )
        }
        InputBinding::OneOf { sources, convert } => {
            if sources.len() < 2 {
                return Err(input_failure(
                    format!("task {task_id}: one_of needs at least two sources"),
                    format!("{loc}/one_of"),
                ));
            }
            for (i, s) in sources.iter().enumerate() {
                if sources[..i].iter().any(|p| p.from_task == s.from_task) {
                    return Err(input_failure(
                        format!(
                            "task {task_id}: one_of lists task {} more than once",
                            s.from_task
                        ),
                        format!("{loc}/one_of/{i}"),
                    ));
                }
                check_source(
                    task_id,
                    defs,
                    target,
                    field_may_be_absent,
                    s,
                    *convert,
                    &format!("{loc}/one_of/{i}"),
                    lookup,
                )?;
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)] // reason: 오류 위치와 대상 필드 정보를 함께 넘기는 내부 검사
fn check_source<'a>(
    task_id: &TaskId,
    defs: &TypeDefs,
    target: &TypeSchema,
    field_may_be_absent: bool,
    source: &BindingSource,
    convert: Option<Conversion>,
    loc: &str,
    lookup: &impl Fn(&TaskId) -> Option<&'a Task>,
) -> Result<(), TaskFailure> {
    let Some(producer) = lookup(&source.from_task) else {
        return Err(input_failure(
            format!(
                "task {task_id}: binding source task not found: {}",
                source.from_task
            ),
            format!("{loc}/from_task"),
        ));
    };
    if &producer.id == task_id {
        return Err(input_failure(
            format!("task {task_id}: a task cannot bind its own output"),
            format!("{loc}/from_task"),
        ));
    }
    let (sdefs, sschema) = source_schema_of(producer, source.read)
        .map_err(|m| input_failure(format!("task {task_id}: {m}"), format!("{loc}/read")))?;
    let source_at = SourceAt {
        defs: &sdefs,
        schema: &sschema,
        pointer: &source.pointer,
        describe: format!(
            "task {task_id}: input from task {} at '{}'",
            source.from_task, source.pointer
        ),
    };
    check_typed_source(
        task_id,
        defs,
        target,
        field_may_be_absent,
        source_at,
        convert,
        loc,
    )
}

/// 값을 읽을 위치의 타입 문맥.
struct SourceAt<'s> {
    defs: &'s TypeDefs,
    schema: &'s TypeSchema,
    pointer: &'s str,
    describe: String,
}

fn check_typed_source(
    task_id: &TaskId,
    defs: &TypeDefs,
    target: &TypeSchema,
    field_may_be_absent: bool,
    source: SourceAt<'_>,
    convert: Option<Conversion>,
    loc: &str,
) -> Result<(), TaskFailure> {
    let sdefs = source.defs;
    let describe_source = || source.describe.clone();
    let (sub, may_be_absent) = schema_at(sdefs, source.schema, source.pointer).map_err(|e| {
        let msg = format!("{}: {e}", describe_source());
        typed_failure(Some(task_id), e, format!("{loc}/pointer"), Some(msg))
    })?;
    if may_be_absent && !field_may_be_absent {
        return Err(input_failure(
            format!(
                "{}: the source value may be absent (optional or nullable on the way); \
                 make the input field optional or give it a default",
                describe_source()
            ),
            format!("{loc}/pointer"),
        ));
    }
    let incompatible = |e: TypeError| {
        let msg = format!("{}: {e}", describe_source());
        typed_failure(Some(task_id), e, loc.to_string(), Some(msg))
    };
    let unsupported = |what: &str| {
        let e = TypeError {
            kind: TypeErrorKind::Incompatible,
            path: String::new(),
            expected: what.to_string(),
            actual: sub.describe(),
        };
        incompatible(e)
    };
    match convert {
        None => super::types::check_assignable(sdefs, &sub, defs, target).map_err(incompatible),
        Some(Conversion::Assert) => Ok(()),
        Some(Conversion::ToString) => {
            let r = sdefs.resolve(&sub).map_err(incompatible)?;
            let ok = matches!(
                r.kind,
                TypeKind::String { .. }
                    | TypeKind::Enum { .. }
                    | TypeKind::Int64
                    | TypeKind::Boolean
            ) && !r.nullable;
            if !ok {
                return Err(unsupported("string, enum, int64 or boolean for to_string"));
            }
            super::types::check_assignable(
                &TypeDefs::default(),
                &TypeSchema::string(),
                defs,
                target,
            )
            .map_err(incompatible)
        }
        Some(Conversion::Int64ToFloat64) => {
            let r = sdefs.resolve(&sub).map_err(incompatible)?;
            if !matches!(r.kind, TypeKind::Int64) || r.nullable {
                return Err(unsupported("int64 for int64_to_float64"));
            }
            let t = defs.resolve(target).map_err(incompatible)?;
            if !matches!(t.kind, TypeKind::Float64 { .. }) {
                let e = TypeError {
                    kind: TypeErrorKind::Incompatible,
                    path: String::new(),
                    expected: "a float64 input field for int64_to_float64".into(),
                    actual: target.describe(),
                };
                return Err(incompatible(e));
            }
            Ok(())
        }
    }
}

// ── 실행 직전 해석 ───────────────────────────────────────────────────────────

/// binding 을 해석해 입력 snapshot 을 만든다. `lookup` 은 저장소의 producer 를 찾는다.
/// `base_params` 는 v1 placeholder 를 치환한 custom params 다.
pub fn resolve_inputs(
    task: &Task,
    contract: &TaskContract,
    base_params: Option<&Value>,
    now_ms: u64,
    lookup: &impl Fn(&TaskId) -> Option<Task>,
) -> InputSnapshot {
    resolve_inputs_with_jobs(
        task,
        contract,
        base_params,
        now_ms,
        lookup,
        &|_| None,
        &|| None,
    )
}

/// [`resolve_inputs`] 에 workflow 실행의 값을 더한 해석. `jobs` 는 job id 로 같은 실행의 결과
/// 문서를 찾고, `inputs` 는 그 실행의 입력 값 전체(object)를 준다.
pub fn resolve_inputs_with_jobs(
    task: &Task,
    contract: &TaskContract,
    base_params: Option<&Value>,
    now_ms: u64,
    lookup: &impl Fn(&TaskId) -> Option<Task>,
    jobs: &impl Fn(&str) -> Option<Value>,
    inputs: &impl Fn() -> Option<Value>,
) -> InputSnapshot {
    fn no_element(_: &str) -> Option<Value> {
        None
    }
    let outside = RunValues {
        jobs,
        inputs,
        elements: &no_element,
    };
    resolve_inputs_from(task, contract, base_params, now_ms, lookup, outside)
}

/// [`resolve_inputs_with_jobs`] 에 이 task 에 이어진 풀 요소를 더한 해석.
pub fn resolve_inputs_from<J, I, P>(
    task: &Task,
    contract: &TaskContract,
    base_params: Option<&Value>,
    now_ms: u64,
    lookup: &impl Fn(&TaskId) -> Option<Task>,
    outside: RunValues<'_, J, I, P>,
) -> InputSnapshot
where
    J: Fn(&str) -> Option<Value>,
    I: Fn() -> Option<Value>,
    P: Fn(&str) -> Option<Value>,
{
    let mut pins = Vec::new();
    match resolve_value(task, contract, &mut pins, lookup, outside).and_then(|value| {
        let execution = resolve_execution(task, contract, &value, base_params)?;
        Ok((value, execution))
    }) {
        Ok((value, execution)) => InputSnapshot {
            resolved_at: now_ms,
            value,
            sources: pins,
            execution,
            failure: None,
        },
        Err(failure) => InputSnapshot {
            resolved_at: now_ms,
            value: TypedValue::Null,
            sources: pins,
            execution: ResolvedExecution::default(),
            failure: Some(failure),
        },
    }
}

fn what(read: SourceRead) -> &'static str {
    match read {
        SourceRead::Output => "output",
        SourceRead::Session => "session",
        SourceRead::Element => "element",
    }
}

fn producer_output(producer: &Task) -> Option<Value> {
    if !matches!(producer.state, TaskState::Succeeded) {
        return None;
    }
    match &producer.typed_result {
        Some(t) => t.has_output.then(|| t.output.to_internal()),
        None => producer.result.as_ref().and_then(|r| r.output.clone()),
    }
}

fn resolve_value<J, I, P>(
    task: &Task,
    contract: &TaskContract,
    pins: &mut Vec<SourcePin>,
    lookup: &impl Fn(&TaskId) -> Option<Task>,
    outside: RunValues<'_, J, I, P>,
) -> Result<TypedValue, TaskFailure>
where
    J: Fn(&str) -> Option<Value>,
    I: Fn() -> Option<Value>,
    P: Fn(&str) -> Option<Value>,
{
    let (jobs, inputs, elements) = (outside.jobs, outside.inputs, outside.elements);
    let defs = contract.defs();
    let input = contract.input_schema();
    let fail = |msg: String, loc: String| input_failure(format!("task {}: {msg}", task.id), loc);
    let fields = match defs.resolve(&input).map(|r| r.kind.clone()) {
        Ok(TypeKind::Object { fields }) => fields,
        _ => {
            return defs
                .validate_typed(&input, &Value::Null)
                .map_err(|e| typed_failure(Some(&task.id), e, "/input_schema".into(), None));
        }
    };
    let mut obj = Map::new();
    for (name, binding) in &contract.bindings {
        let loc = format!("/bindings/{}", escape(name));
        let field = &fields[name];
        let read =
            |s: &BindingSource, pins: &mut Vec<SourcePin>| -> Result<Option<Value>, TaskFailure> {
                let producer = lookup(&s.from_task).ok_or_else(|| {
                    fail(
                        format!("binding source task not found: {}", s.from_task),
                        loc.clone(),
                    )
                })?;
                let Some(output) = source_value(&producer, s.read) else {
                    return Ok(None);
                };
                pins.push(SourcePin {
                    field: name.clone(),
                    from_task: s.from_task.clone(),
                    read: s.read,
                    pointer: s.pointer.clone(),
                    producer_attempt: producer.attempt.as_ref().map(|a| a.id.clone()),
                });
                let tokens = pointer_tokens(&s.pointer).map_err(|m| fail(m, loc.clone()))?;
                let mut cur = &output;
                for t in &tokens {
                    let next = match cur {
                        Value::Object(m) => m.get(t.as_str()),
                        Value::Array(a) if is_array_index(t) => {
                            t.parse::<usize>().ok().and_then(|i| a.get(i))
                        }
                        _ => None,
                    };
                    match next {
                        Some(v) => cur = v,
                        None => {
                            return Err(fail(
                                format!(
                                    "{} of task {} has nothing at '{}'",
                                    what(s.read),
                                    s.from_task,
                                    s.pointer
                                ),
                                loc.clone(),
                            ));
                        }
                    }
                }
                Ok(Some(cur.clone()))
            };
        let raw = match binding {
            // 요소 타입 필드의 값은 어느 binding 이든 이 task 에 이어진 요소의 문서다.
            _ if pool::is_element(&defs, &field.schema) => {
                Some(pool::read(&task.id, elements, name, &loc)?)
            }
            InputBinding::Take { .. } => unreachable!("'take' fills only a pool element field"),
            InputBinding::Literal(v) => Some(v.clone()),
            // 경로가 선택되지 않은 source 의 값은 없다. 빠져도 되는 필드는 비워 둔다.
            InputBinding::FromTask { source, .. }
                if (field.optional || field.default.is_some())
                    && lookup(&source.from_task)
                        .is_some_and(|p| super::route::is_not_selected(&p)) =>
            {
                None
            }
            InputBinding::FromTask { source, .. } => {
                Some(read(source, pins)?.ok_or_else(|| {
                    fail(
                        match source.read {
                            SourceRead::Output => {
                                format!("source task {} has no successful output", source.from_task)
                            }
                            SourceRead::Session => {
                                format!("source task {} has not used a session", source.from_task)
                            }
                            SourceRead::Element => {
                                format!("source task {} passed no pool element", source.from_task)
                            }
                        },
                        loc.clone(),
                    )
                })?)
            }
            InputBinding::FromJob { source, .. } => {
                let doc = jobs(&source.from_job).ok_or_else(|| {
                    fail(
                        format!("job {} has no result document yet", source.from_job),
                        loc.clone(),
                    )
                })?;
                // 문서는 있는데 그 자리가 비었으면(null 출력 아래) 빠져도 되는 필드는 부재로 넘겨
                // 입력 검증의 생략·기본값을 받는다. 제출 검증이 이 연결을 허용한 경우다.
                match value_at(&doc, &source.pointer) {
                    None if field.optional || field.default.is_some() => None,
                    Some(value) => Some(value.clone()),
                    None => {
                        return Err(fail(
                            format!(
                                "result document of job {} has nothing at '{}'",
                                source.from_job, source.pointer
                            ),
                            loc.clone(),
                        ));
                    }
                }
            }
            InputBinding::FromInput { source, .. } => {
                let all = inputs().ok_or_else(|| {
                    fail(
                        "the workflow run has no recorded inputs".into(),
                        loc.clone(),
                    )
                })?;
                match value_at(&all, &source.pointer_in_inputs()) {
                    None if field.optional || field.default.is_some() => None,
                    Some(value) => Some(value.clone()),
                    None => {
                        return Err(fail(
                            format!(
                                "workflow input {} has nothing at '{}'",
                                source.from_input, source.pointer
                            ),
                            loc.clone(),
                        ));
                    }
                }
            }
            InputBinding::OneOf { sources, .. } => {
                let mut found = Vec::new();
                for s in sources {
                    if let Some(v) = read(s, pins)? {
                        found.push((s, v));
                    }
                }
                match found.len() {
                    0 if field.optional || field.default.is_some() => None,
                    0 => {
                        return Err(fail(
                            "no one_of source succeeded with an output".into(),
                            loc.clone(),
                        ));
                    }
                    1 => found.pop().map(|(_, v)| v),
                    _ => {
                        let ids: Vec<&str> =
                            found.iter().map(|(s, _)| s.from_task.as_str()).collect();
                        return Err(fail(
                            format!(
                                "one_of expects exactly one succeeded source, got {}",
                                ids.join(", ")
                            ),
                            loc.clone(),
                        ));
                    }
                }
            }
        };
        let Some(raw) = raw else { continue };
        let converted = convert_value(binding.convert(), raw)
            .map_err(|e| typed_failure(Some(&task.id), e, loc.clone(), None))?;
        obj.insert(name.clone(), converted);
    }
    defs.validate_typed(&input, &Value::Object(obj))
        .map_err(|mut e| {
            let loc = match e.path.split('/').nth(1) {
                Some(field) if !field.is_empty() => format!("/bindings/{field}"),
                _ => "/input_schema".to_string(),
            };
            e.path = format!("/input{}", e.path);
            typed_failure(Some(&task.id), e, loc, None)
        })
}

#[cfg(test)]
#[path = "tests/binding_tests.rs"]
mod tests;
