//! 저장소 하나를 받아 task 연산을 실행하는 단위. memory writer의 요청 본문 안에서 만든다.
//!
//! 연산의 판단과 쓰기는 이 단위가 받은 저장소에서 한 번에 한다. 대기자 깨우기·runner 정리 시작·
//! 부속 키 정리처럼 commit 뒤에 해야 하는 일은 [`TaskEffects`]에 모으고, 호출자가 commit을 확인한
//! 뒤 [`TaskEffects::apply`]로 실행한다. writer는 본문을 다시 실행할 수 있으므로 본문은 효과를 직접
//! 내지 않는다. IPC는 writer 요청 하나와 continuation으로, runner·worker·시험은
//! [`TaskService`]의 기다리는 메서드로 같은 연산을 쓴다.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use tasty_agent::task::report::{AppendOutcome, ReportAddress, project_task};
use tasty_agent::task::workflow::run::{WorkflowSpec, job_of};
use tasty_agent::task::{
    AnswerOutcome, AnswerRefusal, AnswerRequest, Completion, CompletionReceipt, DeclareOutcome,
    DeclareRequest, GraphDurability, RunView, RunsByKey, TaskCreateOpts, TaskDeleteOpts,
    TaskDeleteReport, TaskGraphSpec, TaskPurgeFilter, TaskSweepPlan, WorkflowDeleteReport,
    WorkflowPlan,
};
use tasty_agent::{AgentError, ReducerInput, Task, TaskId, TaskState, TaskStore, WorkflowSummary};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::TerminalRecovery;
use crate::agent_task::Submitter;
use crate::report::ReportSelection;
use crate::runner_thread::RunnerStatus;
use crate::task::GraphSubmitOutcome;
use crate::task_waker::TaskWakerHub;
use crate::{TaskScope, TaskService};

/// commit 뒤에 실행할 일. 본문이 다시 실행되면 이전 실행의 효과는 버려진다.
#[derive(Default)]
#[must_use = "effects must be applied after the commit"]
pub struct TaskEffects(Vec<TaskEffect>);

enum TaskEffect {
    Recover {
        recovery: TerminalRecovery,
        access: tasty_memory::writer::MemoryAccess,
    },
    /// 접수한 workflow 실행을 판정해 `needs` 가 없는 job 을 연다. 접수 단위 밖에서 하므로 판정이
    /// 실패해도 접수는 남고 runner tick 이 다시 판정한다.
    JudgeRun {
        access: tasty_memory::writer::MemoryAccess,
        recovery: TerminalRecovery,
        workspace_id: u32,
        run_id: String,
    },
    /// 삭제된 task의 handle·실행 결과·점유 경고를 지운다. 기다리지 않는 writer 요청이며 실패는
    /// 로그만 남긴다(삭제 자체를 되돌리지 않는다).
    EvictSideKeys {
        access: tasty_memory::writer::MemoryAccess,
        workspace_id: u32,
        task_ids: Vec<TaskId>,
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
                TaskEffect::JudgeRun {
                    access,
                    recovery,
                    workspace_id,
                    run_id,
                } => {
                    let follow = access.clone();
                    access.submit_detached(
                        tasty_memory::writer::MemoryRequest::unit(0, move |mem| {
                            Ok(crate::workflow_run::judge_before_ack(
                                mem,
                                workspace_id,
                                &run_id,
                            ))
                        }),
                        "workflow judgment after submission",
                        Some(Box::new(move |out| {
                            match out.into_value::<Option<bool>>() {
                                Some(Some(true)) => recovery.schedule(&follow),
                                Some(Some(false)) => recovery.wake_runners(),
                                _ => {}
                            }
                        })),
                    )
                }
                TaskEffect::EvictSideKeys {
                    access,
                    workspace_id,
                    task_ids,
                } => access.submit_detached(
                    tasty_memory::writer::MemoryRequest::unit(0, move |mem| {
                        for id in &task_ids {
                            crate::runner_host::evict_task_side_keys_in(mem, workspace_id, id);
                        }
                        Ok(())
                    }),
                    "task side key eviction",
                    None,
                ),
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

    fn store<'s>(&'s mut self, seq: &'s AtomicU64) -> TaskStore<'s> {
        TaskStore::new(&mut *self.mem, HOST_OWNER, seq)
    }

    fn track(&self, scope: &TaskScope, workspace: u32, settle: bool) {
        let ctx = (settle && !self.svc.runner_registry().has_live_runner(workspace))
            .then(|| self.svc.runner_context(scope));
        self.recovery.track(scope.waker_hub(), workspace, ctx);
    }

    pub(crate) fn fire_if_terminal(
        &mut self,
        _seq: &AtomicU64,
        hub: &Arc<TaskWakerHub>,
        workspace_id: u32,
        task: &Task,
    ) {
        if task.state.is_terminal() {
            self.recovery.track(hub, workspace_id, None);
        }
    }

    fn fire_all<'t>(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        tasks: impl IntoIterator<Item = &'t Task>,
    ) {
        let seq = scope.agent_seq().clone();
        let hub = scope.waker_hub().clone();
        for task in tasks {
            self.fire_if_terminal(&seq, &hub, workspace_id, task);
        }
    }

    /// fallback 예약 작업은 참조할 본 작업이 등록되기 전에 Ready가 되지 않게 만든다.
    pub fn task_create(
        &mut self,
        scope: &TaskScope,
        opts: TaskCreateOpts,
        reserved_for_fallback: bool,
    ) -> Result<Task, AgentError> {
        self.track(scope, opts.workspace_id, false);
        crate::runner_host::check_pool_requests(&opts.name, &opts.metadata, &opts.on_failure)
            .map_err(AgentError::InvalidArgument)?;
        let seq = scope.agent_seq().clone();
        let mut store = self.store(&seq);
        crate::task::reject_v1_reads_of_typed(
            &store,
            opts.workspace_id,
            &opts.command,
            &opts.on_failure,
        )?;
        if reserved_for_fallback {
            store.create_reserved_for_fallback(opts)
        } else {
            store.create(opts)
        }
    }

    /// v2 task 그래프를 전체 검증하고, `dry_run` 이 아니면 저장·활성화한다. 검증에 실패하면
    /// 아무것도 저장하지 않는다.
    pub fn task_graph_submit(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        spec: TaskGraphSpec,
        dry_run: bool,
        now_ms: u64,
    ) -> Result<GraphSubmitOutcome, AgentError> {
        self.track(scope, workspace_id, false);
        if let Some(cause) = self.svc.store_fallback()
            && spec.durability == GraphDurability::Required
        {
            return Err(AgentError::StoreNotDurable {
                cause: cause.to_string(),
            });
        }
        let seq = scope.agent_seq().clone();
        let outcome = {
            let mut store = self.store(&seq);
            let plan = store.plan_graph(workspace_id, spec, now_ms)?;
            for (i, t) in plan.tasks.iter().enumerate() {
                crate::task::reject_output_placeholders(i, t)?;
                crate::runner_host::check_pool_requests(&t.id, &t.metadata, &t.on_failure)
                    .map_err(AgentError::InvalidArgument)?;
            }
            if dry_run {
                return Ok(GraphSubmitOutcome {
                    graph_id: plan.graph_id,
                    activated: false,
                    tasks: plan.tasks,
                });
            }
            store.stage_graph(&plan)?;
            let tasks = store.activate_graph(&plan, now_ms)?;
            GraphSubmitOutcome {
                graph_id: plan.graph_id,
                activated: true,
                tasks,
            }
        };
        self.fire_all(scope, workspace_id, &outcome.tasks);
        Ok(outcome)
    }

    /// workflow 실행을 전체 검증하고, `dry_run` 이 아니면 원자 묶음 하나로 접수한다. 검증이나
    /// 접수가 실패하면 아무것도 남지 않는다. job 열기는 commit 뒤의 판정이 한다.
    pub fn workflow_submit(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        spec: WorkflowSpec,
        dry_run: bool,
        now_ms: u64,
    ) -> Result<WorkflowPlan, AgentError> {
        self.workflow_admit(scope, workspace_id, spec, dry_run, now_ms)?
            .ok_or_else(|| AgentError::InvalidArgument("node busy".into()))
    }

    /// A placement refusal is distinguishable from a submitted workflow.
    pub fn workflow_admit(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        spec: WorkflowSpec,
        dry_run: bool,
        now_ms: u64,
    ) -> Result<Option<WorkflowPlan>, AgentError> {
        if let Some(cause) = self.svc.store_fallback()
            && spec.durability == GraphDurability::Required
        {
            return Err(AgentError::StoreNotDurable {
                cause: cause.to_string(),
            });
        }
        let runtime = self.svc.budget().clone();
        let seq = scope.agent_seq().clone();
        let mut store = self.store(&seq);
        let plan = store.plan_workflow(workspace_id, spec, now_ms)?;
        for (i, t) in plan.tasks().enumerate() {
            crate::task::reject_output_placeholders(i, t)?;
            crate::runner_host::check_pool_requests(&t.id, &t.metadata, &t.on_failure)
                .map_err(AgentError::InvalidArgument)?;
        }
        if dry_run {
            return Ok(Some(plan));
        }
        if !store.submit_workflow_if(&plan, |mem| {
            crate::budget::admit_remote(mem, &plan, &runtime, now_ms)
        })? {
            return Ok(None);
        }
        let recovery = TerminalRecovery::default();
        recovery.track(scope.waker_hub(), workspace_id, None);
        self.effects.0.push(TaskEffect::JudgeRun {
            access: self.svc.memory_access().clone(),
            recovery,
            workspace_id,
            run_id: plan.run_id.clone(),
        });
        Ok(Some(plan))
    }

    pub fn task_list(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
    ) -> Result<Vec<Task>, AgentError> {
        crate::task::task_list_in(&mut *self.mem, scope.agent_seq(), workspace_id)
    }

    /// 받은 workspace만 순회한다. 화면의 workflow 목록과 같은 구현을 쓴다.
    pub fn workflow_list(
        &mut self,
        scope: &TaskScope,
        workspace_ids: &[u32],
    ) -> Result<Vec<WorkflowSummary>, AgentError> {
        crate::task::workflow_list_in(&mut *self.mem, scope.agent_seq(), workspace_ids)
    }

    /// 받은 순서의 첫 일치를 반환한다. 세 kind 의 id(`w:`·`m:`·`c:`)를 모두 받는다.
    pub fn workflow_get(
        &mut self,
        scope: &TaskScope,
        workspace_ids: &[u32],
        workflow_id: &str,
    ) -> Result<Option<(WorkflowSummary, Vec<Task>)>, AgentError> {
        let seq = scope.agent_seq().clone();
        for wid in workspace_ids.iter().copied() {
            let (tasks, groups) = self.store(&seq).workflow_groups(wid)?;
            let Some(workflow) = groups.into_iter().find(|d| d.id == workflow_id) else {
                continue;
            };
            let subset = tasks
                .into_iter()
                .filter(|t| workflow.task_ids.contains(&t.id))
                .collect();
            return Ok(Some((workflow, subset)));
        }
        Ok(None)
    }

    /// 저장된 workflow 실행 하나. 받은 순서의 첫 일치를 반환한다. 판정 대기 표시는 판정을 메모리에서만
    /// 돌려 계산하고 쓰지 않는다.
    pub fn workflow_run_get(
        &mut self,
        scope: &TaskScope,
        workspace_ids: &[u32],
        run_id: &str,
        now_ms: u64,
    ) -> Result<Option<(WorkflowSummary, Vec<Task>, RunView)>, AgentError> {
        let seq = scope.agent_seq().clone();
        for wid in workspace_ids.iter().copied() {
            if let Some(found) = self.store(&seq).workflow_run_view(wid, run_id, now_ms)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// 실행에 속한 task 의 소속(실행·job id)과 그 job 상태. 목록·단건 조회가 함께 싣는다.
    pub fn task_run_memberships(
        &mut self,
        scope: &TaskScope,
        tasks: &[Task],
    ) -> Result<std::collections::HashMap<TaskId, tasty_agent::task::RunMembership>, AgentError>
    {
        let seq = scope.agent_seq().clone();
        self.store(&seq).run_memberships(tasks)
    }

    /// `request_key` 로 접수한 실행의 요약. workspace 순, 그 안에서 오래된 것부터. job 기록을 읽지
    /// 않으므로 job 기록 하나를 읽지 못해도 그 실행이 남는다. 읽지 못한 실행 머리는 따로 돌려준다.
    pub fn workflow_run_summaries_by_request_key(
        &mut self,
        scope: &TaskScope,
        workspace_ids: &[u32],
        key: &str,
    ) -> Result<RunsByKey, AgentError> {
        let seq = scope.agent_seq().clone();
        let mut out = RunsByKey::default();
        for wid in workspace_ids.iter().copied() {
            let found = self
                .store(&seq)
                .workflow_run_summaries_by_request_key(wid, key)?;
            out.runs.extend(found.runs);
            out.unreadable.extend(found.unreadable);
        }
        Ok(out)
    }

    /// 종결된 실행을 통째로 지운다. 정리 중 handle 이 있거나 러너가 지금 시작하고 있는 task 가 있으면
    /// 개별 삭제와 같은 이유로 거절한다. 다른 머신에 맡긴 쪽은 미리보기로 프로세스가 끝났는지 묻는다.
    /// 지운 task 의 실행 결과도 commit 뒤 정리한다.
    pub fn workflow_delete(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        run_id: &str,
        dry_run: bool,
    ) -> Result<WorkflowDeleteReport, AgentError> {
        let seq = scope.agent_seq().clone();
        let settling = crate::runner_thread::stored_handle_ids(&*self.mem, workspace_id)?;
        let preview = self
            .store(&seq)
            .delete_workflow_run(workspace_id, run_id, true)?;
        let starting = |t: &TaskId| scope.waker_hub().is_starting(workspace_id, t);
        if let Some(t) = preview
            .deleted
            .iter()
            .find(|t| settling.contains(*t) || starting(t))
        {
            return Err(crate::task::settling_refusal(t));
        }
        if dry_run {
            return Ok(preview);
        }
        let report = self
            .store(&seq)
            .delete_workflow_run(workspace_id, run_id, false)?;
        self.evict_side_keys(workspace_id, report.deleted.clone());
        Ok(report)
    }

    /// 방금 접수한 실행을 없던 것으로 한다. 접수한 쪽이 요소를 task 에 잇지 못했을 때 부른다. 실행의 레코드를
    /// 모두 지우고, 접수할 때 그 task 몫으로 잡은 예산 예약을 돌려준다(원자 묶음 하나). 호출자는 그 workspace 의
    /// task 가 시작되지 않게 막은 채 부른다.
    pub fn workflow_withdraw(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        run_id: &str,
    ) -> Result<WorkflowDeleteReport, AgentError> {
        let seq = scope.agent_seq().clone();
        let report = self
            .store(&seq)
            .withdraw_workflow_run(workspace_id, run_id)?;
        self.evict_side_keys(workspace_id, report.deleted.clone());
        Ok(report)
    }

    /// 그 실행이 저장돼 있는가. 접수를 물리려다 결과를 확정하지 못한 쪽이 답을 정하려고 읽는다.
    pub fn workflow_run_stored(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        run_id: &str,
    ) -> Result<bool, AgentError> {
        let seq = scope.agent_seq().clone();
        self.store(&seq).has_workflow_run(workspace_id, run_id)
    }

    pub fn task_get(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
    ) -> Result<Option<Task>, AgentError> {
        let seq = scope.agent_seq().clone();
        self.store(&seq).get(workspace_id, task_id)
    }

    /// 그 task 가 지정한 workspace. task id 는 호스트 전체에서 하나라 id 만으로 찾는다. 없으면
    /// [`AgentError::TaskNotFound`] 다.
    pub fn task_workspace(&mut self, task_id: &TaskId) -> Result<u32, AgentError> {
        tasty_agent::TaskStore::locate(&*self.mem, task_id)?
            .map(|(task, _)| task.workspace_id)
            .ok_or_else(|| AgentError::TaskNotFound(task_id.clone()))
    }

    /// 그 실행이 지정한 workspace. 실행 id 는 호스트 전체에서 하나다. 없으면 `None` 이다.
    pub fn run_workspace(&mut self, run_id: &str) -> Result<Option<u32>, AgentError> {
        Ok(
            tasty_agent::task::workflow::record::locate_head(&*self.mem, run_id)?
                .map(|head| head.workspace_id),
        )
    }

    /// task 와 그 레코드 revision 을 같은 단위에서 읽는다.
    pub fn task_get_with_revision(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
    ) -> Result<Option<(Task, Option<u64>)>, AgentError> {
        let seq = scope.agent_seq().clone();
        let store = self.store(&seq);
        match store.get(workspace_id, task_id)? {
            Some(t) => Ok(Some((t, store.revision(workspace_id, task_id)?))),
            None => Ok(None),
        }
    }

    /// 취소한 task와 함께 취소된 하류를 반환한다. 지켜보는 runner가 없으면 commit 뒤 정리를 시작한다.
    pub fn task_cancel(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        now_ms: u64,
    ) -> Result<(Task, Vec<Task>), AgentError> {
        self.track(scope, workspace_id, true);
        let seq = scope.agent_seq().clone();
        let (task, downstream) = self.store(&seq).cancel(workspace_id, task_id, now_ms)?;
        if task.metadata["workflow_admission"] == "queue" {
            // Waiting entries have no process. A grant remains owned by the
            // runner until it has verified that execution actually stopped.
            let ctx = self.svc.budget().snapshot(now_ms).context();
            if let Err(e) = crate::budget::transact(self.mem, |ledger| {
                use tasty_agent::budget::{EntryOrigin, EntryState, runner_release};
                let waiting=ledger.entries.iter().any(|e|e.state==EntryState::Waiting &&
                    matches!(&e.origin,EntryOrigin::Runner{workspace_id:w,task_id:id,..} if *w==workspace_id && id==task_id));
                if waiting {
                    runner_release(ledger, workspace_id, task_id, &ctx);
                }
            }) {
                tracing::warn!("pending placement cleanup deferred to runner: {e}");
            }
        }
        self.fire_all(
            scope,
            workspace_id,
            std::iter::once(&task).chain(&downstream),
        );
        Ok((task, downstream))
    }

    /// 입력 대기에 답한다. 받은 답이 task 를 끝냈거나 기한 초과를 확정했으면 그 종결을 알린다.
    pub fn task_answer(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        request: AnswerRequest,
        now_ms: u64,
    ) -> Result<AnswerOutcome, AgentError> {
        self.track(scope, workspace_id, false);
        let seq = scope.agent_seq().clone();
        let outcome = self
            .store(&seq)
            .answer_input(workspace_id, task_id, request, now_ms)?;
        match &outcome {
            AnswerOutcome::Accepted {
                task, transitioned, ..
            } => self.fire_all(
                scope,
                workspace_id,
                std::iter::once(task.as_ref()).chain(transitioned),
            ),
            AnswerOutcome::Refused(AnswerRefusal::WaitClosed {
                settled: Some((task, transitioned)),
                ..
            }) => self.fire_all(
                scope,
                workspace_id,
                std::iter::once(task.as_ref()).chain(transitioned),
            ),
            AnswerOutcome::Refused(_) => {}
        }
        Ok(outcome)
    }

    /// 실행 중인 task 의 지금 회차에 입력 대기를 연다.
    pub fn task_declare_input(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        request: DeclareRequest,
        now_ms: u64,
    ) -> Result<DeclareOutcome, AgentError> {
        self.track(scope, workspace_id, false);
        let seq = scope.agent_seq().clone();
        self.store(&seq)
            .declare_input(workspace_id, task_id, request, now_ms)
    }

    /// 실행 기록을 만들고 그 id 를 돌려준다. 같은 요청 키로 만든 실행이 있으면 그것이다. `build` 는 결과
    /// 전 레코드의 크기 상한을 받는다.
    pub(crate) fn task_run_create(
        &mut self,
        scope: &TaskScope,
        build: impl FnOnce(usize) -> Task,
    ) -> Result<TaskId, AgentError> {
        let seq = scope.agent_seq().clone();
        let mut store = self.store(&seq);
        let run = build(store.record_limit());
        store.create_run(&run).map(|(id, _)| id)
    }

    pub fn task_retry(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        reset_downstream: bool,
        now_ms: u64,
    ) -> Result<Task, AgentError> {
        self.track(scope, workspace_id, false);
        let seq = scope.agent_seq().clone();
        self.store(&seq)
            .retry(workspace_id, task_id, reset_downstream, now_ms)
    }

    /// 상태 변경과 자동 전이된 후속 작업을 반환한다.
    pub fn task_set_state(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        new_state: TaskState,
        now_ms: u64,
    ) -> Result<(Task, Vec<Task>), AgentError> {
        self.track(scope, workspace_id, false);
        let seq = scope.agent_seq().clone();
        let (task, downstream) =
            self.store(&seq)
                .set_state(workspace_id, task_id, new_state, now_ms)?;
        self.fire_all(
            scope,
            workspace_id,
            std::iter::once(&task).chain(&downstream),
        );
        Ok((task, downstream))
    }

    /// 외부 완료 보고. 결과와 종결을 한 번에 기록하고 이 보고로 종결된 task 의 대기자를 깨운다.
    pub fn task_complete(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt, AgentError> {
        self.track(scope, workspace_id, false);
        let seq = scope.agent_seq().clone();
        let hub = scope.waker_hub().clone();
        self.complete_with(&seq, &hub, workspace_id, task_id, completion, now_ms)
    }

    /// 완료 보고를 받은 순번·허브로 기록한다. 훅 완료는 훅을 건 engine의 것을 넘긴다.
    pub(crate) fn complete_with(
        &mut self,
        seq: &AtomicU64,
        hub: &Arc<TaskWakerHub>,
        workspace_id: u32,
        task_id: &TaskId,
        completion: Completion,
        now_ms: u64,
    ) -> Result<CompletionReceipt, AgentError> {
        self.recovery.track(hub, workspace_id, None);
        let receipt = self
            .store(seq)
            .complete(workspace_id, task_id, completion, now_ms)?;
        // 같은 보고의 재전송은 이미 알린 종결을 다시 알리지 않는다.
        if !receipt.duplicate {
            self.fire_if_terminal(seq, hub, workspace_id, &receipt.task);
        }
        for t in &receipt.transitioned {
            self.fire_if_terminal(seq, hub, workspace_id, t);
        }
        Ok(receipt)
    }

    /// 입력 결과만 모은다. reducer 실행은 호출자가 단위 밖에서 한다.
    pub fn task_reduce_collect(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        inputs: &[TaskId],
    ) -> Result<Vec<ReducerInput>, AgentError> {
        let seq = scope.agent_seq().clone();
        let store = self.store(&seq);
        let mut out: Vec<ReducerInput> = Vec::with_capacity(inputs.len());
        for tid in inputs {
            let task = match store.get(workspace_id, tid)? {
                Some(t) => t,
                None => return Err(AgentError::TaskNotFound(tid.clone())),
            };
            // 단발 reduce 도 v1 reducer 다. v2 결과는 같은 원칙으로 받지 않는다.
            if task.is_typed() {
                return Err(crate::task::typed_read_refused(
                    tid,
                    "is a typed v2 task; a v1 reduce cannot take it as an input",
                ));
            }
            let succeeded = matches!(task.state, TaskState::Succeeded);
            let output = task
                .result
                .and_then(|r| r.output)
                .unwrap_or(serde_json::Value::Null);
            out.push(ReducerInput {
                succeeded,
                task_id: tid.clone(),
                output,
            });
        }
        Ok(out)
    }

    /// 참조·Running 검사를 통과해 삭제된 작업의 handle·실행 결과도 commit 뒤 정리한다.
    pub fn task_delete(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        task_id: &TaskId,
        opts: TaskDeleteOpts,
    ) -> Result<TaskDeleteReport, AgentError> {
        let seq = scope.agent_seq().clone();
        let settling = crate::runner_thread::stored_handle_ids(&*self.mem, workspace_id)?;
        let mut store = self.store(&seq);
        // 실행 소유 거절(workflow_owned, 실행·job id)이 종료 대기 거절보다 먼저다.
        store.refuse_owned_delete(workspace_id, task_id, opts.cascade)?;
        crate::task::reject_settling_targets(
            &store,
            workspace_id,
            task_id,
            opts.cascade,
            &settling,
        )?;
        let report = store.delete_checked(workspace_id, task_id, opts)?;
        self.evict_side_keys(workspace_id, report.deleted.clone());
        Ok(report)
    }

    /// 상태나 경과시간 조건 중 하나는 있어야 한다. dry_run과 실제 삭제가 같은 계획을 사용한다.
    pub fn task_purge(
        &mut self,
        scope: &TaskScope,
        workspace_id: u32,
        filter: TaskPurgeFilter,
        dry_run: bool,
    ) -> Result<TaskSweepPlan, AgentError> {
        if filter.states.is_none() && filter.older_than_ms.is_none() {
            return Err(AgentError::InvalidArgument(
                "task_purge requires at least one of 'states'/'older_than_ms'".into(),
            ));
        }
        let seq = scope.agent_seq().clone();
        // 이전 회차의 종료를 확인하는 중인 task 는 건너뛴다(`skipped`). 지우면 점유를 반환할 정리가 없어진다.
        let keep = crate::runner_thread::stored_handle_ids(&*self.mem, workspace_id)?;
        let plan = self.store(&seq).plan_sweep(workspace_id, &filter, &keep)?;
        if dry_run {
            return Ok(plan);
        }
        self.store(&seq).apply_sweep_plan(workspace_id, &plan)?;
        self.evict_side_keys(workspace_id, plan.deleted.clone());
        Ok(plan)
    }

    fn evict_side_keys(&mut self, workspace_id: u32, task_ids: Vec<TaskId>) {
        if task_ids.is_empty() {
            return;
        }
        self.effects.0.push(TaskEffect::EvictSideKeys {
            access: self.svc.memory_access().clone(),
            workspace_id,
            task_ids,
        });
    }

    /// handle 이 남은 task id(이전 회차 종료 확인 중이거나 실행 중).
    pub fn stored_handle_ids(&mut self, workspace_id: u32) -> HashSet<TaskId> {
        crate::runner_thread::stored_handle_ids(&*self.mem, workspace_id).unwrap_or_else(|error| {
            tracing::warn!(%error, workspace_id, "stored handles not read");
            HashSet::new()
        })
    }

    /// task 한 건의 handle 이 남았는가. 키 하나만 읽는다.
    pub fn has_stored_handle(&mut self, workspace_id: u32, task_id: &TaskId) -> bool {
        crate::runner_host::has_stored_handle(&*self.mem, workspace_id, task_id)
    }

    /// 러너 실행 여부와 저장소의 실제 작업 수.
    pub fn runner_status(&mut self, scope: &TaskScope, workspace_id: u32) -> RunnerStatus {
        let counts = crate::runner_thread::count_ready_running_in(
            &mut *self.mem,
            scope.agent_seq(),
            workspace_id,
        );
        self.svc
            .runner_registry()
            .status_with(scope.waker_hub(), workspace_id, counts)
    }

    /// 호스트 러너의 상태와 호스트 전체의 실제 작업 수.
    pub fn host_runner_status(&mut self, scope: &TaskScope) -> RunnerStatus {
        let counts = self.host_task_counts(scope);
        self.svc.runner_registry().host_status_with(counts)
    }

    /// 호스트 전체의 Ready·Running task 수. 읽지 못하면 그 오류다.
    pub fn host_task_counts(&mut self, scope: &TaskScope) -> Result<(u32, u32), String> {
        crate::runner_thread::count_host_ready_running_in(&mut *self.mem, scope.agent_seq())
    }

    /// task 를 지정받은 workspace 전체(오름차순). 지금 없는 workspace 도 든다.
    pub fn task_workspaces(&mut self, scope: &TaskScope) -> Result<Vec<u32>, AgentError> {
        let seq = scope.agent_seq().clone();
        let workspaces: std::collections::BTreeSet<u32> = self
            .store(&seq)
            .list_runnable()?
            .iter()
            .map(|task| task.workspace_id)
            .collect();
        Ok(workspaces.into_iter().collect())
    }

    /// 외부 완료 신호를 기다리는 작업의 저장된 dispatch handle.
    pub fn dispatch_handle(
        &mut self,
        workspace_id: u32,
        task_id: &str,
    ) -> Option<tasty_agent::DispatchHandle> {
        crate::runner_host::load_dispatch_handle_in(&*self.mem, workspace_id, task_id)
    }

    /// custom 기록 한 줄을 지금 상한으로 저장한다. 세션 토큰으로 부른 agent 세션은 자기 세션에
    /// 지시를 보낸 회차에만 쓴다.
    pub fn report_append(
        &mut self,
        scope: &TaskScope,
        addr: &ReportAddress,
        text: &str,
        writer: Submitter,
    ) -> Result<AppendOutcome, AgentError> {
        let svc = self.svc;
        let bound_here = || crate::report::bound_here(svc, addr, writer);
        crate::runner_host::report_append(
            &mut *self.mem,
            scope.agent_seq(),
            svc.report_limits().get(),
            addr,
            text,
            0,
            bound_here,
        )
        .map(|(outcome, _)| outcome)
    }

    /// workflow 하나의 report. 범위는 [`ReportSelection`] 이 고른다(task 하나, 그 task 의 회차 하나).
    /// 세 kind 를 모두 받는다. `run` 이면 job 층(`run`)을 더 싣고 task 마다 그 job id(`job`)를 붙인다.
    /// 실행 머리를 읽지 못하면 그 오류를 그대로 낸다.
    pub fn workflow_report(
        &mut self,
        scope: &TaskScope,
        workspace_ids: &[u32],
        workflow_id: &str,
        selection: &ReportSelection,
        now_ms: u64,
    ) -> Result<Option<serde_json::Value>, AgentError> {
        let ReportSelection {
            task,
            attempt,
            include_raw,
        } = selection;
        let (task, attempt, include_raw) = (task.as_deref(), *attempt, *include_raw);
        let (workflow, tasks, run) = if let Some(run_id) = workflow_id.strip_prefix("w:") {
            let Some((summary, tasks, run)) =
                self.workflow_run_get(scope, workspace_ids, run_id, now_ms)?
            else {
                return Ok(None);
            };
            (summary, tasks, Some(run))
        } else {
            let Some((summary, tasks)) = self.workflow_get(scope, workspace_ids, workflow_id)?
            else {
                return Ok(None);
            };
            (summary, tasks, None)
        };
        let selected: Vec<_> = match task {
            None => {
                let by_id: std::collections::HashMap<_, _> =
                    tasks.iter().map(|t| (&t.id, t)).collect();
                workflow
                    .task_ids
                    .iter()
                    .filter_map(|id| by_id.get(id).copied())
                    .collect()
            }
            Some(id) => {
                let t = tasks.iter().find(|t| t.id == id).ok_or_else(|| {
                    AgentError::InvalidArgument(format!(
                        "task {id} is not in workflow {workflow_id}"
                    ))
                })?;
                vec![t]
            }
        };
        let seq = scope.agent_seq().clone();
        let store = self.store(&seq);
        let entries = selected
            .iter()
            .map(|t| {
                let mut entry = project_task(
                    t,
                    &store.report_blocks(t)?,
                    &store.sealed_autos(t)?,
                    attempt,
                    include_raw,
                    now_ms,
                );
                if let Some(view) = &run
                    && let Some(a) = &t.attempt
                    && attempt.is_none_or(|n| n == a.number)
                    && let Some(ids) = view.children.get(&a.id)
                {
                    entry["child_results"] = serde_json::to_value(store.child_summaries(t, ids)?)?;
                }
                if let (Some(job), Some(obj)) = (job_of(t), entry.as_object_mut()) {
                    obj.insert("job".to_string(), serde_json::json!(job));
                }
                Ok(entry)
            })
            .collect::<Result<Vec<_>, AgentError>>()?;
        let mut report = serde_json::json!({
            "workflow": workflow.id,
            "workspace_id": workflow.workspace_id,
            "name": workflow.name,
            "kind": workflow.kind,
            "attention":workflow.attention,
            "activity_counts":workflow.activity_counts,
            "tasks": entries,
        });
        if let Some(view) = run {
            report["attention"] = serde_json::to_value(&view.attention)?;
            report["run"] = serde_json::to_value(view)?;
        }
        Ok(Some(report))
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
