//! 회차 안의 입력 대기와 그 답.
//!
//! 대기는 회차 레코드의 `input_wait` 하나이고, 닫히면 `input_waits_closed` 로 옮긴다. 닫는
//! 쓰기는 답·취소·기한 초과·회차 종결이며 writer 순서로 하나만 이긴다. 기한은 닫는 쓰기가
//! 그 순간의 시각으로 [`input_wait_expired`] 하나로 판정한다.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::attempt::TaskAttempt;
use super::types::{FieldSchema, TypeKind, TypeSchema};

/// 회차가 보관하는 닫힌 대기 수. 넘으면 오래된 것부터 버린다.
pub const CLOSED_WAITS_KEPT: usize = 16;

/// 선택지 하나. `key` 가 답의 값이고 `label` 은 표시용이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputChoice {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// 대기를 연 쪽.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitSource {
    /// 실행 중인 agent·run task 가 선언했다.
    Declared,
    /// human_input task 자체다.
    Node,
}

impl WaitSource {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitSource::Declared => "declared",
            WaitSource::Node => "node",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffReason {
    NoSession,
    Timeout,
    HandedOver,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub reason: HandoffReason,
    pub role: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Responder>,
}

/// 열려 있는 대기.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputWait {
    pub wait_id: String,
    pub source: WaitSource,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<InputChoice>>,
    pub opened_at: u64,
    /// 답을 받는 기한(Unix epoch ms). 없으면 기한이 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Handoff>,
}

/// 네트워크에 맡긴 자리의 질문. provider 질문은 그 머신의 세션에서만 답한다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteWait {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<InputWait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_since: Option<u64>,
    /// 마스터가 자기 머신에 맡겼을 때만 묻는 세션의 번호를 보관한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<u32>,
}

impl TaskAttempt {
    /// 실행 하나를 대표하는 질문. 같은 시각이면 자리 이름 순이다.
    fn first_remote(&self) -> Option<(&String, &RemoteWait)> {
        self.remote_waits
            .iter()
            .min_by_key(|(_, q)| q.wait.as_ref().map(|w| w.opened_at).or(q.provider_since))
    }

    pub fn question_wait(&self) -> Option<&InputWait> {
        self.input_wait
            .as_ref()
            .or_else(|| self.first_remote()?.1.wait.as_ref())
    }

    pub fn wait_named(&self, id: &str) -> Option<&InputWait> {
        self.input_wait
            .iter()
            .chain(self.remote_waits.values().filter_map(|q| q.wait.as_ref()))
            .find(|w| w.wait_id == id)
    }

    pub fn provider_since(&self) -> Option<u64> {
        self.agent
            .as_ref()
            .and_then(|a| a.awaiting_input_since)
            .or_else(|| self.first_remote()?.1.provider_since)
    }
}

/// 대기가 닫힌 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitClosed {
    Answered,
    Cancelled,
    InputTimeout,
    AttemptEnded,
    HostRestart,
}

impl WaitClosed {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitClosed::Answered => "answered",
            WaitClosed::Cancelled => "cancelled",
            WaitClosed::InputTimeout => "input_timeout",
            WaitClosed::AttemptEnded => "attempt_ended",
            WaitClosed::HostRestart => "host_restart",
        }
    }
}

/// 답한 쪽. 승인 기능의 응답자와 같은 모양이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Responder {
    User,
    Agent { id: String },
}

/// 닫힌 대기. 답으로 닫혔으면 답과 응답자를 함께 둔다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClosedWait {
    pub wait_id: String,
    pub closed: WaitClosed,
    pub closed_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Responder>,
}

/// 대기의 기한이 `now_ms` 에 지났는가. 대기를 닫는 모든 쓰기와 조회가 이 판정 하나를 쓴다.
pub fn input_wait_expired(wait: &InputWait, now_ms: u64) -> bool {
    wait.deadline_ms.is_some_and(|deadline| now_ms >= deadline)
}

/// `attempt_number` 회차의 `seq` 번째 대기 id.
pub fn wait_id(attempt_number: u32, seq: u32) -> String {
    format!("{attempt_number}.{seq}")
}

/// 리프가 새 실행에서 같은 대기 id를 다시 쓰므로 맡긴 회차로 구분한다.
pub fn remote_wait_id(number: u32, slot: Option<&str>, leaf: &str) -> String {
    match slot {
        Some(slot) => format!("{number}:{slot}/{leaf}"),
        None => format!("{number}:{leaf}"),
    }
}

/// 현재 회차의 대기만 리프의 자리와 대기 id로 되돌린다. 자리 이름에는 `/`도 들어간다.
pub fn leaf_wait_id(number: u32, bundle: bool, id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix(&format!("{number}:"))?;
    let (slot, leaf) = if bundle {
        rest.rsplit_once('/').filter(|(slot, _)| !slot.is_empty())?
    } else {
        (super::placed::REMOTE_TASK, rest)
    };
    let (attempt, seq) = leaf.split_once('.')?;
    let positive = |part: &str| {
        matches!(part.as_bytes().first(), Some(b'1'..=b'9')) && part.parse::<u32>().is_ok()
    };
    (positive(attempt) && positive(seq)).then_some((slot, leaf))
}

/// 회차에 새 대기를 연다. 열려 있던 대기는 호출 전에 닫혀 있어야 한다.
pub fn open(
    attempt: &mut TaskAttempt,
    source: WaitSource,
    prompt: String,
    choices: Option<Vec<InputChoice>>,
    timeout_ms: Option<u64>,
    now_ms: u64,
) -> String {
    attempt.input_waits_opened += 1;
    let id = wait_id(attempt.number, attempt.input_waits_opened);
    attempt.input_wait = Some(InputWait {
        wait_id: id.clone(),
        source,
        prompt,
        choices,
        opened_at: now_ms,
        handoff: None,
        deadline_ms: timeout_ms.map(|t| now_ms.saturating_add(t)),
    });
    id
}

/// 열린 대기를 `closed` 로 닫아 닫힌 목록에 옮긴다. 열린 대기가 없으면 아무것도 하지 않는다.
pub fn close(
    attempt: &mut TaskAttempt,
    closed: WaitClosed,
    answer: Option<(Value, Responder)>,
    now_ms: u64,
) {
    let Some(wait) = attempt.input_wait.take() else {
        return;
    };
    let (answer, by) = answer.map_or((None, None), |(a, by)| (Some(a), Some(by)));
    attempt.input_waits_closed.push(ClosedWait {
        wait_id: wait.wait_id,
        closed,
        closed_at: now_ms,
        answer,
        by,
    });
    let extra = attempt
        .input_waits_closed
        .len()
        .saturating_sub(CLOSED_WAITS_KEPT);
    attempt.input_waits_closed.drain(..extra);
}

/// 회차가 끝나며 열린 대기를 닫는다. 기한이 지났으면 `input_timeout`, 아니면 `otherwise` 다.
pub fn close_on_end(attempt: &mut TaskAttempt, otherwise: WaitClosed, now_ms: u64) {
    attempt.remote_waits.clear();
    let Some(wait) = &attempt.input_wait else {
        return;
    };
    let closed = if input_wait_expired(wait, now_ms) {
        WaitClosed::InputTimeout
    } else {
        otherwise
    };
    close(attempt, closed, None, now_ms);
}

/// 선택지가 있는 대기의 답 타입: `{"choice": <key enum>, "comment": string?}`.
pub fn choice_output_schema(choices: &[InputChoice]) -> TypeSchema {
    let field = |schema: TypeSchema, optional: bool| FieldSchema {
        schema,
        optional,
        default: None,
    };
    let values = choices.iter().map(|c| c.key.clone()).collect();
    TypeSchema::new(TypeKind::Object {
        fields: [
            (
                "choice".to_string(),
                field(TypeSchema::new(TypeKind::Enum { values }), false),
            ),
            ("comment".to_string(), field(TypeSchema::string(), true)),
        ]
        .into_iter()
        .collect(),
    })
}

/// 선택지 목록의 형식 검사. 비어 있지 않고 key 가 서로 달라야 한다.
pub fn check_choices(choices: &[InputChoice]) -> Result<(), String> {
    if choices.is_empty() {
        return Err("choices must not be empty; omit it for a free-form answer".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for choice in choices {
        if choice.key.is_empty() {
            return Err("a choice key must not be empty".into());
        }
        if !seen.insert(choice.key.as_str()) {
            return Err(format!("duplicate choice key '{}'", choice.key));
        }
    }
    Ok(())
}

/// 조회에 싣는 입력 대기 표시. Running 인 task 가 기다리는 것이 있을 때만 있다.
///
/// 출처는 열린 대기 필드(`declared`·`node`)와 agent 세션의 입력 대기(`provider`)다. 대기 필드에는
/// 기다리는 내용과 바로 붙여 쓸 답 명령(`answer_command`)을 싣는다. `provider` 는 사람이 세션에
/// 직접 답하므로 명령이 없다. `deadline_passed` 는 기한이 지났는데 아직 아무 쓰기도 닫지 않은 대기다.
pub fn awaiting_view(task: &super::Task, now_ms: u64) -> Option<Value> {
    if !matches!(task.state, super::TaskState::Running) {
        return None;
    }
    let attempt = task.attempt.as_ref()?;
    if let Some(wait) = attempt.question_wait() {
        let mut view = json!({
            "source": wait.source.as_str(),
            "prompt": wait.prompt,
            "since": wait.opened_at,
            "wait_id": wait.wait_id,
            "answer_command": answer_command(task, wait),
        });
        if let Some(handoff) = &wait.handoff {
            view["handoff"] = json!(handoff);
        }
        if let Some(choices) = &wait.choices {
            view["choices"] = json!(choices);
        }
        if let Some(deadline) = wait.deadline_ms {
            view["deadline_ms"] = json!(deadline);
            view["deadline_passed"] = json!(input_wait_expired(wait, now_ms));
        }
        return Some(view);
    }
    let since = attempt.provider_since()?;
    Some(json!({"source": "provider", "since": since}))
}

/// 이 task 가 지금 묻고 있는 질문의 이름. 같은 실행 안에서 질문마다 다르고, 묻는 동안 바뀌지 않는다.
/// Running 이 아니거나 기다리는 것이 없으면 없다. [`awaiting_view`] 와 같은 때에 있다.
pub fn question_key(task: &super::Task) -> Option<String> {
    if !matches!(task.state, super::TaskState::Running) {
        return None;
    }
    let attempt = task.attempt.as_ref()?;
    if let Some(wait) = attempt.question_wait() {
        return Some(wait.wait_id.clone());
    }
    let since = attempt.provider_since()?;
    if let Some((slot, _)) = attempt.first_remote() {
        return Some(format!("provider:{}:{slot}:{since}", attempt.number));
    }
    Some(format!("provider:{}:{since}", attempt.number))
}

/// 열린 질문 하나의 보기. `awaiting_input` 은 [`awaiting_view`] 그대로다. 이 머신의 세션이 물으면
/// `surface_id` 를 싣는다. 기다리는 것이 없으면 없다.
pub fn question_view(task: &super::Task, now_ms: u64) -> Option<Value> {
    let mut view = json!({
        "run_id": task.id,
        "workspace_id": task.workspace_id,
        "name": task.name,
        "awaiting_input": awaiting_view(task, now_ms)?,
    });
    let attempt = task.attempt.as_ref()?;
    let surface = attempt
        .agent
        .as_ref()
        .map(|a| a.surface_id)
        .or_else(|| attempt.first_remote()?.1.surface_id);
    if let Some(surface) = surface {
        view["surface_id"] = json!(surface);
    }
    Some(view)
}

/// 대기에 답하는 CLI 한 줄. 답 자리는 선택지 key 목록이나 `<answer>` 로 남긴다.
pub fn answer_command(task: &super::Task, wait: &InputWait) -> String {
    let answer = match &wait.choices {
        Some(choices) => {
            let keys: Vec<&str> = choices.iter().map(|c| c.key.as_str()).collect();
            format!("--choice <{}>", keys.join("|"))
        }
        None => "--text <answer>".to_string(),
    };
    format!(
        "tasty agent task-answer --id {} --wait-id {} {answer}",
        shell_word(&task.id),
        shell_word(&wait.wait_id)
    )
}

pub fn handoff_command(task: &super::Task, wait: &InputWait) -> String {
    format!(
        "tasty agent task-handoff --id {} --wait-id {} --reason <reason>",
        shell_word(&task.id),
        shell_word(&wait.wait_id)
    )
}

/// 셸에 그대로 붙일 수 있는 단어. 안전한 문자만이면 그대로, 아니면 작은따옴표로 감싼다.
fn shell_word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:/@#".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// run task 의 자식이 입력 대기를 선언할 주소를 받는 환경 변수.
pub const INPUT_ENV: &str = "TASTY_TASK_INPUT";

/// 선언이 찾아갈 회차. [`INPUT_ENV`] 값의 형식은 `<task 실행 id>.<회차>.<토큰>` 이다. report 주소는
/// 한 칸이 더 있어 서로의 자리에 넣으면 해석되지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputAddress {
    pub task_id: super::TaskId,
    pub attempt: u32,
    pub token: String,
}

impl InputAddress {
    pub fn to_env_value(&self) -> String {
        format!("{}.{}.{}", self.task_id, self.attempt, self.token)
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        let bad = || format!("{INPUT_ENV} value is not <task run id>.<attempt>.<token>");
        let parts: Vec<&str> = value.trim().split('.').collect();
        let [task_id, attempt, token] = parts[..] else {
            return Err(bad());
        };
        if task_id.is_empty() || token.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            task_id: task_id.to_string(),
            attempt: attempt.parse().map_err(|_| bad())?,
            token: token.to_string(),
        })
    }
}
