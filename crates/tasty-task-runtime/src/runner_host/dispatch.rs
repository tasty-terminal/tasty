//! 회차 시작: 실행 인자 준비와 command 종류별 dispatch.

use serde_json::json;
use tasty_agent::runner::DispatchHandle;
use tasty_agent::{
    ReducerStrategy, Task, TaskCommand, TaskResult, TypedReducerInput, reduce_typed,
};
use tasty_ipc::host_call::InjectError;

use super::{HostExecutor, LateCall, PluginCallError, dispatch_attempt, now_ms, typed_inputs};

/// 회차 시작의 실패. 실행되지 않았음이 확실한 실패만 다음 tick 에 다시 시작한다.
#[derive(Debug)]
pub(crate) enum DispatchFailure {
    /// 회차를 실패로 끝낸다.
    Permanent(String),
    /// 요청이 실행되지 않았음이 확실하다. 회차를 시작하지 않은 채 Ready 로 두고 다시 시도한다.
    NothingRan(String),
    /// 시작한다고 적기 전에 task 가 끝났거나 다른 회차가 됐다. 아무것도 실행하지 않았다.
    Ended,
}

impl From<String> for DispatchFailure {
    fn from(e: String) -> Self {
        DispatchFailure::Permanent(e)
    }
}

impl From<&str> for DispatchFailure {
    fn from(e: &str) -> Self {
        DispatchFailure::Permanent(e.to_string())
    }
}

/// reduce 실행이 입력으로 받은 레코드.
fn run_records(task: &Task) -> Result<Vec<TypedReducerInput>, String> {
    let input = task
        .input_snapshot
        .as_ref()
        .map(|s| s.value.to_internal())
        .unwrap_or_default();
    TypedReducerInput::from_records(&input[tasty_agent::task::task_run::REDUCE_RECORDS])
}

impl HostExecutor {
    pub(super) fn dispatch_command(
        &mut self,
        task: &Task,
    ) -> Result<DispatchHandle, DispatchFailure> {
        match &task.command {
            TaskCommand::Reduce { strategy, .. } => {
                let records = run_records(task)?;
                if matches!(strategy, ReducerStrategy::Custom { .. }) {
                    return Ok(self.start_reduce_shell(task, strategy, records)?);
                }
                // 남은 전략은 셸을 부르지 않는다.
                let value = reduce_typed(
                    strategy,
                    &records,
                    task.contract.merge_conflict(),
                    |_, _| Err(std::io::Error::other("this strategy runs no shell")),
                )?;
                Ok(DispatchHandle::ReduceImmediate(TaskResult {
                    exit_code: None,
                    output: Some(value),
                    error: None,
                }))
            }
            TaskCommand::Run { command, cwd, .. } => {
                if command.is_empty() {
                    return Err("Run: empty command".into());
                }
                self.start_supervised(task, command, cwd.as_deref())
            }
            TaskCommand::Custom {
                ipc_method,
                params,
                poll,
            } => {
                let params = typed_inputs::custom_params(task, params);
                if ipc_method == tasty_agent::task::placed::RUN_METHOD {
                    return self
                        .place_on_network(task, params)
                        .map_err(DispatchFailure::Permanent);
                }
                let started_ms = now_ms();
                // IPC를 먼저 실행한 뒤 완료 전략을 해석한다. 전략 해석 실패가 이미 실행한 요청을 되돌리지는 않는다.
                // 시작한 뒤 응답 대기 상한을 넘긴 요청은 다시 보내지 않고 늦은 응답을 기다린다.
                let value = match self
                    .ctx
                    .dispatch_plugin_keeping_late_answer(ipc_method, params.clone())
                {
                    Ok(v) => v,
                    Err(LateCall::Pending(late)) => {
                        return Ok(
                            self.park_late_answer(task, ipc_method, params, late, started_ms)
                        );
                    }
                    // 큐에서 기다리다 만료된 요청은 실행되지 않았다. 다음 tick 에 같은 요청을 다시 건다.
                    Err(LateCall::Failed(PluginCallError::Inject(e @ InjectError::Expired(_)))) => {
                        return Err(DispatchFailure::NothingRan(format!(
                            "Custom '{ipc_method}': {e}"
                        )));
                    }
                    Err(LateCall::Failed(e)) => {
                        return Err(format!("Custom '{ipc_method}': {e}").into());
                    }
                };
                Ok(self.custom_after_answer(
                    task,
                    ipc_method,
                    &params,
                    poll.as_deref(),
                    value,
                    now_ms(),
                )?)
            }
            TaskCommand::Agent { .. } => Ok(self.dispatch_agent(task)?),
            // 아무것도 띄우지 않고 쓰지도 않는다. 대기는 Running 전이 쓰기가 연다. 여기의 wait id·
            // 기한은 그 쓰기가 만들 값의 예상이고, 판정은 러너가 레코드로 한다.
            TaskCommand::HumanInput { timeout_ms, .. } => {
                let now = now_ms();
                let number = task.attempt.as_ref().map_or(1, |a| a.number + 1);
                Ok(DispatchHandle::AwaitAnswer {
                    wait_id: tasty_agent::task::input_wait::wait_id(number, 1),
                    deadline_ms: timeout_ms.map(|t| now.saturating_add(t)),
                })
            }
            TaskCommand::WaitBarrier { .. } => Ok(DispatchHandle::BarrierPoll {
                name: task
                    .barrier_name()
                    .ok_or("WaitBarrier: no barrier name")?
                    .to_string(),
            }),
        }
    }

    /// Custom 요청의 응답을 받은 뒤 완료 전략에 따라 handle 을 만든다. 늦은 응답도 이 경로로 잇는다.
    /// poll 기한은 `deadline_base_ms` 부터 잰다. 늦은 응답이면 요청을 처음 보낸 시각이라 기다린 시간도 기한에 든다.
    pub(super) fn custom_after_answer(
        &mut self,
        task: &Task,
        ipc_method: &str,
        params: &serde_json::Value,
        poll: Option<&tasty_agent::PollSpecRef>,
        value: serde_json::Value,
        deadline_base_ms: u64,
    ) -> Result<DispatchHandle, String> {
        // 완료를 따로 기다리는 custom 이면 이 응답은 접수 응답이라 결과와 따로 남긴다.
        if poll.is_some() || self.ctx.completion.default_for_method(ipc_method).is_some() {
            self.record_accepted(task, &value);
        }
        use tasty_agent::PollSpecRef;
        let spec: tasty_agent::PollSpec = match poll {
            Some(PollSpecRef::Inline(spec)) => spec.clone(),
            Some(PollSpecRef::Named { strategy }) => {
                let strat = self.ctx.completion.named(strategy).map_err(|e| {
                    format!("Custom '{ipc_method}' poll strategy '{strategy}': {e}")
                })?;
                match strat.kind {
                    crate::completion::CompletionKind::Poll(spec) => spec,
                    crate::completion::CompletionKind::Push {
                        notify_via,
                        timeout_ms,
                    } => {
                        return self.dispatch_push_strategy(
                            task,
                            ipc_method,
                            params,
                            strat.id.as_str(),
                            &notify_via,
                            timeout_ms,
                        );
                    }
                }
            }
            None => match self.ctx.completion.default_for_method(ipc_method) {
                Some(strat) => match strat.kind {
                    crate::completion::CompletionKind::Poll(spec) => spec,
                    crate::completion::CompletionKind::Push {
                        notify_via,
                        timeout_ms,
                    } => {
                        return self.dispatch_push_strategy(
                            task,
                            ipc_method,
                            params,
                            strat.id.as_str(),
                            &notify_via,
                            timeout_ms,
                        );
                    }
                },
                None => {
                    return Ok(DispatchHandle::CustomImmediate(TaskResult {
                        exit_code: Some(0),
                        output: Some(value),
                        error: None,
                    }));
                }
            },
        };
        let spec = &spec;
        // 같은 poll 인자를 매핑하면 응답값이 요청값을 덮는다.
        let mut poll_params = serde_json::Map::new();
        for (req_key, poll_key) in &spec.map_from_request {
            if let Some(v) = params.get(req_key) {
                poll_params.insert(poll_key.clone(), v.clone());
            }
        }
        for (resp_key, poll_key) in &spec.map_from_response {
            if let Some(v) = value.get(resp_key) {
                poll_params.insert(poll_key.clone(), v.clone());
            }
        }
        let deadline_ms = spec.timeout_ms.map(|t| deadline_base_ms + t);
        Ok(DispatchHandle::PolledDispatch {
            workspace_id: task.workspace_id,
            poll_method: spec.poll_method.clone(),
            poll_params: serde_json::Value::Object(poll_params),
            state_field: spec.state_field.clone(),
            terminal_states: spec.terminal_states.clone(),
            failure_states: spec.failure_states.clone(),
            interval_ms: spec.interval_ms,
            deadline_ms,
        })
    }

    /// params.surface_id에 command-completed 일회성 훅을 걸고 외부 완료를 기다린다.
    /// 현재 이벤트 종류는 고정이다. 훅 수신 또는 별도 만료 처리가 task를 종결하며 이 handle의 poll은 Active다.
    pub(super) fn dispatch_push_strategy(
        &mut self,
        task: &Task,
        ipc_method: &str,
        params: &serde_json::Value,
        strategy_id: &str,
        notify_via: &str,
        timeout_ms: u64,
    ) -> Result<DispatchHandle, String> {
        let surface_id = params
            .get("surface_id")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| {
                format!(
                    "Custom '{ipc_method}' push strategy '{strategy_id}': missing 'surface_id' \
                 param — push completion needs a target surface to bind the completion hook to"
                )
            })?;
        let hook_params = json!({
            "surface_id": surface_id,
            "event": "command-completed",
            "handler": notify_via,
            "once": true,
        });
        let hook_resp = self
            .ctx
            .dispatch_plugin("hook.set", hook_params)
            .map_err(|e| {
                format!("Custom '{ipc_method}' push strategy '{strategy_id}': hook.set failed: {e}")
            })?;
        let hook_id = hook_resp.get("hook_id").and_then(|v| v.as_u64()).ok_or_else(|| {
            format!(
                "Custom '{ipc_method}' push strategy '{strategy_id}': hook.set response missing 'hook_id'"
            )
        })?;
        let deadline_ms = now_ms() + timeout_ms;
        self.ctx.hook_task_waits.register_owned(
            hook_id,
            task.workspace_id,
            task.id.clone(),
            deadline_ms,
            crate::hook_wait::HookWaitOwner {
                completion: self.ctx.task_waker_hub.clone(),
            },
            Some(dispatch_attempt(task)),
        );
        // 훅 매핑은 재시작 때 사라져도 handle의 기한으로 reload에서 만료를 판단할 수 있게 한다.
        Ok(DispatchHandle::AwaitExternal {
            wait_key: hook_id.to_string(),
            deadline_ms,
        })
    }
}
