//! 입력을 실행 인자로 넘기는 자리(`input_mapping`) — 생성 시 검사와 실행 직전 해석.

use std::collections::BTreeMap;
use tasty_utils::local_path::LocalPathExt as _;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::super::agent::AgentSession;
use super::super::contract::{TaskContract, TaskFailure};
use super::super::types::{ResolvedSchema, TypeDefs, TypeKind, TypeSchema, TypedValue};
use super::super::{Task, TaskCommand, TaskId};
use super::{escape, input_failure, pointer_tokens, schema_at, typed_failure, value_at};

/// 검증된 입력을 실행 인자로 넘기는 자리. 지정하지 않은 자리에는 입력을 넣지 않는다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputMapping {
    /// run 전용. argv 끝에 순서대로 붙일 입력 위치. 각 값이 요소 하나다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgSource>,
    /// run 전용. 입력 전체를 JSON 한 문서(wire 형식)로 stdin 에 쓰고 닫는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stdin: bool,
    /// custom 전용. params 안의 JSON Pointer → 입력의 JSON Pointer. 타입을 유지해 넣는다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
    /// agent 전용. 입력 전체를 지시 뒤의 구조화된 입력 블록(JSON, wire 형식)으로 넣는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input_block: bool,
    /// wait_barrier 전용. 기다릴 barrier 이름을 담은 입력의 JSON Pointer(string). command 의
    /// `name` 과 함께 쓸 수 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// 새 agent 세션의 옵션 객체를 담은 입력의 JSON Pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_options: Option<String>,
}

/// run argv 요소 하나의 출처.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgSource {
    /// 입력의 JSON Pointer. string·enum·int64·boolean 값을 그대로 넣는다.
    Value(String),
    /// `{"file": <포인터>}`. 그 자리의 string 은 이미 있는 읽을 수 있는 파일의 경로이고, 실행
    /// 직전에 확인한 뒤 경로를 그대로 넣는다. Tasty 는 파일을 만들거나 지우지 않는다.
    File(FileArg),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileArg {
    pub file: String,
}

impl ArgSource {
    pub fn pointer(&self) -> &str {
        match self {
            ArgSource::Value(p) => p,
            ArgSource::File(f) => &f.file,
        }
    }
}

impl InputMapping {
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
            && !self.stdin
            && self.params.is_empty()
            && !self.input_block
            && self.barrier.is_none()
            && self.cwd.is_none()
            && self.session_options.is_none()
    }
}

/// 입력에서 만든 실행 인자.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResolvedExecution {
    /// run argv 끝에 붙인 요소.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// stdin 에 입력 전체를 썼는가.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stdin: bool,
    /// custom 에 실제로 넘긴 params.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// agent 에 실제로 보낸 지시(입력 블록 포함).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
    /// wait_barrier 가 입력에서 받은 barrier 이름.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub session_options: Map<String, Value>,
}

impl ResolvedExecution {
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
            && !self.stdin
            && self.params.is_none()
            && self.instruction.is_none()
            && self.barrier.is_none()
            && self.cwd.is_none()
            && self.session_options.is_empty()
    }
}

pub(super) fn check_mapping(
    task_id: &TaskId,
    defs: &TypeDefs,
    input: &TypeSchema,
    contract: &TaskContract,
    command: &TaskCommand,
    at: &str,
) -> Result<(), TaskFailure> {
    let mapping = contract.input_mapping.clone().unwrap_or_default();
    let loc = format!("{at}/input_mapping");
    let fail = |msg: String, l: String| input_failure(format!("task {task_id}: {msg}"), l);
    let kind = super::super::contract::command_kind(command);
    let is_run = matches!(command, TaskCommand::Run { .. });
    let is_custom = matches!(command, TaskCommand::Custom { .. });
    let is_agent = matches!(command, TaskCommand::Agent { .. });
    if let TaskCommand::WaitBarrier { name } = command {
        check_barrier_source(name.as_deref(), mapping.barrier.is_some(), at, &fail)?;
    } else if mapping.barrier.is_some() {
        return Err(fail(
            format!("input_mapping barrier applies to wait_barrier, not {kind}"),
            format!("{loc}/barrier"),
        ));
    }
    if mapping.input_block && !is_agent {
        return Err(fail(
            format!("input_mapping input_block applies to agent, not {kind}"),
            loc,
        ));
    }
    if (!mapping.args.is_empty() || mapping.stdin) && !is_run {
        return Err(fail(
            format!("input_mapping args/stdin apply to run, not {kind}"),
            loc,
        ));
    }
    if !mapping.params.is_empty() && !is_custom {
        return Err(fail(
            format!("input_mapping params apply to custom, not {kind}"),
            loc,
        ));
    }
    let input_is_unit = matches!(
        defs.resolve(input).map(|r| r.kind.clone()),
        Ok(TypeKind::Unit)
    );
    // `from_input` 세션은 입력을 세션 선택에 쓰므로 입력 블록 없이도 입력이 쓰인다.
    let selects_session = matches!(
        command,
        TaskCommand::Agent {
            session: AgentSession::FromInput { .. },
            ..
        }
    );
    if !input_is_unit
        && is_agent
        && !mapping.input_block
        && !selects_session
        && mapping.cwd.is_none()
        && mapping.session_options.is_none()
    {
        return Err(fail(
            "agent input requires input_mapping input_block, cwd, session_options or a from_input session".into(),
            loc,
        ));
    }
    if mapping.input_block && input_is_unit {
        return Err(fail(
            "input_mapping input_block needs a non-unit input".into(),
            format!("{loc}/input_block"),
        ));
    }
    if !input_is_unit && !is_run && !is_custom && !is_agent && mapping.barrier.is_none() {
        return Err(fail(
            format!("{kind} has no input mapping; its input_schema must be unit"),
            format!("{at}/input_schema"),
        ));
    }
    if mapping.stdin && input_is_unit {
        return Err(fail(
            "input_mapping stdin needs a non-unit input".into(),
            format!("{loc}/stdin"),
        ));
    }
    let present_at = |pointer: &str, l: String| -> Result<TypeSchema, TaskFailure> {
        let (s, may_be_absent) = schema_at(defs, input, pointer).map_err(|e| {
            let msg = format!("task {task_id}: input pointer '{pointer}': {e}");
            typed_failure(Some(task_id), e, l.clone(), Some(msg))
        })?;
        if may_be_absent {
            return Err(fail(
                format!(
                    "input pointer '{pointer}' may be absent; mapped inputs must always be present"
                ),
                l,
            ));
        }
        Ok(s)
    };
    for (i, source) in mapping.args.iter().enumerate() {
        let pointer = source.pointer();
        let l = format!("{loc}/args/{i}");
        let s = present_at(pointer, l.clone())?;
        let r = defs
            .resolve(&s)
            .map_err(|e| typed_failure(Some(task_id), e, l.clone(), None))?;
        if matches!(source, ArgSource::File(_)) {
            if !matches!(r.kind, TypeKind::String { .. }) || r.nullable {
                return Err(fail(
                    format!(
                        "file path at '{pointer}' is {}; a file path is a string",
                        s.describe()
                    ),
                    format!("{l}/file"),
                ));
            }
            continue;
        }
        let scalar = matches!(
            r.kind,
            TypeKind::String { .. } | TypeKind::Enum { .. } | TypeKind::Int64 | TypeKind::Boolean
        ) && !r.nullable;
        if !scalar {
            return Err(fail(
                format!(
                    "argv value at '{pointer}' is {}; argv takes string, enum, int64 or boolean (pass structured input through stdin)",
                    s.describe()
                ),
                l,
            ));
        }
    }
    if let Some(pointer) = &mapping.cwd {
        let l = format!("{loc}/cwd");
        if !matches!(
            command,
            TaskCommand::Run { cwd: None, .. }
                | TaskCommand::Agent {
                    session: AgentSession::New { cwd: None, .. },
                    ..
                }
        ) {
            return Err(fail(
                "cwd mapping requires run or a new agent session without a fixed cwd".into(),
                l,
            ));
        }
        let schema = present_at(pointer, l.clone())?;
        let r = defs
            .resolve(&schema)
            .map_err(|e| typed_failure(Some(task_id), e, l.clone(), None))?;
        if !matches!(r.kind, TypeKind::String { .. }) || r.nullable {
            return Err(fail(format!("cwd at '{pointer}' must be a string"), l));
        }
    }
    if let Some(pointer) = &mapping.session_options {
        let l = format!("{loc}/session_options");
        check_session_options_source(command).map_err(|msg| fail(msg.into(), l.clone()))?;
        let schema = present_at(pointer, l.clone())?;
        let r = defs
            .resolve(&schema)
            .map_err(|e| typed_failure(Some(task_id), e, l.clone(), None))?;
        check_session_options_type(&r, pointer).map_err(|msg| fail(msg, l))?;
    }
    if let Some(pointer) = &mapping.barrier {
        let l = format!("{loc}/barrier");
        let s = present_at(pointer, l.clone())?;
        let r = defs
            .resolve(&s)
            .map_err(|e| typed_failure(Some(task_id), e, l.clone(), None))?;
        if !matches!(r.kind, TypeKind::String { .. }) || r.nullable {
            return Err(fail(
                format!(
                    "barrier name at '{pointer}' is {}; a barrier name is a string",
                    s.describe()
                ),
                l,
            ));
        }
    }
    if let TaskCommand::Custom { params, .. } = command {
        for (param_ptr, input_ptr) in &mapping.params {
            let l = format!("{loc}/params/{}", escape(param_ptr));
            present_at(input_ptr, l.clone())?;
            let tokens = pointer_tokens(param_ptr).map_err(|m| fail(m, l.clone()))?;
            let Some((_, parent)) = tokens.split_last() else {
                return Err(fail(
                    "a params pointer must name a field, not the whole params".into(),
                    l,
                ));
            };
            let mut cur = params;
            for t in parent {
                cur = match cur.get(t.as_str()) {
                    Some(v) => v,
                    None => {
                        return Err(fail(
                            format!(
                                "params pointer '{param_ptr}': parent object is missing in params"
                            ),
                            l,
                        ));
                    }
                };
            }
            if !(cur.is_object() || (parent.is_empty() && cur.is_null())) {
                return Err(fail(
                    format!("params pointer '{param_ptr}': parent is not an object"),
                    l,
                ));
            }
        }
    }
    Ok(())
}

/// wait_barrier 의 이름 출처가 정확히 하나인지, 정적 이름이 barrier 이름 규칙에 맞는지 본다.
fn check_barrier_source(
    name: Option<&str>,
    from_input: bool,
    at: &str,
    fail: &dyn Fn(String, String) -> TaskFailure,
) -> Result<(), TaskFailure> {
    match (name, from_input) {
        (Some(_), true) => Err(fail(
            "wait_barrier takes its barrier name from command name or input_mapping barrier, not both"
                .into(),
            format!("{at}/input_mapping/barrier"),
        )),
        (None, false) => Err(fail(
            "wait_barrier needs a barrier name: set command name or input_mapping barrier".into(),
            format!("{at}/command"),
        )),
        (Some(n), false) => crate::barrier::check_barrier_name(n)
            .map_err(|e| fail(e.to_string(), format!("{at}/command/name"))),
        (None, true) => Ok(()),
    }
}

/// `path` 가 지금 읽을 수 있는 일반 파일인가. 상대 경로는 run 의 `cwd` 기준이며, `cwd` 가 없으면
/// 받지 않는다(Tasty 의 작업 디렉터리는 workflow 를 짜는 쪽이 알 수 없다). 내용은 읽지 않는다.
pub(super) fn check_readable_file(path: &str, cwd: Option<&std::path::Path>) -> Result<(), String> {
    let p = std::path::Path::new(path);
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(cwd) = cwd {
        cwd.join_local(p)
    } else {
        return Err("is a relative path but the run has no cwd".into());
    };
    let meta = std::fs::metadata(&full).map_err(|e| format!("cannot be read: {e}"))?;
    if !meta.is_file() {
        return Err("is not a regular file".into());
    }
    std::fs::File::open(&full)
        .map(|_| ())
        .map_err(|e| format!("cannot be read: {e}"))
}

fn check_session_options_source(command: &TaskCommand) -> Result<(), &'static str> {
    match command {
        TaskCommand::Agent {
            session: AgentSession::New { options: None, .. },
            ..
        } => Ok(()),
        TaskCommand::Agent {
            session: AgentSession::New { .. },
            ..
        } => Err("set session options or input_mapping session_options, not both"),
        _ => Err("input_mapping session_options requires a new agent session"),
    }
}

fn check_session_options_type(schema: &ResolvedSchema<'_>, pointer: &str) -> Result<(), String> {
    if schema.nullable || !matches!(schema.kind, TypeKind::Object { .. } | TypeKind::Json) {
        return Err(format!("session options at '{pointer}' must be an object"));
    }
    Ok(())
}

pub(super) fn resolve_execution(
    task: &Task,
    contract: &TaskContract,
    value: &TypedValue,
    base_params: Option<&Value>,
) -> Result<ResolvedExecution, TaskFailure> {
    let Some(mapping) = contract.input_mapping.as_ref().filter(|m| !m.is_empty()) else {
        return Ok(ResolvedExecution::default());
    };
    let internal = value.to_internal();
    let fail = |msg: String, loc: String| input_failure(format!("task {}: {msg}", task.id), loc);
    let mut out = ResolvedExecution {
        stdin: mapping.stdin,
        ..Default::default()
    };
    if let Some(pointer) = &mapping.cwd {
        let Some(Value::String(dir)) = value_at(&internal, pointer) else {
            return Err(fail(
                format!("cwd at '{pointer}' must be a string"),
                "/input_mapping/cwd".into(),
            ));
        };
        out.cwd = Some(dir.clone());
    }
    if let Some(pointer) = &mapping.session_options {
        let loc = "/input_mapping/session_options";
        check_session_options_source(&task.command).map_err(|msg| fail(msg.into(), loc.into()))?;
        let Some(Value::Object(options)) = internal.pointer(pointer) else {
            return Err(fail(
                format!("session options at '{pointer}' must be an object"),
                loc.into(),
            ));
        };
        out.session_options = options.clone();
    }
    let cwd = match &task.command {
        TaskCommand::Run { .. } if out.cwd.is_some() => {
            out.cwd.as_deref().map(std::path::Path::new)
        }
        TaskCommand::Run { cwd, .. } => cwd.as_deref(),
        _ => None,
    };
    for (i, source) in mapping.args.iter().enumerate() {
        let pointer = source.pointer();
        let loc = format!("/input_mapping/args/{i}");
        if matches!(source, ArgSource::File(_)) {
            let loc = format!("{loc}/file");
            let Some(Value::String(path)) = value_at(&internal, pointer) else {
                return Err(fail(
                    format!("file path at '{pointer}' is not a string"),
                    loc,
                ));
            };
            check_readable_file(path, cwd).map_err(|why| {
                fail(
                    format!("file '{path}' (from '{pointer}') {why}"),
                    loc.clone(),
                )
            })?;
            out.args.push(path.clone());
            continue;
        }
        let arg = match value_at(&internal, pointer) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Number(n)) if n.is_i64() => n.to_string(),
            other => {
                return Err(fail(
                    format!(
                        "argv value at '{pointer}' is not a string, int64 or boolean: {other:?}"
                    ),
                    loc,
                ));
            }
        };
        out.args.push(arg);
    }
    if !mapping.params.is_empty() {
        let mut params = base_params.cloned().unwrap_or(Value::Null);
        if params.is_null() {
            params = Value::Object(Map::new());
        }
        for (param_ptr, input_ptr) in &mapping.params {
            let loc = format!("/input_mapping/params/{}", escape(param_ptr));
            let v = value_at(&internal, input_ptr)
                .cloned()
                .ok_or_else(|| fail(format!("input has nothing at '{input_ptr}'"), loc.clone()))?;
            let tokens = pointer_tokens(param_ptr).map_err(|m| fail(m, loc.clone()))?;
            let Some((last, parent)) = tokens.split_last() else {
                return Err(fail("empty params pointer".into(), loc));
            };
            let mut cur = &mut params;
            for t in parent {
                cur = cur
                    .get_mut(t.as_str())
                    .ok_or_else(|| fail(format!("params has no '{t}'"), loc.clone()))?;
            }
            let Value::Object(m) = cur else {
                return Err(fail(
                    format!("params pointer '{param_ptr}': parent is not an object"),
                    loc,
                ));
            };
            m.insert(last.clone(), v);
        }
        out.params = Some(params);
    }
    if let Some(pointer) = &mapping.barrier {
        let loc = "/input_mapping/barrier".to_string();
        let name = match value_at(&internal, pointer) {
            Some(Value::String(s)) => s.clone(),
            other => {
                return Err(fail(
                    format!("barrier name at '{pointer}' is not a string: {other:?}"),
                    loc,
                ));
            }
        };
        crate::barrier::check_barrier_name(&name).map_err(|e| fail(e.to_string(), loc))?;
        out.barrier = Some(name);
    }
    if mapping.input_block
        && let TaskCommand::Agent { instruction, .. } = &task.command
    {
        out.instruction = Some(super::super::agent::compose_instruction(
            instruction,
            Some(&value.to_wire()),
        ));
    }
    Ok(out)
}
