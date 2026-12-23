//! 1급 Agent task 의 실행 대상과 회차별 세션 연결.
//!
//! 호스트가 provider 중립 계약을 소유한다. provider 의 플러그인은 기존 spawn·tell·state 와
//! 턴 종료 보고로 실행과 관측을 맡고, 결과 검증과 종결은 호스트가 한다.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// 결과 수집을 지원하는 provider 인지 판정한다. provider 는 IPC namespace 이름이며, 그 namespace 를
/// 소유한 설치 플러그인이 활성이면 자격이 있다. 턴 보고는 `agent.task_turn_report` 가 보고하는
/// 플러그인이 그 provider namespace 를 소유하는지 따로 확인하므로, 다른 provider 의 보고는
/// 여기서 막을 필요가 없다. 플러그인 프로세스가 아직 준비되지 않았어도 자격은 같다(첫 호출이
/// 프로세스를 띄운다). 자격이 없으면 원인(소유자 없음·비활성·표 미발행)을 구분한 문구를 돌려준다.
pub fn check_provider(provider: &str) -> Result<(), String> {
    use tasty_utils::plugin_namespaces::{Lookup, lookup};
    let reason = match lookup(provider) {
        Lookup::Owner(owner) if !owner.enabled => format!(
            "plugin '{}' that owns the '{provider}' namespace is disabled",
            owner.plugin_id
        ),
        Lookup::Owner(_) => return Ok(()),
        Lookup::NoOwner => format!("no installed plugin owns the '{provider}' namespace"),
        Lookup::NotPublished => "plugin information is not loaded yet".to_string(),
    };
    Err(format!(
        "agent provider '{provider}' does not support result collection: {reason}"
    ))
}

/// v1 생성 경로가 agent task 를 거절하는 문구.
pub const AGENT_NEEDS_CONTRACT: &str =
    "agent tasks need contract_version 2; submit them with agent.task_graph_submit";

/// agent 가 일할 세션.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentSession {
    /// provider 의 spawn 으로 새 세션을 연다. 새 surface 는 `parent_surface` 의 자식이 된다.
    /// `parent_surface` 를 생략하면 surface 가 아니라 이 task 의 실행이 부모다([`task_parent`]).
    New {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_surface: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        /// provider 의 spawn 에 그대로 넘기는 옵션 객체.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_options"
        )]
        options: Option<Map<String, Value>>,
        /// task 가 끝나면(성공·실패·취소) 이 task 가 연 세션을 닫는다. 닫히는 세션은 다른 task 가
        /// 이어 쓰거나 값으로 읽을 수 없다.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        close_when_done: bool,
    },
    /// 이미 떠 있는 세션(surface)에 지시를 보낸다.
    Existing { surface_id: u32 },
    /// 다른 agent task 가 쓴 세션에 지시를 보낸다. surface 는 dispatch 때 그 task 의 마지막 회차
    /// 기록에서 읽는다([`session_of`]).
    FromTask { task: String },
    /// 입력 값에 든 세션에 지시를 보낸다. `pointer` 는 입력 안에서 세션 값
    /// (`{provider, surface_id}`, [`session_schema`])이 있는 위치다. 세션 값은 binding 이 다른 task 의
    /// 세션(`read: session`)이나 앞 job 의 결과 문서에서 가져온다.
    FromInput { pointer: String },
}

fn deserialize_options<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Map<String, Value>>, D::Error> {
    // 필드 생략은 default 가 처리한다. 명시한 값은 객체여야 한다.
    Map::deserialize(deserializer).map(Some)
}

/// 부모 surface 없이 여는 세션의 부모 키. task 실행 기록은 그 실행(`run:<task 실행 id>`), workflow
/// 실행의 task 는 그 실행(`run:<실행 id>`)이고, 실행 밖의 task 는 task 자신(`task:<task id>`)이다.
/// 호스트는 이 키를 surface 가 없는 외부 부모로 다뤄, 같은 실행이 연 세션들이 한 부모 아래 모인다.
pub fn task_parent(task: &super::Task) -> String {
    let run = match &task.run {
        Some(_) => Some(task.id.as_str()),
        None => super::workflow::run::run_of(task),
    };
    parent_key(run, &task.id)
}

pub(crate) fn parent_key(run: Option<&str>, task_id: &str) -> String {
    match run {
        Some(run) => format!("run:{run}"),
        None => format!("task:{task_id}"),
    }
}

/// 세션 값의 타입. agent task 가 쓴 세션을 다른 task 가 값으로 받을 때의 모양이다.
pub fn session_schema() -> super::types::TypeSchema {
    use super::types::{FieldSchema, TypeKind, TypeSchema};
    let field = |schema| FieldSchema {
        schema,
        optional: false,
        default: None,
    };
    TypeSchema::new(TypeKind::Object {
        fields: [
            (report::PROVIDER.to_string(), field(TypeSchema::string())),
            (report::SURFACE_ID.to_string(), field(TypeSchema::int64())),
        ]
        .into(),
    })
}

/// agent task 의 마지막 회차가 쓴 세션을 값으로 낸다. 세션에 닿지 못한 task 는 `None` 이다.
/// 값은 Tasty 가 그 task 에 연결한 surface 하나뿐이고, 세션이 따로 연 것은 담지 않는다.
pub fn session_value(task: &super::Task) -> Option<serde_json::Value> {
    let super::TaskCommand::Agent { provider, .. } = &task.command else {
        return None;
    };
    session_of(task).map(
        |surface| serde_json::json!({ report::PROVIDER: provider, report::SURFACE_ID: surface }),
    )
}

/// 입력에서 읽은 세션 값의 surface. provider 가 이 task 의 것과 다르면 오류다.
pub fn session_from_input(
    input: &serde_json::Value,
    pointer: &str,
    provider: &str,
) -> Result<u32, String> {
    let value = if pointer.is_empty() {
        Some(input)
    } else {
        input.pointer(pointer)
    }
    .ok_or_else(|| format!("session from_input: the input has nothing at '{pointer}'"))?;
    let found = value.get(report::PROVIDER).and_then(|p| p.as_str());
    if found != Some(provider) {
        return Err(format!(
            "session from_input: the session belongs to provider '{}', not '{provider}'",
            found.unwrap_or("?")
        ));
    }
    value
        .get(report::SURFACE_ID)
        .and_then(serde_json::Value::as_u64)
        .and_then(|s| u32::try_from(s).ok())
        .filter(|s| *s != 0)
        .ok_or_else(|| "session from_input: the session value has no surface_id".to_string())
}

/// `from_input` 세션의 pointer 를 생성 때 검사한다. 입력 타입의 그 위치가 세션 값이어야 한다.
pub(crate) fn check_session_input(
    contract: &super::TaskContract,
    session: &AgentSession,
) -> Result<(), String> {
    let AgentSession::FromInput { pointer } = session else {
        return Ok(());
    };
    let defs = contract.defs();
    let (found, may_be_absent) =
        super::binding::schema_at(&defs, &contract.input_schema(), pointer)
            .map_err(|e| format!("session from_input '{pointer}': {e}"))?;
    if may_be_absent {
        return Err(format!(
            "session from_input '{pointer}': the input value may be absent there"
        ));
    }
    super::types::check_assignable(
        &defs,
        &found,
        &super::types::TypeDefs::default(),
        &session_schema(),
    )
    .map_err(|e| format!("session from_input '{pointer}' is not a session value: {e}"))
}

/// agent task 의 마지막 회차가 쓴 세션(surface). 회차의 세션 연결이 먼저이고, 없으면 결과 원본의
/// 실행 보고를 본다. 세션에 닿지 못한 task(대기 중, spawn 실패 등)는 `None` 이다.
pub fn session_of(task: &super::Task) -> Option<u32> {
    if !matches!(task.command, super::TaskCommand::Agent { .. }) {
        return None;
    }
    let linked = task
        .attempt
        .as_ref()
        .and_then(|a| a.agent.as_ref())
        .map(|l| l.surface_id);
    let reported = || {
        task.typed_result
            .as_ref()
            .and_then(|r| r.raw.execution.as_ref())
            .and_then(|e| e.get(report::SURFACE_ID))
            .and_then(serde_json::Value::as_u64)
            .and_then(|s| u32::try_from(s).ok())
    };
    linked.or_else(reported).filter(|s| *s != 0)
}

/// task 가 끝날 때 자기가 연 세션을 닫는가(`close_when_done`).
pub fn closes_session(task: &super::Task) -> bool {
    command_closes_session(&task.command)
}

pub(crate) fn command_closes_session(command: &super::TaskCommand) -> bool {
    matches!(
        command,
        super::TaskCommand::Agent {
            session: AgentSession::New {
                close_when_done: true,
                ..
            },
            ..
        }
    )
}

/// `from_task` 세션의 source 를 제출 때 검사한다. source 는 같은 provider 의 다른 agent task 여야 한다.
pub(crate) fn check_session_source(
    task: &super::Task,
    source: Option<&super::Task>,
) -> Result<(), String> {
    let super::TaskCommand::Agent {
        provider,
        session: AgentSession::FromTask { task: source_id },
        ..
    } = &task.command
    else {
        return Ok(());
    };
    if *source_id == task.id {
        return Err("session from_task must name another task".into());
    }
    let Some(source) = source else {
        return Ok(());
    };
    if closes_session(source) {
        return Err(format!(
            "session from_task {source_id} closes its session when it ends (close_when_done)"
        ));
    }
    match &source.command {
        super::TaskCommand::Agent { provider: p, .. } if p == provider => Ok(()),
        super::TaskCommand::Agent { provider: p, .. } => Err(format!(
            "session from_task {source_id} runs provider '{p}', not '{provider}'"
        )),
        _ => Err(format!(
            "session from_task {source_id} is not an agent task"
        )),
    }
}

/// v2 회차가 연결된 agent 세션과 입력 대기 상태.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLink {
    pub provider: String,
    pub surface_id: u32,
    /// 세션이 사용자 입력(승인 등)을 기다리기 시작한 시각. 기다리지 않으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_input_since: Option<u64>,
}

/// agent 출력 확정에 쓰는 실행 보고(`TaskResult.output`)의 필드.
pub mod report {
    /// 턴의 최종 답변(string). provider 가 보고한 마지막 assistant 메시지다.
    pub const FINAL_ANSWER: &str = "final_answer";
    /// 같은 회차에 명시 제출한 구조화 결과(wire 형식).
    pub const SUBMITTED: &str = "submitted";
    pub const PROVIDER: &str = "provider";
    pub const SURFACE_ID: &str = "surface_id";
    /// 결과 없이 끝난 회차에서 `final_answer` 를 [`super::ANSWER_EXCERPT_CHARS`] 로 자른 경우 true.
    pub const FINAL_ANSWER_TRUNCATED: &str = "final_answer_truncated";
}

/// 결과 없이 끝난 회차의 기록에 남기는 마지막 답의 최대 문자 수. 진단용 발췌라 출력 크기
/// 상한(256KiB)보다 훨씬 작게 둔다.
pub const ANSWER_EXCERPT_CHARS: usize = 2000;

/// 마지막 답의 앞부분 발췌와 잘렸는지 여부.
pub fn answer_excerpt(answer: &str) -> (String, bool) {
    match answer.char_indices().nth(ANSWER_EXCERPT_CHARS) {
        Some((cut, _)) => (answer[..cut].to_string(), true),
        None => (answer.to_string(), false),
    }
}

/// 생성 시 agent command 를 검사한다.
pub(crate) fn check_command(
    provider: &str,
    instruction: &str,
    timeout_ms: Option<u64>,
) -> Result<(), String> {
    check_provider(provider)?;
    if instruction.trim().is_empty() {
        return Err("agent instruction must not be empty".into());
    }
    if timeout_ms == Some(0) {
        return Err("agent timeout_ms must be positive".into());
    }
    Ok(())
}

/// 출력 타입이 명시 제출을 요구하는가. string 출력(기본)은 최종 답변으로 채울 수 있고,
/// 그 밖의 타입은 같은 회차의 제출이 있어야 한다. 후처리가 있으면 후처리가 출력을 만든다.
pub fn needs_submission(contract: &super::TaskContract, command: &super::TaskCommand) -> bool {
    if contract.postprocess.is_some() {
        return false;
    }
    let schema = contract.output_schema(command);
    !matches!(
        contract.defs().resolve(&schema).map(|r| r.kind.clone()),
        Ok(super::types::TypeKind::String { .. })
    )
}

/// 실행 보고에서 출력 후보와 그 출처를 고른다. 명시 제출이 최종 답변보다 우선하고, 제출이
/// 필요한 출력이면 최종 답변은 후보가 아니다(기록용 발췌일 뿐이다).
pub(crate) fn candidate(
    report: Option<&serde_json::Value>,
    needs_submission: bool,
) -> Option<(serde_json::Value, &'static str)> {
    let report = report?;
    if let Some(v) = report.get(report::SUBMITTED) {
        return Some((v.clone(), "agent.submitted"));
    }
    if needs_submission {
        return None;
    }
    report
        .get(report::FINAL_ANSWER)
        .filter(|v| v.is_string())
        .map(|v| (v.clone(), "agent.final_answer"))
}

/// 지시 끝에 붙이는 회차 표지의 앞부분. provider 플러그인이 프롬프트에서 같은 앞부분으로 토큰을
/// 찾는다. 계약 값은 `tasty_plugin_protocol::task_turn::ATTEMPT_MARKER_PREFIX`이고, 이 크레이트는
/// 계층 규칙상 protocol에 의존하지 않아 같은 값을 둔다. 루트 패키지의 시험이 두 값을 대조한다.
pub const ATTEMPT_MARKER_PREFIX: &str = "[tasty-task-attempt:";

/// 지시의 마지막 줄. 세션이 받은 프롬프트가 이 회차의 지시인지 가리는 데 쓴다.
pub fn attempt_marker_line(attempt_token: &str) -> String {
    format!("Tasty task attempt marker (no action needed): {ATTEMPT_MARKER_PREFIX}{attempt_token}]")
}

/// 지시에 붙이는 입력 대기 안내. 사람의 답이 필요하면 이 명령으로 묻고 턴을 끝낸다.
pub fn input_instructions(
    workspace_id: u32,
    task_id: &str,
    attempt_id: &str,
    token: &str,
) -> String {
    format!(
        "If you need a person's answer before you can finish, ask with:\n  \
         tasty agent task-await-input --workspace {workspace_id} --id '{task_id}' \
         --attempt-id '{attempt_id}' --token {token} --prompt '<question>' [--choice KEY[=LABEL]]...\n\
         Then end your turn without a result. The answer arrives as your next prompt."
    )
}

/// 답을 받은 회차의 다음 턴에 보내는 지시의 머리. 답은 JSON 그대로 싣는다.
pub fn answer_message(wait_id: &str, answer: &serde_json::Value) -> String {
    let body = serde_json::to_string_pretty(answer).unwrap_or_else(|_| answer.to_string());
    format!(
        "Answer to the input you asked for (wait {wait_id}):\n```json\n{body}\n```\n\
         Continue the task with this answer."
    )
}

/// 입력 블록의 머리말. 세션이 지시와 입력을 구별할 수 있게 고정 문구로 둔다.
pub const INPUT_BLOCK_HEADER: &str = "Task input (JSON):";

/// 세션에 보낼 지시. 입력이 있으면 지시 뒤에 JSON 블록으로 붙인다. 값은 다시 해석하지 않는다.
pub fn compose_instruction(instruction: &str, input: Option<&serde_json::Value>) -> String {
    match input {
        Some(v) => {
            let block = serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string());
            format!("{instruction}\n\n{INPUT_BLOCK_HEADER}\n```json\n{block}\n```")
        }
        None => instruction.to_string(),
    }
}

/// agent task 회차의 세부 단계(`executing`·`awaiting_input`). 후처리 단계는
/// [`super::Task::postprocess_phase`] 가 맡는다. agent task 가 Running 이 아니면 없다.
pub fn phase(task: &super::Task) -> Option<&'static str> {
    if !matches!(task.command, super::TaskCommand::Agent { .. })
        || !matches!(task.state, super::TaskState::Running)
    {
        return None;
    }
    let awaiting = task
        .attempt
        .as_ref()
        .and_then(|a| a.agent.as_ref())
        .is_some_and(|l| l.awaiting_input_since.is_some());
    Some(if awaiting {
        "awaiting_input"
    } else {
        "executing"
    })
}

/// 회차 지시문에 붙이는 report 안내 한 줄. 사용법 전문은 붙이지 않고 그것을 출력하는 명령과
/// 이 회차의 주소만 준다.
pub fn report_line(address: &str) -> String {
    format!(
        "If you need to record notes in this task's report, run `tasty agent report usage` to read how. Report address: {address}"
    )
}

/// string 이 아닌 출력을 요구하는 회차에 붙이는 제출 안내. 세션은 이 명령으로 결과를 낸다.
pub fn submission_instructions(
    workspace_id: u32,
    task_id: &str,
    attempt_id: &str,
    attempt_token: &str,
    output_schema: &serde_json::Value,
) -> String {
    let schema = serde_json::to_string(output_schema).unwrap_or_default();
    format!(
        "When you have finished, submit your result before ending your turn:\n\
         tasty agent task-submit --workspace {workspace_id} --id '{task_id}' --attempt-id '{attempt_id}' --token '{attempt_token}' --output '<JSON>'\n\
         The result must be JSON of this Tasty type: {schema}\n\
         If the command reports a type error, fix the JSON and submit again."
    )
}
