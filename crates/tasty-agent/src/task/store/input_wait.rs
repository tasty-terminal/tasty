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
use super::super::{Task, TaskCommand, TaskId, TaskResult, TaskState};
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
        settled: Option<(Box<Task>, Vec<Task>)>,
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
        /// 이 답으로 상태가 바뀐 다른 task.
        transitioned: Vec<Task>,
        /// 기록한 답.
        answer: Value,
    },
    Refused(AnswerRefusal),
}

impl TaskStore<'_> {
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
            let receipt = self.finish_running(workspace_id, task, completion, digest, now_ms)?;
            return refused(AnswerRefusal::WaitClosed {
                reason: WaitClosed::InputTimeout,
                settled: Some((Box::new(receipt.task), receipt.transitioned)),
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
                let receipt =
                    self.finish_running(workspace_id, task, completion, digest, now_ms)?;
                Ok(AnswerOutcome::Accepted {
                    task: Box::new(receipt.task),
                    transitioned: receipt.transitioned,
                    answer: value,
                })
            }
            WaitSource::Declared => {
                self.put(&task)?;
                Ok(AnswerOutcome::Accepted {
                    task: Box::new(task),
                    transitioned: Vec::new(),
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
    if matches!(task.command, TaskCommand::HumanInput { .. })
        && let Some(contract) = &task.contract
    {
        let schema = contract.output_schema(&task.command);
        return contract
            .defs()
            .validate(&schema, &value)
            .map_err(|e| format!("the answer does not match the output type: {e}"));
    }
    Ok(value)
}
