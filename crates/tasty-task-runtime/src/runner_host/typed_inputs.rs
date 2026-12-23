//! v2 입력을 실행 직전에 해석해 snapshot 으로 고정하고 실행 인자에 넣는다.
//!
//! 해석은 v1 placeholder 치환 뒤에 한다. 입력 값은 snapshot 의 `execution` 이 정한
//! 자리(run argv 요소·stdin, custom params)에 값 그대로 들어가며 다시 치환하지 않는다.
//! 원본 command 는 저장소에서 바꾸지 않는다.

use serde_json::Value;
use tasty_agent::task::binding::{RunValues, needs_input, resolve_inputs_from, resolve_run_input};
use tasty_agent::task::contract::AcceptedResponse;
use tasty_agent::{Task, TaskCommand, TaskStore};
use tasty_memory::HOST_OWNER;

use super::{HostExecutor, now_ms};

impl HostExecutor {
    /// v2 task 의 입력을 해석해 저장하고 `task` 에 붙인다. 해석 또는 저장에 실패하면 실행하지
    /// 않는다. 실패 사유는 snapshot 에 남아 결과의 실패 단계가 input 이 된다.
    pub(super) fn resolve_typed_inputs(&mut self, task: &mut Task) -> Result<(), String> {
        let Some(contract) = task.contract.clone() else {
            return Ok(());
        };
        if task.run.is_none() && !needs_input(&contract) {
            return Ok(());
        }
        let base_params = match &task.command {
            TaskCommand::Custom { params, .. } => Some(params.clone()),
            _ => None,
        };
        let seq = self.ctx.agent_seq.clone();
        let ws = task.workspace_id;
        let (subject, now) = (task.clone(), now_ms());
        // 이 task 에 이어진 풀 요소. 요소 타입 입력 필드가 읽는다.
        let connected: Vec<(String, Value)> = self
            .ctx
            .pools
            .held_by_tasks(Some((ws, &task.id)))
            .into_iter()
            .map(|h| {
                let document = tasty_agent::pool::element_document(&h.pool, &h.element);
                (h.slot, document)
            })
            .collect();
        let snapshot = self.ctx.with_memory(move |mem| {
            let mut store = TaskStore::new(mem, HOST_OWNER, seq.as_ref());
            let elements = |field: &str| {
                connected
                    .iter()
                    .find(|(slot, _)| slot == field)
                    .map(|(_, document)| document.clone())
            };
            let snapshot = if let Some(origin) = &subject.run {
                resolve_run_input(&subject, &contract, origin, now, &elements)
            } else {
                let lookup = |id: &String| store.get(ws, id).ok().flatten();
                // workflow job 의 task 는 같은 실행의 job 결과 문서를 `from_job` 으로 읽는다.
                let run = tasty_agent::task::workflow::run::run_of(&subject);
                let jobs = |job: &str| run.and_then(|r| store.workflow_job_result(r, job));
                resolve_inputs_from(
                    &subject,
                    &contract,
                    base_params.as_ref(),
                    now,
                    &lookup,
                    RunValues {
                        jobs: &jobs,
                        inputs: &|| run.and_then(|r| store.workflow_run_inputs(ws, r)),
                        elements: &elements,
                    },
                )
            };
            // 저장소가 크기 상한으로 snapshot 을 입력 실패로 바꿀 수 있어 저장한 것을 쓴다.
            store
                .set_input_snapshot(ws, &subject.id, snapshot.clone())
                .map(|t| t.input_snapshot.unwrap_or(snapshot))
                .map_err(|e| format!("input snapshot could not be stored: {e}"))
        })?;
        if let Some(f) = &snapshot.failure {
            return Err(format!("input: {}", f.message));
        }
        // Only change the dispatch copy. Keep the declared command intact for retries.
        if let Some(dir) = &snapshot.execution.cwd {
            match &mut task.command {
                TaskCommand::Run { cwd, .. } => *cwd = Some(dir.into()),
                TaskCommand::Agent {
                    session: tasty_agent::task::agent::AgentSession::New { cwd, .. },
                    ..
                } => *cwd = Some(dir.clone()),
                _ => unreachable!("validated cwd mapping"),
            }
        }
        task.input_snapshot = Some(snapshot);
        Ok(())
    }

    /// v2 custom 의 접수 응답을 크기 상한을 적용해 task 에 저장한다. 요청은 이미 실행됐으므로
    /// 저장에 실패해도 실행을 막지 않고 경고만 남긴다.
    pub(super) fn record_accepted(&mut self, task: &Task, value: &Value) {
        if !task.is_typed() {
            return;
        }
        let accepted = AcceptedResponse::capture(value);
        let seq = self.ctx.agent_seq.clone();
        let (ws, id) = (task.workspace_id, task.id.clone());
        let res = self.ctx.with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER, seq.as_ref()).set_accepted(ws, &id, accepted.clone())
        });
        if let Err(e) = res {
            tracing::warn!("agent task {}: accepted response not stored: {e}", task.id);
        }
    }
}

/// run 의 argv. 입력에서 만든 요소를 원본 argv 뒤에 붙인다.
pub(super) fn run_argv(task: &Task, command: &[String]) -> Vec<String> {
    let mut argv = command.to_vec();
    if let Some(s) = &task.input_snapshot {
        argv.extend(s.execution.args.iter().cloned());
    }
    argv
}

/// run 의 stdin 에 쓸 입력 전체(wire 형식 JSON). 매핑하지 않았으면 없다.
pub(super) fn run_stdin(task: &Task) -> Option<Vec<u8>> {
    let s = task.input_snapshot.as_ref()?;
    if !s.execution.stdin {
        return None;
    }
    serde_json::to_vec(&s.value).ok()
}

/// custom 에 넘길 params. 입력을 매핑했으면 snapshot 의 값을 쓴다.
pub(super) fn custom_params(task: &Task, params: &Value) -> Value {
    task.input_snapshot
        .as_ref()
        .and_then(|s| s.execution.params.clone())
        .unwrap_or_else(|| params.clone())
}
