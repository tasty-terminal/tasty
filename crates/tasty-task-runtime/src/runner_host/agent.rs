//! agent task 실행. provider 플러그인의 spawn·tell·state 를 재사용하고, 턴의 귀속과 결과는
//! [`crate::agent_turns`] 의 표로 판단한다. 사용자 프로세스를 끝내지 않고, 세션은 회차에 묶지
//! 못한 늦은 spawn 세션만 닫는다([`super::agent_spawn`]).
//!
//! 기존 세션에 보내는 지시는 저장된 handle 의 `pending_instruction` 으로 보냈는지를 가린다. 보내기 전에
//! 지시를 뺀 handle 을 저장하고, 실행되지 않았음이 확실할 때만 지시를 든 handle 로 되돌린다. 그래서 지시가
//! 든 handle 은 다시 켠 뒤 보내도 두 번 가지 않는다([`super::holdings::handle_resumes`]).

use serde_json::json;
use tasty_agent::runner::{DispatchHandle, PollOutcome};
use tasty_agent::task::FailureCode;
use tasty_agent::task::agent::{self, AgentLink, AgentSession};
use tasty_agent::{Task, TaskCommand, TaskStore};
use tasty_ipc::host_call::{InjectError, LateAnswer};
use tasty_memory::HOST_OWNER;

use super::late_answer::{DISPATCH_OUTCOME_UNKNOWN, LateTell};
use super::{HostExecutor, INJECTOR_UNINIT_MSG, LateCall, PluginCallError, now_ms};
use crate::agent_turns::{TurnBinding, TurnPoll, decide};

/// 회차 토큰. 회차 id 와 달리 예측할 수 없다.
fn new_attempt_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 지시를 보낸 회차의 handle. 다시 켜도 지시를 보내지 않는다.
fn told(handle: &DispatchHandle) -> DispatchHandle {
    let mut handle = handle.clone();
    if let DispatchHandle::AgentTurn {
        pending_instruction,
        ..
    } = &mut handle
    {
        *pending_instruction = None;
    }
    handle
}

impl HostExecutor {
    /// 새 세션은 spawn 으로 지시를 보내고 바로 회차에 묶는다. 기존 세션은 handle 에 지시를 담아
    /// 두고 poll 에서 세션이 비었을 때 보낸다.
    pub(super) fn dispatch_agent(&mut self, task: &Task) -> Result<DispatchHandle, String> {
        let TaskCommand::Agent {
            provider,
            session,
            instruction,
            timeout_ms,
        } = &task.command
        else {
            return Err("dispatch_agent: not an agent task".into());
        };
        let unavailable = |detail: String| FailureCode::AgentUnavailable.message(detail);
        // 생성 뒤 플러그인이 비활성화·제거됐을 수 있어 실행 직전에 다시 판정한다.
        agent::check_provider(provider).map_err(unavailable)?;
        let contract = &task.contract;
        // dispatch 는 Running 전이 직전이다. 이 실행이 만들 회차가 턴의 회차다.
        let attempt_id = super::dispatch_attempt(task);
        let needs_submission = agent::needs_submission(contract, &task.command);
        let attempt_token = new_attempt_token();
        let mut text = task
            .input_snapshot
            .as_ref()
            .and_then(|s| s.execution.instruction.clone())
            .unwrap_or_else(|| instruction.clone());
        if needs_submission {
            let schema = serde_json::to_value(contract.output_schema(&task.command))
                .map_err(|e| unavailable(e.to_string()))?;
            text.push_str("\n\n");
            text.push_str(&agent::submission_instructions(
                &task.id,
                &attempt_id,
                &attempt_token,
                &schema,
            ));
        }
        if let Some(addr) =
            super::report::report_address(task, tasty_agent::task::report::ReportSource::Agent)
        {
            text.push_str("\n\n");
            text.push_str(&agent::report_line(&addr.to_env_value()));
        }
        text.push_str("\n\n");
        text.push_str(&agent::input_instructions(
            &task.id,
            &attempt_id,
            &attempt_token,
        ));
        text.push_str("\n\n");
        text.push_str(&agent::attempt_marker_line(&attempt_token));
        let deadline_ms = timeout_ms.map(|t| now_ms().saturating_add(t));
        // 회차 기록·제출·턴 표는 task 기록의 workspace 를 쓴다. 새 세션은 지금의 workflow workspace 에
        // 뜬다.
        let handle = |surface_id: u32, pending: Option<String>| DispatchHandle::AgentTurn {
            workspace_id: task.workspace_id,
            task_id: task.id.clone(),
            attempt_id: attempt_id.clone(),
            provider: provider.clone(),
            surface_id,
            needs_submission,
            deadline_ms,
            pending_instruction: pending,
            attempt_token: attempt_token.clone(),
        };
        match session {
            AgentSession::Existing { surface_id } => Ok(handle(*surface_id, Some(text))),
            AgentSession::FromInput {
                pointer,
                close_when_done,
            } => {
                let input = task
                    .input_snapshot
                    .as_ref()
                    .map(|s| s.value.to_internal())
                    .unwrap_or_default();
                let surface =
                    agent::session_from_input(&input, pointer, provider).map_err(unavailable)?;
                if *close_when_done {
                    self.closing.wanted.insert(task.id.clone());
                }
                if self.provider_state(provider, surface).as_deref() == Some("exited") {
                    return Err(unavailable(format!(
                        "session from_input: surface {surface} is closed"
                    )));
                }
                Ok(handle(surface, Some(text)))
            }
            AgentSession::New {
                parent_surface,
                cwd,
                options,
                close_when_done,
            } => {
                if *close_when_done {
                    self.closing.wanted.insert(task.id.clone());
                }
                let workspace_id = match self
                    .ctx
                    .workflow_workspace
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    0 => {
                        return Err(unavailable(
                            "the workflow workspace of this host is not ready".into(),
                        ));
                    }
                    id => id,
                };
                let mut params = json!({
                    "workspace": workspace_id.to_string(),
                    "prompt": text,
                });
                // 부모 surface 가 없으면 이 task 의 실행을 외부 부모로 준다.
                match parent_surface {
                    Some(surface) => params["surface"] = json!(surface),
                    None => params["parent_external"] = json!(agent::task_parent(task)),
                }
                if let Some(cwd) = cwd {
                    params["cwd"] = json!(cwd);
                }
                let options = options.as_ref().or_else(|| {
                    task.input_snapshot
                        .as_ref()
                        .map(|snapshot| &snapshot.execution.session_options)
                });
                if let Some(options) = options.filter(|options| !options.is_empty()) {
                    params["options"] = json!(options);
                }
                let method = format!("{provider}.spawn");
                let inj = self
                    .ctx
                    .host_ipc
                    .get()
                    .ok_or_else(|| unavailable(format!("{method}: {INJECTOR_UNINIT_MSG}")))?
                    .clone();
                let binding = TurnBinding::new(
                    task.id.clone(),
                    attempt_id.clone(),
                    provider.clone(),
                    attempt_token.clone(),
                    true,
                );
                Ok(self.start_agent_spawn(task, &inj, method, params, binding, handle(0, None)))
            }
        }
    }

    pub(super) fn poll_agent(&mut self, handle: &DispatchHandle) -> PollOutcome {
        let DispatchHandle::AgentTurn {
            workspace_id,
            task_id,
            attempt_id,
            provider,
            surface_id,
            needs_submission,
            deadline_ms,
            pending_instruction,
            ..
        } = handle
        else {
            return PollOutcome::Failed("poll_agent: not an agent handle".into());
        };
        let now = now_ms();
        if let Some(outcome) = self.poll_late_tell(handle, now) {
            return outcome;
        }
        let state = self.provider_state(provider, *surface_id);
        let binding = match self.ctx.agent_turns.find(task_id) {
            Some((_, b)) if b.attempt == *attempt_id => b,
            Some(_) => return PollOutcome::Failed("agent turn bound to another attempt".into()),
            None => {
                let Some(text) = pending_instruction else {
                    // 묶음이 사라졌다(재시작 등). 이 회차의 턴을 귀속할 수 없다.
                    return PollOutcome::Failed(
                        FailureCode::AgentUnavailable.message("the turn binding was lost"),
                    );
                };
                return self.send_pending(handle, text, state.as_deref(), now);
            }
        };
        match decide(
            &binding,
            *surface_id,
            *needs_submission,
            state.as_deref(),
            now,
            *deadline_ms,
        ) {
            TurnPoll::Active { awaiting_input } => {
                if let Some(since) =
                    self.ctx
                        .agent_turns
                        .note_awaiting(task_id, awaiting_input, now)
                {
                    self.record_link(
                        *workspace_id,
                        task_id,
                        attempt_id,
                        provider,
                        *surface_id,
                        since,
                    );
                }
                PollOutcome::Active
            }
            TurnPoll::AwaitingAnswer {
                wait_id,
                turn_ended,
            } => self.poll_answer(handle, &wait_id, turn_ended, state.as_deref(), now),
            TurnPoll::Done(r) => PollOutcome::Done(r),
            TurnPoll::Failed(e) => PollOutcome::Failed(e),
        }
    }

    /// 회차가 선언한 입력 대기를 본다. 답이 기록됐고, 대기를 선언한 턴이 끝났고, 세션이 비었으면
    /// 새 표지로 다음 턴을 열고 답을 보낸다. 그 전에는 기다린다(턴 기한은 멈춰 있다). 답이 아닌
    /// 이유로 닫힌 대기는 task 를 끝내는 쓰기가 닫은 것이라 다음 tick 이 정리한다.
    fn poll_answer(
        &mut self,
        handle: &DispatchHandle,
        wait_id: &str,
        turn_ended: bool,
        state: Option<&str>,
        now: u64,
    ) -> PollOutcome {
        let DispatchHandle::AgentTurn {
            workspace_id,
            task_id,
            provider,
            surface_id,
            ..
        } = handle
        else {
            return PollOutcome::Active;
        };
        if state == Some("exited") {
            return PollOutcome::Failed(FailureCode::AgentExited.message(format!(
                "surface {surface_id} exited while the task waited for input"
            )));
        }
        let (ws, id) = (*workspace_id, task_id.clone());
        let task = self
            .ctx
            .with_memory(move |mem| TaskStore::new(mem, HOST_OWNER).get(ws, &id));
        let answer = match task {
            Ok(Some(task)) => match tasty_agent::task::wait_status(&task, wait_id) {
                tasty_agent::task::WaitStatus::Closed(closed)
                    if closed.closed == tasty_agent::task::input_wait::WaitClosed::Answered =>
                {
                    closed.answer.unwrap_or(serde_json::Value::Null)
                }
                _ => return PollOutcome::Active,
            },
            Ok(None) => return PollOutcome::Active,
            Err(e) => {
                tracing::warn!("agent task {task_id}: read the input wait: {e}");
                return PollOutcome::Active;
            }
        };
        // 종료 보고에는 표지가 없다. 대기를 선언한 턴의 종료를 본 뒤에만 다음 턴을 연다.
        if !turn_ended || state != Some("idle") || self.ctx.host_going_off() {
            return PollOutcome::Active;
        }
        let marker = new_attempt_token();
        if !self.ctx.agent_turns.open_next_turn(task_id, &marker, now) {
            return PollOutcome::Active;
        }
        let text = format!(
            "{}\n\n{}",
            agent::answer_message(wait_id, &answer),
            agent::attempt_marker_line(&marker)
        );
        let method = format!("{provider}.tell");
        match self.ctx.dispatch_plugin_keeping_late_answer(
            &method,
            json!({ "surface_id": surface_id, "message": text }),
        ) {
            Ok(_) => PollOutcome::Active,
            Err(LateCall::Pending(late)) => {
                self.park_late_tell(handle, &method, late, told(handle));
                PollOutcome::Active
            }
            // 답은 가지 않았다. 위에서 보내지 않은 때와 같이 실패로 저장하지 않는다.
            Err(LateCall::Failed(PluginCallError::Inject(e)))
                if e.refused_at_shutdown() && self.ctx.host_going_off() =>
            {
                tracing::info!("agent task {task_id}: {method}: {e}; the answer was not sent");
                PollOutcome::Active
            }
            Err(LateCall::Failed(e)) => {
                self.ctx.agent_turns.release(task_id);
                PollOutcome::Failed(FailureCode::AgentUnavailable.message(format!("{method}: {e}")))
            }
        }
    }

    /// 기존 세션이 비었으면 회차에 묶고 지시를 보낸다. 다른 회차가 묶었거나 세션이 바쁘면
    /// 다음 poll 에서 다시 본다.
    fn send_pending(
        &mut self,
        handle: &DispatchHandle,
        text: &str,
        state: Option<&str>,
        now: u64,
    ) -> PollOutcome {
        let DispatchHandle::AgentTurn {
            task_id,
            attempt_id,
            provider,
            surface_id,
            deadline_ms,
            attempt_token,
            ..
        } = handle
        else {
            return PollOutcome::Active;
        };
        match state {
            Some("exited") => {
                return PollOutcome::Failed(FailureCode::AgentExited.message(format!(
                    "surface {surface_id} exited before the instruction was sent"
                )));
            }
            // 보내도 거절된다. 저장된 handle 에 지시가 남아 다시 켠 뒤 보낸다. 상태 조회도 거절돼
            // 상태를 모를 수 있고, 기한은 다시 켠 뒤에 본다.
            _ if self.ctx.host_going_off() => return PollOutcome::Active,
            // 꺼진 동안 기한이 지났을 수 있다. 바로 시간 초과가 될 지시는 보내지 않는다.
            Some("idle") if deadline_ms.is_some_and(|d| now >= d) => {
                return PollOutcome::Failed(
                    FailureCode::TimedOut
                        .message("the instruction was not sent before the deadline"),
                );
            }
            Some("idle") => {}
            // 사용자의 턴이 진행 중이거나 입력을 기다린다. 끼어들지 않는다.
            _ => {
                if deadline_ms.is_some_and(|d| now >= d) {
                    return PollOutcome::Failed(
                        FailureCode::TimedOut.message("the session never became idle"),
                    );
                }
                return PollOutcome::Active;
            }
        }
        let binding = TurnBinding::new(
            task_id.clone(),
            attempt_id.clone(),
            provider.clone(),
            attempt_token.clone(),
            false,
        );
        if self.ctx.agent_turns.bind(*surface_id, binding).is_err() {
            return PollOutcome::Active;
        }
        // 보낸 뒤에 저장하면 그 사이 꺼진 호스트가 다시 켠 뒤 같은 지시를 또 보낸다. 저장하지 못했으면
        // 보내지 않고 다음 poll 에서 다시 본다.
        self.store_turn(&told(handle));
        if self.unsaved_handles.contains_key(task_id) {
            self.put_back_unsent(handle);
            return PollOutcome::Active;
        }
        self.closing.take_over(task_id, *surface_id);
        let method = format!("{provider}.tell");
        let sent = self.ctx.dispatch_plugin_keeping_late_answer(
            &method,
            json!({ "surface_id": surface_id, "message": text }),
        );
        match sent {
            Ok(_) => {}
            // 시작했지만 상한 안에 답이 없다. 지시가 이미 전달됐을 수 있어 다시 보내지 않고 늦은
            // 응답을 기다린다. 묶음은 남겨 그 사이 시작한 이 회차의 턴을 받는다.
            Err(LateCall::Pending(late)) => {
                self.park_late_tell(handle, &method, late, handle.clone());
                return PollOutcome::Active;
            }
            // 큐에서 기다리다 만료된 지시는 전달되지 않았다. 묶음을 풀고 다음 poll 에서 다시 본다.
            Err(LateCall::Failed(PluginCallError::Inject(e @ InjectError::Expired(_)))) => {
                self.put_back_unsent(handle);
                if deadline_ms.is_some_and(|d| now >= d) {
                    return PollOutcome::Failed(
                        FailureCode::TimedOut.message(format!("{method}: {e}")),
                    );
                }
                tracing::warn!("agent task {task_id}: {method}: {e}; sending it again later");
                return PollOutcome::Active;
            }
            // 꺼지는 호스트가 실행하지 않고 거절했다. 지시를 든 handle 을 남겨 다시 켠 뒤 보낸다.
            Err(LateCall::Failed(PluginCallError::Inject(e))) if e.refused_at_shutdown() => {
                self.put_back_unsent(handle);
                tracing::info!(
                    "agent task {task_id}: {method}: {e}; sending it after the next start"
                );
                return PollOutcome::Active;
            }
            Err(LateCall::Failed(e)) => {
                self.ctx.agent_turns.release(task_id);
                return PollOutcome::Failed(
                    FailureCode::AgentUnavailable.message(format!("{method}: {e}")),
                );
            }
        }
        self.held_turns.insert(task_id.clone());
        self.note_told(handle, now);
        PollOutcome::Active
    }

    /// 회차의 `AgentTurn` 을 저장한다.
    fn store_turn(&mut self, turn: &DispatchHandle) {
        let DispatchHandle::AgentTurn {
            workspace_id,
            task_id,
            attempt_id,
            ..
        } = turn
        else {
            return;
        };
        self.persist_handle(*workspace_id, task_id, turn, Some(attempt_id));
    }

    /// 실행되지 않은 tell 의 턴 묶음을 풀고 `turn` 을 저장한다. 첫 지시면 `turn` 에 지시가 들어 있어 다음
    /// poll 이나 다시 켠 뒤에 보낸다.
    fn put_back_unsent(&mut self, turn: &DispatchHandle) {
        let DispatchHandle::AgentTurn { task_id, .. } = turn else {
            return;
        };
        self.ctx.agent_turns.release(task_id);
        self.held_turns.remove(task_id);
        self.closing.give_back(task_id);
        self.store_turn(turn);
    }

    /// 지시를 보낸 회차의 세션 연결을 기록한다.
    fn note_told(&self, handle: &DispatchHandle, now: u64) {
        let DispatchHandle::AgentTurn {
            workspace_id,
            task_id,
            attempt_id,
            provider,
            surface_id,
            ..
        } = handle
        else {
            return;
        };
        if let Some(since) = self.ctx.agent_turns.note_awaiting(task_id, false, now) {
            self.record_link(
                *workspace_id,
                task_id,
                attempt_id,
                provider,
                *surface_id,
                since,
            );
        }
    }

    /// 상한을 넘긴 tell 의 응답 통로를 보관한다. 저장 handle 은 응답을 기다리는 요청으로 바꿔
    /// 재시작 뒤에는 다시 보내지 않고 결과 불명으로 끝나게 한다. 늦은 응답이 실행하지 않은 거절이면
    /// `if_not_run` 을 저장한다.
    fn park_late_tell(
        &mut self,
        handle: &DispatchHandle,
        method: &str,
        late: LateAnswer,
        if_not_run: DispatchHandle,
    ) {
        let DispatchHandle::AgentTurn {
            workspace_id,
            task_id,
            attempt_id,
            ..
        } = handle
        else {
            return;
        };
        tracing::warn!(
            "agent task {task_id}: {method} started but did not answer within {:?}; \
             waiting for its late answer instead of sending it again",
            late.timeout()
        );
        self.held_turns.insert(task_id.clone());
        let late = LateTell {
            answer: late,
            if_not_run,
        };
        self.late.tells.insert(task_id.clone(), late);
        let waiting = DispatchHandle::AwaitDispatchAnswer {
            workspace_id: *workspace_id,
            task_id: task_id.clone(),
            ipc_method: method.to_string(),
        };
        self.persist_handle(*workspace_id, task_id, &waiting, Some(attempt_id));
    }

    /// 늦은 tell 응답을 기다리는 중이면 그 결과. 기다리는 tell 이 없거나 전달됐으면 `None` 이고
    /// 턴 판단을 이어 간다.
    fn poll_late_tell(&mut self, handle: &DispatchHandle, now: u64) -> Option<PollOutcome> {
        let DispatchHandle::AgentTurn {
            task_id,
            provider,
            deadline_ms,
            ..
        } = handle
        else {
            return None;
        };
        let method = format!("{provider}.tell");
        let Some(answer) = self.late.tells.get(task_id)?.answer.try_take() else {
            if deadline_ms.is_some_and(|d| now >= d) {
                return Some(PollOutcome::Failed(
                    FailureCode::TimedOut
                        .message(format!("{method} did not answer before the deadline")),
                ));
            }
            return Some(PollOutcome::Active);
        };
        let late = self.late.tells.remove(task_id)?;
        match answer {
            Ok(_) => {
                tracing::info!("agent task {task_id}: {method} answered late");
                self.store_turn(&told(handle));
                self.note_told(handle, now);
                None
            }
            Err(InjectError::Disconnected) => Some(PollOutcome::Lost(format!(
                "{DISPATCH_OUTCOME_UNKNOWN}: '{method}' started but its answer channel closed \
                 without an answer; check whether the session received the instruction before \
                 retrying"
            ))),
            // 기다리던 요청을 꺼지는 호스트가 실행하지 않고 거절했다. 결과 불명으로 남기지 않는다.
            Err(e) if e.refused_at_shutdown() && self.ctx.host_going_off() => {
                tracing::info!("agent task {task_id}: {method}: {e}; it was not sent");
                self.put_back_unsent(&late.if_not_run);
                Some(PollOutcome::Active)
            }
            // 저장된 응답 대기가 남아 다시 켜면 결과 불명으로 끝난다.
            Err(_) if self.ctx.host_going_off() => Some(PollOutcome::Active),
            Err(e) => {
                self.ctx.agent_turns.release(task_id);
                Some(PollOutcome::Failed(
                    FailureCode::AgentUnavailable.message(format!("{method}: {e}")),
                ))
            }
        }
    }

    /// `<provider>.state` 의 상태. 조회하지 못하면 `None` 이다(턴 판단은 보고로 한다).
    fn provider_state(&self, provider: &str, surface_id: u32) -> Option<String> {
        let method = format!("{provider}.state");
        match self
            .ctx
            .dispatch_plugin(&method, json!({ "surface_id": surface_id }))
        {
            Ok(v) => v.get("state").and_then(|s| s.as_str()).map(str::to_string),
            Err(e) => {
                tracing::debug!("agent task {method} s{surface_id}: {e}");
                None
            }
        }
    }

    fn record_link(
        &self,
        workspace_id: u32,
        task_id: &tasty_agent::TaskId,
        attempt_id: &str,
        provider: &str,
        surface_id: u32,
        awaiting_input_since: Option<u64>,
    ) {
        let link = AgentLink {
            provider: provider.to_string(),
            surface_id,
            awaiting_input_since,
        };
        let (id, attempt) = (task_id.clone(), attempt_id.to_string());
        let res = self.ctx.with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER).set_agent_link(
                workspace_id,
                &id,
                &attempt,
                link.clone(),
            )
        });
        if let Err(e) = res {
            tracing::warn!("agent task {task_id}: record session link: {e}");
        }
    }
}

#[cfg(test)]
#[path = "tests/agent_tests.rs"]
mod tests;
