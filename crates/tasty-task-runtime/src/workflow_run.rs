//! workflow 실행 판정을 부르는 자리. 판정 자체(멱등, 원자 묶음 하나)는 `TaskStore` 에 있다.
//!
//! 판정은 세 곳에서 돈다. (1) 실행에 속한 task 의 종결 알림을 소비할 때: ack 와 같은 writer 단위
//! 안에서 판정하고 판정 묶음이 확정됐을 때만 ack 한다(`terminal_recovery`). (2) runner tick: workspace
//! 마다 [`JUDGE_INTERVAL`] 에 한 번 열린 실행 전체를 판정한다. 알림이 남았거나 첫 job 열기가 실패한
//! 실행을 후속 요청 없이 다시 연다. (3) runner 복원 경계(부팅·수동 시작).
//!
//! 리소스를 선언한 job 은 돌려줄 세션이 실제로 열려 있는지 알아야 종결한다. 그 상태는 (2)·(3)이
//! 판정 직전에 provider 에 물어 잰다. (1)은 writer 단위 안이라 묻지 못해 그런 job 의 종결을 (2)에 맡긴다.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use serde_json::json;
use tasty_agent::TaskStore;
use tasty_agent::task::workflow::resources::{SessionProbe, SessionState};
use tasty_memory::{HOST_OWNER, MemoryStorage};

use crate::runner_host::RunnerContext;

/// runner tick 이 열린 실행을 다시 판정하는 주기.
pub(crate) const JUDGE_INTERVAL: Duration = Duration::from_secs(5);

/// 종결 알림 소비가 쓰는 task id 순번. 판정이 새 task 를 만들 때(inline fallback) 저장된 id 와
/// 겹치지 않는 id 를 고르므로 runner 의 순번과 따로 써도 된다.
static ACK_SEQ: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 종결 알림을 ack 하기 전에 그 task 의 실행을 판정한다. 판정 묶음이 확정됐으면 `Some`이고, 그
/// 값은 판정이 task 를 종결로 바꿨는지다(새 종결 알림이 생겼다). 거절·실패면 `None` 이라 알림을
/// 남겨 다음 소비나 tick 이 다시 판정하게 한다.
pub(crate) fn judge_before_ack(
    mem: &mut dyn MemoryStorage,
    workspace: u32,
    run_id: &str,
) -> Option<bool> {
    let mut store = TaskStore::new(mem, HOST_OWNER, &ACK_SEQ);
    match store.judge_workflow_run(workspace, run_id, now_ms()) {
        Ok(report) => Some(report.tasks.iter().any(|t| t.state.is_terminal())),
        Err(error) => {
            tracing::warn!(%error, run_id, "workflow judgment failed; the terminal notice stays");
            None
        }
    }
}

/// 판정 직전에 잰 세션 상태. 잰 시각보다 늦게 끝난 task 가 있는 job 은 이 값으로 종결하지 않는다.
struct MeasuredSessions {
    at_ms: u64,
    states: HashMap<u32, SessionState>,
}

impl SessionProbe for MeasuredSessions {
    fn state(&self, surface: u32, since_ms: u64) -> Option<SessionState> {
        if self.at_ms < since_ms {
            return None;
        }
        self.states.get(&surface).copied()
    }
}

/// 리소스를 선언한 job 이 돌려줄 수 있는 세션의 상태를 provider 에 묻는다. 판정은 저장소 쓰기
/// 안에서 돌아 물을 수 없으므로 그 전에 잰다. 답이 없으면 `Unknown` 으로 남겨 job 종결을 막지 않는다.
fn measure_sessions(ctx: &RunnerContext, workspace_id: u32) -> MeasuredSessions {
    let seq = ctx.agent_seq.clone();
    let sessions = ctx
        .with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER, seq.as_ref()).workflow_sessions_to_measure(workspace_id)
        })
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "agent runner ws{workspace_id}: workflow sessions not read");
            Vec::new()
        });
    let at_ms = now_ms();
    let states = sessions
        .into_iter()
        .map(|(provider, surface)| {
            let method = format!("{provider}.state");
            let state = match ctx.dispatch_plugin(&method, json!({ "surface_id": surface })) {
                Ok(v) => match v.get("state").and_then(|s| s.as_str()) {
                    Some("exited") => SessionState::Closed,
                    Some(_) => SessionState::Open,
                    None => SessionState::Unknown,
                },
                Err(e) => {
                    tracing::debug!("workflow resource {method} s{surface}: {e}");
                    SessionState::Unknown
                }
            };
            (surface, state)
        })
        .collect();
    MeasuredSessions { at_ms, states }
}

/// 열린 실행 전체를 판정한다. 판정이 무언가 확정했으면 종결 알림 전달을 맞춘다. 앞선 판정이
/// 거절돼 ack 하지 못하고 남긴 알림은 이번 판정이 새 종결 task 를 만들지 않아도(마지막 job 의
/// 결과와 실행 머리만 굳힘) 여기서 다시 소비된다. 실행이 끝나면 다음 tick 은 그 실행을 보지 않는다.
pub(crate) fn judge_open_runs(ctx: &RunnerContext, workspace_id: u32) {
    let measured = measure_sessions(ctx, workspace_id);
    let seq = ctx.agent_seq.clone();
    let now = now_ms();
    let outcome = ctx.with_memory(move |mem| {
        TaskStore::new(mem, HOST_OWNER, seq.as_ref()).judge_open_workflow_runs_with(
            workspace_id,
            now,
            &measured,
        )
    });
    let runs = match outcome {
        Ok(runs) => runs,
        Err(error) => {
            tracing::warn!(%error, "agent runner ws{workspace_id}: workflow judgment skipped");
            return;
        }
    };
    let mut changed = Vec::new();
    let mut wrote = false;
    for (run_id, result) in runs {
        match result {
            Ok(report) => {
                wrote |= report.written > 0;
                if !report.opened.is_empty() || !report.finished.is_empty() {
                    tracing::info!(
                        run_id,
                        opened = ?report.opened,
                        finished = ?report.finished,
                        "agent runner ws{workspace_id}: workflow judged"
                    );
                }
                changed.extend(report.tasks);
            }
            Err(error) => {
                tracing::warn!(%error, run_id, "agent runner ws{workspace_id}: workflow judgment failed")
            }
        }
    }
    if wrote || changed.iter().any(|t| t.state.is_terminal()) {
        ctx.fire_terminal_tasks(workspace_id, changed);
    }
}
