//! 입력 대기에 답을 받는 쓰기.
//!
//! 답·기한 초과는 task 레코드의 같은 대기 필드를 닫는 쓰기다. human_input task 는 답을 받는
//! 쓰기가 곧 회차의 완료다(대기 닫기·결과·종결 전이가 한 레코드 쓰기). 선언 대기는 대기만
//! 닫고 회차는 이어진다.

use serde_json::{Value, json};

use super::super::attempt::Completion;
use super::super::contract::FailureCode;
use super::super::input_wait::{
    self, ClosedWait, InputWait, Responder, WaitClosed, WaitSource, input_wait_expired,
};
use super::super::{Task, TaskCommand, TaskId, TaskResult, TaskState, placed};
use super::{TaskStore, WorkspaceId};
use crate::{AgentError, Result};

/// 답 요청의 내용. 선택지가 있는 대기는 `choice`(와 `comment`), 없는 대기는 `answer` 를 받는다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputAnswer {
    pub answer: Option<Value>,
    pub choice: Option<String>,
    pub comment: Option<String>,
}

/// 답 요청 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct AnswerRequest {
    pub wait_id: String,
    pub answer: InputAnswer,
    pub by: Responder,
    /// 답하는 쪽의 surface(있으면). 대기를 연 회차의 세션과 같으면 거절한다.
    pub caller_surface: Option<u32>,
}

/// 답을 받지 않은 이유.
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerRefusal {
    /// 그 wait id 의 대기가 열려 있지 않고 닫힌 기록도 없다.
    NotWaiting,
    /// 이미 답으로 닫혔다. 기록된 답과 응답자를 싣는다.
    AlreadyAnswered {
        answer: Option<Value>,
        by: Option<Responder>,
    },
    /// 답이 아닌 이유로 닫혔다. 이 요청이 기한 초과를 확정했으면 바뀐 task 를 함께 싣는다.
    WaitClosed {
        reason: WaitClosed,
        settled: Option<Box<Task>>,
    },
    /// 대기를 연 회차의 세션이 스스로 답했다.
    SelfAnswer,
    /// 선택지 밖의 값이거나 출력 타입과 맞지 않는다.
    InvalidAnswer(String),
}

impl AnswerRefusal {
    pub fn as_str(&self) -> &'static str {
        match self {
            AnswerRefusal::NotWaiting => "not_waiting",
            AnswerRefusal::AlreadyAnswered { .. } => "already_answered",
            AnswerRefusal::WaitClosed { .. } => "wait_closed",
            AnswerRefusal::SelfAnswer => "self_answer",
            AnswerRefusal::InvalidAnswer(_) => "invalid_answer",
        }
    }
}

/// [`TaskStore::answer_input`] 의 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum AnswerOutcome {
    Accepted {
        task: Box<Task>,
        /// 기록한 답.
        answer: Value,
    },
    Refused(AnswerRefusal),
}

impl TaskStore<'_> {
    /// 리프에서 읽은 한 회차의 대기만 바꾼다. 넘김은 마스터의 세션 표를 따른다.
    pub fn sync_remote_waits(
        &mut self,
        id: &TaskId,
        attempt_id: &str,
        mut waits: std::collections::BTreeMap<String, input_wait::RemoteWait>,
        now_ms: u64,
    ) -> Result<bool> {
        let Some((mut task, _)) = Self::locate(self.mem, id)? else {
            return Ok(false);
        };
        let Some(params) = placed::params_of(&task.command) else {
            return Ok(false);
        };
        let bundle = placed::is_bundle(params);
        let Some(attempt) = task
            .attempt
            .as_mut()
            .filter(|a| a.id == attempt_id && task.state == TaskState::Running)
        else {
            return Ok(false);
        };
        for (slot, q) in &mut waits {
            if let Some(wait) = &mut q.wait {
                wait.wait_id = input_wait::remote_wait_id(
                    attempt.number,
                    bundle.then_some(slot.as_str()),
                    &wait.wait_id,
                );
                wait.handoff = attempt
                    .remote_waits
                    .get(slot)
                    .and_then(|old| old.wait.as_ref())
                    .filter(|old| old.wait_id == wait.wait_id)
                    .and_then(|old| old.handoff.clone());
            }
        }
        if attempt.remote_waits == waits {
            return Ok(false);
        }
        attempt.remote_waits = waits;
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(true)
    }

    /// 답이 오는 동안 다음 회차나 다음 질문이 열렸으면 그대로 둔다.
    pub fn clear_remote_wait(
        &mut self,
        id: &TaskId,
        attempt_id: &str,
        wait_id: &str,
        now_ms: u64,
    ) -> Result<Task> {
        let (mut task, _) =
            Self::locate(self.mem, id)?.ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        if let Some(a) = task.attempt.as_mut().filter(|a| a.id == attempt_id) {
            let before = a.remote_waits.len();
            a.remote_waits
                .retain(|_, q| q.wait.as_ref().is_none_or(|w| w.wait_id != wait_id));
            if a.remote_waits.len() != before {
                task.checkpoint(now_ms);
                self.put(&task)?;
            }
        }
        Ok(task)
    }

    /// `request.wait_id` 대기에 답한다.
    pub fn answer_input(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        request: AnswerRequest,
        now_ms: u64,
    ) -> Result<AnswerOutcome> {
        let AnswerRequest {
            wait_id,
            answer,
            by,
            caller_surface,
        } = request;
        let wait_id = wait_id.as_str();
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        let refused = |r: AnswerRefusal| Ok(AnswerOutcome::Refused(r));
        let open = task
            .attempt
            .as_ref()
            .and_then(|a| a.input_wait.as_ref())
            .filter(|w| w.wait_id == wait_id && matches!(task.state, TaskState::Running))
            .cloned();
        let Some(wait) = open else {
            return refused(closed_refusal(&task, wait_id));
        };
        let attempt_id = task.attempt.as_ref().map(|a| a.id.clone());

        if input_wait_expired(&wait, now_ms) {
            if let Some(attempt) = task.attempt.as_mut() {
                input_wait::close(attempt, WaitClosed::InputTimeout, None, now_ms);
            }
            let completion = Completion::failed(attempt_id, timeout_message(&wait));
            let digest = completion.digest();
            let receipt = self.finish_running(task, completion, digest, now_ms)?;
            return refused(AnswerRefusal::WaitClosed {
                reason: WaitClosed::InputTimeout,
                settled: Some(Box::new(receipt.task)),
            });
        }
        let own_session = task
            .attempt
            .as_ref()
            .and_then(|a| a.agent.as_ref())
            .map(|l| l.surface_id);
        if caller_surface.is_some() && caller_surface == own_session {
            return refused(AnswerRefusal::SelfAnswer);
        }
        let value = match answer_value(&task, &wait, answer) {
            Ok(v) => v,
            Err(why) => return refused(AnswerRefusal::InvalidAnswer(why)),
        };
        if let Some(attempt) = task.attempt.as_mut() {
            input_wait::close(
                attempt,
                WaitClosed::Answered,
                Some((value.clone(), by)),
                now_ms,
            );
        }
        match wait.source {
            WaitSource::Node => {
                let completion = Completion::succeeded(
                    attempt_id,
                    TaskResult {
                        exit_code: None,
                        output: Some(value.clone()),
                        error: None,
                    },
                );
                let digest = completion.digest();
                let receipt = self.finish_running(task, completion, digest, now_ms)?;
                Ok(AnswerOutcome::Accepted {
                    task: Box::new(receipt.task),
                    answer: value,
                })
            }
            WaitSource::Declared => {
                task.checkpoint(now_ms);
                self.put(&task)?;
                Ok(AnswerOutcome::Accepted {
                    task: Box::new(task),
                    answer: value,
                })
            }
        }
    }
}

/// 기한 초과로 끝내는 실패 사유. 결과의 실패 코드가 이 문자열에서 읽힌다.
pub fn timeout_message(wait: &InputWait) -> String {
    FailureCode::InputTimeout.message(format!(
        "input wait {} got no answer before its deadline",
        wait.wait_id
    ))
}

/// 열려 있지 않은 wait id 에 대한 거절. 닫힌 기록이 있으면 그 이유로 가른다.
fn closed_refusal(task: &Task, wait_id: &str) -> AnswerRefusal {
    let closed: Option<&ClosedWait> = task
        .attempt
        .as_ref()
        .and_then(|a| a.input_waits_closed.iter().find(|c| c.wait_id == wait_id));
    match closed {
        Some(c) if c.closed == WaitClosed::Answered => AnswerRefusal::AlreadyAnswered {
            answer: c.answer.clone(),
            by: c.by.clone(),
        },
        Some(c) => AnswerRefusal::WaitClosed {
            reason: c.closed,
            settled: None,
        },
        None => AnswerRefusal::NotWaiting,
    }
}

/// 답 요청을 기록할 값으로 바꾼다. 선택지가 있으면 `{choice, comment?}`, 없으면 답 그대로다.
/// human_input task 의 답은 그 task 의 출력 타입으로 검사한다.
fn answer_value(
    task: &Task,
    wait: &InputWait,
    answer: InputAnswer,
) -> std::result::Result<Value, String> {
    let value = match (&wait.choices, answer) {
        (
            Some(choices),
            InputAnswer {
                answer: None,
                choice: Some(choice),
                comment,
            },
        ) => {
            if !choices.iter().any(|c| c.key == choice) {
                let keys: Vec<&str> = choices.iter().map(|c| c.key.as_str()).collect();
                return Err(format!(
                    "'{choice}' is not one of the choices ({})",
                    keys.join(", ")
                ));
            }
            match comment {
                Some(comment) => json!({"choice": choice, "comment": comment}),
                None => json!({"choice": choice}),
            }
        }
        (Some(_), _) => return Err("this wait takes a choice (and an optional comment)".into()),
        (
            None,
            InputAnswer {
                answer: Some(value),
                choice: None,
                comment: None,
            },
        ) => value,
        (None, _) => return Err("this wait takes an answer, not a choice or a comment".into()),
    };
    if matches!(task.command, TaskCommand::HumanInput { .. }) {
        let contract = &task.contract;
        let schema = contract.output_schema(&task.command);
        return contract
            .defs()
            .validate(&schema, &value)
            .map_err(|e| format!("the answer does not match the output type: {e}"));
    }
    Ok(value)
}

/// 실행 중인 task 가 입력 대기를 선언하는 요청.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclareRequest {
    /// 선언하는 회차 번호. 지금 회차가 아니면 거절한다.
    pub attempt: u32,
    /// run task 가 자식 환경으로 받은 회차 토큰. 있으면 task 레코드의 토큰과 대조한다. agent
    /// task 의 토큰은 메모리의 턴 표에 있어 호출자가 먼저 대조하고 `None` 을 준다.
    pub token: Option<String>,
    pub prompt: String,
    pub choices: Option<Vec<input_wait::InputChoice>>,
    pub timeout_ms: Option<u64>,
}

/// 선언을 받지 않은 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclareRefusal {
    /// task 가 Running 이 아니다.
    NotRunning,
    /// 선언의 회차·토큰이 지금 회차의 것이 아니다.
    StaleAttempt,
    /// 대기를 선언할 수 없는 종류다(agent·run 만 선언한다).
    UnsupportedKind,
    /// 같은 회차에 다른 내용의 대기가 이미 열려 있다.
    InputWaitOpen { wait_id: String },
    /// 내용이 비었거나 선택지·기한이 틀렸다.
    Invalid(String),
}

impl DeclareRefusal {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeclareRefusal::NotRunning => "not_running",
            DeclareRefusal::StaleAttempt => "stale_attempt",
            DeclareRefusal::UnsupportedKind => "unsupported_kind",
            DeclareRefusal::InputWaitOpen { .. } => "input_wait_open",
            DeclareRefusal::Invalid(_) => "invalid_wait",
        }
    }
}

/// [`TaskStore::declare_input`] 의 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum DeclareOutcome {
    /// 대기가 열려 있다. `opened` 가 거짓이면 같은 내용의 선언이 이미 열어 둔 대기다.
    Open {
        wait_id: String,
        opened: bool,
    },
    Refused(DeclareRefusal),
}

/// 기다리는 쪽이 읽는 대기의 지금 상태.
#[derive(Debug, Clone, PartialEq)]
pub enum WaitStatus {
    Open,
    Closed(ClosedWait),
    /// 열려 있지도 않고 닫힌 기록에도 없다(회차가 바뀌었거나 목록에서 밀려났다).
    Superseded,
}

/// `wait_id` 대기의 지금 상태. 열린 대기는 task 가 Running 일 때만 열린 것으로 본다.
pub fn wait_status(task: &Task, wait_id: &str) -> WaitStatus {
    let Some(attempt) = &task.attempt else {
        return WaitStatus::Superseded;
    };
    if matches!(task.state, TaskState::Running) && attempt.wait_named(wait_id).is_some() {
        return WaitStatus::Open;
    }
    match attempt
        .input_waits_closed
        .iter()
        .find(|c| c.wait_id == wait_id)
    {
        Some(closed) => WaitStatus::Closed(closed.clone()),
        None => WaitStatus::Superseded,
    }
}

impl TaskStore<'_> {
    /// Running 인 agent·run task 의 지금 회차에 입력 대기를 연다. 같은 내용의 대기가 이미 열려
    /// 있으면 그 대기를 돌려준다(응답을 받지 못한 선언의 재전송).
    pub fn declare_input(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        request: DeclareRequest,
        now_ms: u64,
    ) -> Result<DeclareOutcome> {
        let mut task = self
            .get(workspace_id, id)?
            .ok_or_else(|| AgentError::TaskNotFound(id.clone()))?;
        let refused = |r: DeclareRefusal| Ok(DeclareOutcome::Refused(r));
        if !matches!(
            task.command,
            TaskCommand::Agent { .. } | TaskCommand::Run { .. }
        ) {
            return refused(DeclareRefusal::UnsupportedKind);
        }
        if !matches!(task.state, TaskState::Running) {
            return refused(DeclareRefusal::NotRunning);
        }
        let token_ok = match (&request.token, &task.report_token) {
            (None, _) => true,
            (Some(given), Some(issued)) => {
                issued.attempt == request.attempt && issued.token == *given
            }
            (Some(_), None) => false,
        };
        let Some(attempt) = task
            .attempt
            .as_mut()
            .filter(|a| a.number == request.attempt && token_ok)
        else {
            return refused(DeclareRefusal::StaleAttempt);
        };
        if request.prompt.trim().is_empty() {
            return refused(DeclareRefusal::Invalid("the wait needs a prompt".into()));
        }
        if request.timeout_ms == Some(0) {
            return refused(DeclareRefusal::Invalid(
                "timeout_ms must be greater than 0".into(),
            ));
        }
        if let Some(choices) = &request.choices
            && let Err(why) = input_wait::check_choices(choices)
        {
            return refused(DeclareRefusal::Invalid(why));
        }
        if let Some(open) = &attempt.input_wait {
            let same = open.prompt == request.prompt && open.choices == request.choices;
            let wait_id = open.wait_id.clone();
            return if same {
                Ok(DeclareOutcome::Open {
                    wait_id,
                    opened: false,
                })
            } else {
                refused(DeclareRefusal::InputWaitOpen { wait_id })
            };
        }
        let wait_id = input_wait::open(
            attempt,
            WaitSource::Declared,
            request.prompt,
            request.choices,
            request.timeout_ms,
            now_ms,
        );
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(DeclareOutcome::Open {
            wait_id,
            opened: true,
        })
    }

    /// Running 인 task 의 열린 대기를 `reason` 으로 닫는다. 회차는 그대로 둔다. 닫을 대기가
    /// 없으면 쓰지 않고 `false` 다. 재시작 복원이 턴을 더 귀속할 수 없는 회차를 실패로 정리하기
    /// 전에 대기에 그 이유를 남기는 데 쓴다.
    pub fn close_input_wait(
        &mut self,
        workspace_id: WorkspaceId,
        id: &TaskId,
        reason: WaitClosed,
        now_ms: u64,
    ) -> Result<bool> {
        let Some(mut task) = self.get(workspace_id, id)? else {
            return Ok(false);
        };
        let Some(attempt) = task.attempt.as_mut().filter(|a| a.input_wait.is_some()) else {
            return Ok(false);
        };
        input_wait::close(attempt, reason, None, now_ms);
        task.checkpoint(now_ms);
        self.put(&task)?;
        Ok(true)
    }
}
