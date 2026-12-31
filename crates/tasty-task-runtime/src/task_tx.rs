//! 저장소 하나를 받아 task 연산을 실행하는 단위. memory writer의 요청 본문 안에서 만든다.
//!
//! 연산의 판단과 쓰기는 이 단위가 받은 저장소에서 한 번에 한다. 대기자 깨우기·runner 정리 시작·
//! 부속 키 정리처럼 commit 뒤에 해야 하는 일은 [`TaskEffects`]에 모으고, 호출자가 commit을 확인한
//! 뒤 [`TaskEffects::apply`]로 실행한다. writer는 본문을 다시 실행할 수 있으므로 본문은 효과를 직접
//! 내지 않는다. IPC는 writer 요청 하나와 continuation으로, runner·worker·시험은
//! [`TaskService`]의 기다리는 메서드로 같은 연산을 쓴다.

use std::collections::HashSet;
use std::sync::Arc;

use tasty_agent::task::report::{AppendOutcome, ReportAddress};
use tasty_agent::task::{
    AnswerOutcome, AnswerRequest, Completion, CompletionReceipt, DeclareOutcome, DeclareRequest,
};
use tasty_agent::{AgentError, ReducerInput, Task, TaskId, TaskState, TaskStore};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::TerminalRecovery;
use crate::agent_task::Submitter;
use crate::runner_host::network::Whereabouts;
use crate::runner_thread::RunnerStatus;
use crate::task_waker::TaskWakerHub;
use crate::{TaskScope, TaskService};

/// 세션에서 온 요청인지는 호출자 종류로 정한다. agent id 의 접두사는 자유롭게 정할 수 있다.
#[derive(Clone)]
pub enum HandoffCaller {
    Trusted(tasty_agent::task::input_wait::Responder),
    Session(String),
}

/// commit 뒤에 실행할 일. 본문이 다시 실행되면 이전 실행의 효과는 버려진다.
#[derive(Default)]
#[must_use = "effects must be applied after the commit"]
pub struct TaskEffects(Vec<TaskEffect>);

enum TaskEffect {
    Recover {
        recovery: TerminalRecovery,
        access: tasty_memory::writer::MemoryAccess,
    },
}

impl TaskEffects {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// commit을 확인한 뒤 부른다. 메인 루프에서도 기다리지 않는다.
    pub fn apply(self) {
        for effect in self.0 {
            match effect {
                TaskEffect::Recover { recovery, access } => recovery.schedule(&access),
            }
        }
    }
}

/// 저장소 하나에서 task 연산을 실행한다. [`TaskService`]의 같은 이름 메서드와 같은 판정을 한다.
pub struct TaskTx<'a> {
    mem: &'a mut dyn MemoryStorage,
    svc: &'a TaskService,
    effects: TaskEffects,
    recovery: TerminalRecovery,
}

impl<'a> TaskTx<'a> {
    pub fn new(mem: &'a mut dyn MemoryStorage, svc: &'a TaskService) -> Self {
        Self::with_recovery(mem, svc, TerminalRecovery::default())
    }

    fn with_recovery(
        mem: &'a mut dyn MemoryStorage,
        svc: &'a TaskService,
        recovery: TerminalRecovery,
    ) -> Self {
        Self {
            mem,
            svc,
            effects: TaskEffects::default(),
            recovery,
        }
    }

    pub fn into_effects(mut self) -> TaskEffects {
        if !self.recovery.is_empty() {
            self.effects.0.push(TaskEffect::Recover {
                recovery: self.recovery,
                access: self.svc.memory_access().clone(),
            });
        }
        self.effects
    }

    fn store(&mut self) -> TaskStore<'_> {
        TaskStore::new(&mut *self.mem, HOST_OWNER)
    }

    fn track(&self, scope: &TaskScope, workspace: u32, settle: bool) {
        let ctx = (settle && !self.svc.runner_registry().has_live_runner(workspace))
            .then(|| self.svc.runner_context(scope));
        self.recovery.track(scope.waker_hub(), workspace, ctx);
    }

    /// 그 실행이 도는 workspace. 없는 실행이면 [`AgentError::TaskNotFound`] 다.
    fn workspace_of(&self, task_id: &TaskId) -> Result<u32, AgentError> {
        TaskStore::locate(&*self.mem, task_id)?
            .map(|(task, _)| task.workspace_id)
            .ok_or_else(|| AgentError::TaskNotFound(task_id.clone()))
    }

    /// task 실행과 그 레코드 revision 을 같은 단위에서 읽는다.
    pub fn task_get_with_revision(
        &mut self,
        _scope: &TaskScope,
        task_id: &TaskId,
    ) -> Result<Option<(Task, Option<u64>)>, AgentError> {
        Ok(TaskStore::locate(&*self.mem, task_id)?.map(|(task, revision)| (task, Some(revision))))
    }

    /// 실행을 취소한다. 지켜보는 runner가 없으면 commit 뒤 정리를 시작한다.
    pub fn task_cancel(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let workspace_id = self.workspace_of(task_id)?;
        self.track(scope, workspace_id, true);
        self.store().cancel(workspace_id, task_id, now_ms)
    }

    /// 입력 대기에 답한다. 받은 답이 task 를 끝냈거나 기한 초과를 확정했으면 그 종결을 알린다.
    pub fn task_answer(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        request: AnswerRequest,
        now_ms: u64,
    ) -> Result<AnswerOutcome, AgentError> {
        let workspace_id = self.workspace_of(task_id)?;
        self.track(scope, workspace_id, false);
        self.store()
            .answer_input(workspace_id, task_id, request, now_ms)
    }

    pub fn clear_remote_wait(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        attempt: &str,
        wait_id: &str,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let task = self
            .store()
            .clear_remote_wait(task_id, attempt, wait_id, now_ms)?;
        self.track(scope, task.workspace_id, false);
        Ok(task)
    }

    /// 역할과 세션을 대기를 쓰는 저장소에서 확인한다. 사용자와 플러그인은 세션에 묶이지 않는다.
    pub fn task_hand_over_input(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        wait_id: &str,
        caller: HandoffCaller,
        reason: &str,
        now_ms: u64,
    ) -> Result<Result<bool, &'static str>, AgentError> {
        use tasty_agent::task::input_wait::{Handoff, HandoffReason, Responder};
        use tasty_agent::task::{HandoffOutcome, WaitStatus, wait_status};

        let (task, _) = TaskStore::locate(self.mem, task_id)?
            .ok_or_else(|| AgentError::TaskNotFound(task_id.clone()))?;
        match wait_status(&task, wait_id) {
            WaitStatus::Open => {}
            WaitStatus::Closed(_) => return Ok(Err("wait_closed")),
            WaitStatus::Superseded => return Ok(Err("not_waiting")),
        }
        let Some(answerer) = self
            .svc
            .question_place(self.mem, task_id)
            .and_then(|p| p.answerer)
        else {
            return Ok(Err("not_assigned"));
        };
        let Some(session) = answerer.session else {
            return Ok(Ok(false));
        };
        let by = match caller {
            HandoffCaller::Trusted(by) => by,
            HandoffCaller::Session(id) if id == session.id() => Responder::Agent { id },
            HandoffCaller::Session(_) => return Ok(Err("not_the_answerer")),
        };
        let handoff = Handoff {
            reason: HandoffReason::HandedOver,
            role: answerer.role,
            at: now_ms,
            note: Some(reason.into()),
            by: Some(by),
        };
        self.track(scope, task.workspace_id, false);
        Ok(
            match self.store().hand_over_input(
                task.workspace_id,
                task_id,
                wait_id,
                handoff,
                now_ms,
            )? {
                HandoffOutcome::Changed(_) => Ok(true),
                HandoffOutcome::Already => Ok(false),
                HandoffOutcome::NotWaiting => Err("not_waiting"),
                HandoffOutcome::WaitClosed => Err("wait_closed"),
            },
        )
    }

    /// 실행 중인 task 의 지금 회차에 입력 대기를 연다.
    pub fn task_declare_input(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        request: DeclareRequest,
        now_ms: u64,
    ) -> Result<DeclareOutcome, AgentError> {
        let workspace_id = self.workspace_of(task_id)?;
        self.track(scope, workspace_id, false);
        self.store()
            .declare_input(workspace_id, task_id, request, now_ms)
    }

    /// 실행 기록을 만들고 그 id 를 돌려준다. 같은 요청 키로 만든 실행이 있으면 그것이다. `build` 는 결과
    /// 전 레코드의 크기 상한을 받는다.
    pub(crate) fn task_run_create(
        &mut self,
        _scope: &TaskScope,
        build: impl FnOnce(usize) -> Task,
    ) -> Result<TaskId, AgentError> {
        let mut store = self.store();
        let run = build(store.record_limit());
        store.create_run(&run).map(|(id, _)| id)
    }

    pub fn task_retry(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let workspace_id = self.workspace_of(task_id)?;
        self.track(scope, workspace_id, false);
        self.store().retry(workspace_id, task_id, now_ms)
    }

    pub fn task_set_state(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        new_state: TaskState,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        let workspace_id = self.workspace_of(task_id)?;
        self.track(scope, workspace_id, false);
        self.store()
            .set_state(workspace_id, task_id, new_state, now_ms)
    }

    /// 외부 완료 보고. 결과와 종결을 한 번에 기록하고 이 보고로 종결된 task 의 대기자를 깨운다.
    pub fn task_complete(
        &mut self,
        scope: &TaskScope,
        task_id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt, AgentError> {
        let hub = scope.waker_hub().clone();
        let workspace_id = self.workspace_of(task_id)?;
        self.complete_with(&hub, workspace_id, task_id, completion, now_ms)
    }

    /// 완료 보고를 받은 허브로 기록한다. 훅 완료는 훅을 건 engine의 것을 넘긴다.
    pub(crate) fn complete_with(
        &mut self,
        hub: &Arc<TaskWakerHub>,
        workspace_id: u32,
        task_id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt, AgentError> {
        self.recovery.track(hub, workspace_id, None);
        self.store()
            .complete(workspace_id, task_id, completion, now_ms)
    }

    /// 입력 결과만 모은다. reducer 실행은 호출자가 단위 밖에서 한다.
    pub fn task_reduce_collect(
        &mut self,
        _scope: &TaskScope,
        inputs: &[TaskId],
    ) -> Result<Vec<ReducerInput>, AgentError> {
        let mut out: Vec<ReducerInput> = Vec::with_capacity(inputs.len());
        for tid in inputs {
            let (task, _) = TaskStore::locate(&*self.mem, tid)?
                .ok_or_else(|| AgentError::TaskNotFound(tid.clone()))?;
            let output = task
                .typed_result
                .as_ref()
                .filter(|r| r.has_output)
                .map(|r| r.output.to_internal())
                .unwrap_or(serde_json::Value::Null);
            out.push(ReducerInput {
                succeeded: matches!(task.state, TaskState::Succeeded),
                task_id: tid.clone(),
                output,
            });
        }
        Ok(out)
    }

    /// handle 이 남은 task id(이전 회차 종료 확인 중이거나 실행 중).
    pub fn stored_handle_ids(&mut self, workspace_id: u32) -> HashSet<TaskId> {
        crate::runner_thread::stored_handle_ids(&*self.mem, workspace_id).unwrap_or_else(|error| {
            tracing::warn!(%error, workspace_id, "stored handles not read");
            HashSet::new()
        })
    }

    /// task 한 건의 handle 이 남았는가. 키 하나만 읽는다.
    pub fn has_stored_handle(&mut self, task_id: &TaskId) -> bool {
        crate::runner_host::has_stored_handle(&*self.mem, task_id)
    }

    /// 네트워크의 머신에 맡기는 task 를 아직 어느 머신에도 보내지 않았는가. 러너가 시작하지 않은 task 도 그렇다.
    pub(crate) fn sent_nowhere(&mut self, task_id: &TaskId) -> Result<bool, AgentError> {
        let handle = crate::runner_host::store_keys::read_handle(&*self.mem, 0, task_id)?;
        Ok(handle.is_none_or(|handle| {
            matches!(
                crate::runner_host::network::whereabouts(&handle),
                Whereabouts::Nowhere
            )
        }))
    }

    /// 호스트 러너의 상태와 호스트 전체의 실제 작업 수.
    pub fn host_runner_status(&mut self, scope: &TaskScope) -> RunnerStatus {
        let counts = self.host_task_counts(scope);
        self.svc.runner_registry().host_status_with(counts)
    }

    /// 호스트 전체의 Ready·Running task 수. 읽지 못하면 그 오류다.
    pub fn host_task_counts(&mut self, _scope: &TaskScope) -> Result<(u32, u32), String> {
        crate::runner_thread::count_host_ready_running_in(&mut *self.mem)
    }

    /// 외부 완료 신호를 기다리는 작업의 저장된 dispatch handle.
    pub fn dispatch_handle(&mut self, task_id: &str) -> Option<tasty_agent::DispatchHandle> {
        crate::runner_host::load_dispatch_handle_in(&*self.mem, task_id)
    }

    /// custom 기록 한 줄을 지금 상한으로 저장한다. 세션 토큰으로 부른 agent 세션은 자기 세션에
    /// 지시를 보낸 회차에만 쓴다.
    pub fn report_append(
        &mut self,
        _scope: &TaskScope,
        addr: &ReportAddress,
        text: &str,
        writer: Submitter,
    ) -> Result<AppendOutcome, AgentError> {
        let svc = self.svc;
        let bound_here = || crate::report::bound_here(svc, addr, writer);
        crate::runner_host::report_append(
            &mut *self.mem,
            svc.report_limits().get(),
            addr,
            text,
            0,
            bound_here,
        )
        .map(|(outcome, _)| outcome)
    }
}

impl TaskService {
    /// task 연산 본문을 memory writer 순서 안에서 실행하고 결과를 기다린 뒤 효과를 실행한다.
    /// runner·worker·시험이 부른다. 메인 루프는 [`Self::unit_request`]를 쓴다.
    pub fn transact<R: crate::store_call::FromBlocked + Send + 'static>(
        &self,
        body: impl Fn(&mut TaskTx<'_>) -> R + Send + Sync + 'static,
    ) -> R {
        let svc = self.clone();
        let recovery = TerminalRecovery::default();
        let in_body = recovery.clone();
        let outcome = self.memory_access().run_blocking(0, move |mem| {
            let mut tx = TaskTx::with_recovery(mem, &svc, in_body.clone());
            let value = body(&mut tx);
            (value, tx.into_effects())
        });
        match outcome {
            Ok((value, effects)) => {
                effects.apply();
                value
            }
            Err(blocked) => {
                recovery.schedule(self.memory_access());
                R::from_blocked(blocked)
            }
        }
    }

    /// task 연산 본문을 writer 요청 하나로 만든다. 결과는 `(값, 효과)`이며 받는 쪽이 commit을 확인한
    /// 뒤 효과를 실행한다. 메인 루프가 결과를 기다리지 않고 continuation으로 처리할 때 쓴다.
    pub fn unit_request<T: Send + 'static>(
        &self,
        bytes: usize,
        body: impl FnMut(&mut TaskTx<'_>) -> T + Send + 'static,
    ) -> tasty_memory::writer::MemoryRequest {
        self.unit_request_with_recovery(bytes, body).0
    }

    /// The companion recovery read never changes the response or repeats this body.
    pub fn unit_request_with_recovery<T: Send + 'static>(
        &self,
        bytes: usize,
        mut body: impl FnMut(&mut TaskTx<'_>) -> T + Send + 'static,
    ) -> (tasty_memory::writer::MemoryRequest, TerminalRecovery) {
        let svc = self.clone();
        let recovery = TerminalRecovery::default();
        let in_body = recovery.clone();
        let request = tasty_memory::writer::MemoryRequest::unit(bytes, move |mem| {
            let mut tx = TaskTx::with_recovery(mem, &svc, in_body.clone());
            let value = body(&mut tx);
            Ok((value, tx.into_effects()))
        });
        (request, recovery)
    }
}
