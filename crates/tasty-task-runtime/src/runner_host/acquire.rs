//! 실행 전 점유(lease·semaphore) 획득과 종결 뒤 점유·handle 반환.

use std::collections::HashMap;

use tasty_agent::{AgentError, ElasticSpec, LeaseMode, LeaseStore, SemaphoreStore, Task, TaskId};
use tasty_memory::writer::Blocked;
use tasty_memory::{HOST_OWNER, MemoryStorage};

use super::HostExecutor;
use super::holdings::{Held, release_stored};
use super::ttl_renewal::Holding;

impl HostExecutor {
    /// semaphore metadata가 없으면 None, 얻었으면 Some(true), 부족하면 Some(false)다. 잘못된 name·저장소 오류는 Err다.
    pub(super) fn try_acquire_semaphore(&mut self, task: &Task) -> Result<Option<bool>, String> {
        let Some(meta) = task.metadata.get("semaphore").and_then(|v| v.as_object()) else {
            return Ok(None);
        };
        let name = meta
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "semaphore metadata: missing 'name'".to_string())?;
        let holder = meta
            .get("holder")
            .and_then(|v| v.as_str())
            .unwrap_or(task.id.as_str());
        // TTL을 생략하면 자동 만료시키지 않는다.
        let ttl_ms = meta.get("ttl_ms").and_then(|v| v.as_u64());
        let name = name.to_string();
        let holder = holder.to_string();
        let ws = task.workspace_id;
        let now = self.holding_clock.now_ms();
        let (n, h) = (name.clone(), holder.clone());
        let result = self.ctx.store(move |mem| {
            let mut store = SemaphoreStore::new(mem, HOST_OWNER);
            store
                .acquire(ws, &n, &h, ttl_ms, now)
                .map(|o| o.acquired)
                .map_err(|e| e.to_string())
        });
        let acquired = match result {
            Ok(acquired) => acquired?,
            // 접수되지 않았거나 확정되지 않았다. 저장 오류와 같이 다룬다.
            // writer 가 접수하지 않았다(종료 중). 바뀐 것이 없어 다음 tick 으로 미룬다.
            Err(Blocked::Refused(_)) => return Ok(Some(false)),
            // 확정되지 않았다. 저장 오류와 같이 다룬다.
            Err(blocked @ Blocked::Storage(_)) => return Err(blocked.to_string()),
            // 얻었는지 모른다. 같은 holder 로 다시 얻으면 갱신이라 돌려준 뒤 다음 tick 에 다시 얻는다.
            // 확정되지 않은 점유로 회차를 시작하지 않는다.
            Err(Blocked::Unknown(_)) => {
                self.release_unknown(Holding::Permit, Held::new(ws, name, holder, None), &task.id);
                return Ok(Some(false));
            }
        };
        if acquired {
            self.keep(
                Holding::Permit,
                &task.id,
                Held::new(ws, name, holder, Some(now)),
                ttl_ms,
                now,
            );
        }
        Ok(Some(acquired))
    }

    /// resource 하나 또는 candidates 목록에서 자원을 얻는다. holder 기본값은 task ID다.
    /// elastic을 명시해야 후보를 자동 추가하며 생략하면 고정 목록만 사용한다.
    /// Block 충돌은 Some(false), Fail 충돌과 설정·저장소 오류는 Err다. 획득한 자원은 held_leases에 기록한다.
    pub(super) fn try_acquire_lease(&mut self, task: &Task) -> Result<Option<bool>, String> {
        let Some(meta) = task.metadata.get("lease").and_then(|v| v.as_object()) else {
            return Ok(None);
        };
        let candidates: Vec<String> = if let Some(arr) = meta.get("candidates") {
            let arr = arr
                .as_array()
                .ok_or_else(|| "lease metadata: 'candidates' must be an array".to_string())?;
            arr.iter()
                .map(|v| {
                    v.as_str().map(str::to_string).ok_or_else(|| {
                        "lease metadata: 'candidates' entries must be strings".to_string()
                    })
                })
                .collect::<Result<Vec<_>, String>>()?
        } else {
            let resource = meta
                .get("resource")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "lease metadata: missing 'resource' or 'candidates'".to_string())?;
            vec![resource.to_string()]
        };
        if candidates.is_empty() {
            return Err("lease metadata: 'candidates' must be non-empty".to_string());
        }
        let holder = meta
            .get("holder")
            .and_then(|v| v.as_str())
            .unwrap_or(task.id.as_str());
        let ttl_ms = meta.get("ttl_ms").and_then(|v| v.as_u64());
        let mode = match meta.get("mode").and_then(|v| v.as_str()) {
            Some("fail") => LeaseMode::Fail,
            // 점유가 부족하면 다음 tick에서 다시 시도하도록 기본 모드는 Block이다.
            None | Some("block") => LeaseMode::Block,
            Some(other) => {
                return Err(format!(
                    "lease metadata: invalid mode '{other}' (expected 'fail'|'block')"
                ));
            }
        };
        let elastic: Option<ElasticSpec> = match meta.get("elastic") {
            None => None,
            Some(v) => {
                let obj = v
                    .as_object()
                    .ok_or_else(|| "lease metadata: 'elastic' must be an object".to_string())?;
                let max_candidates = match obj.get("max_candidates") {
                    None => None,
                    Some(v) => Some(v.as_u64().ok_or_else(|| {
                        "lease metadata: 'elastic.max_candidates' must be a non-negative integer"
                            .to_string()
                    })? as u32),
                };
                let overflow_prefix = match obj.get("overflow_prefix") {
                    None => None,
                    Some(v) => Some(
                        v.as_str()
                            .ok_or_else(|| {
                                "lease metadata: 'elastic.overflow_prefix' must be a string"
                                    .to_string()
                            })?
                            .to_string(),
                    ),
                };
                Some(ElasticSpec {
                    max_candidates,
                    overflow_prefix,
                })
            }
        };
        let holder = holder.to_string();
        let ws = task.workspace_id;
        let now = self.holding_clock.now_ms();
        let (pool, h) = (candidates.clone(), holder.clone());
        let result = self.ctx.store(move |mem| {
            let mut store = LeaseStore::new(mem, HOST_OWNER);
            match store.acquire_any(ws, &pool, &h, ttl_ms, mode, elastic.as_ref(), now) {
                Ok(o) => Ok((o.acquired, o.resource)),
                Err(AgentError::LeaseConflict { resource, holder }) => {
                    Err(format!("lease conflict: '{resource}' held by '{holder}'"))
                }
                Err(AgentError::LeasePoolExhausted { candidates, holder }) => Err(format!(
                    "lease pool exhausted: none of {candidates:?} available for '{holder}'"
                )),
                Err(e) => Err(e.to_string()),
            }
        });
        let (acquired, resource) = match result {
            Ok(acquired) => acquired?,
            // writer 가 접수하지 않았다(종료 중). 바뀐 것이 없어 다음 tick 으로 미룬다.
            Err(Blocked::Refused(_)) => return Ok(Some(false)),
            // 확정되지 않았다. 저장 오류와 같이 다룬다.
            Err(blocked @ Blocked::Storage(_)) => return Err(blocked.to_string()),
            // 어느 후보를 얻었는지 모른다. 후보마다 같은 holder 의 점유를 돌려준 뒤 다음 tick 에 다시 얻는다.
            Err(Blocked::Unknown(_)) => {
                for resource in &candidates {
                    let held = Held::new(ws, resource.clone(), holder.clone(), None);
                    self.release_unknown(Holding::Lease, held, &task.id);
                }
                return Ok(Some(false));
            }
        };
        if acquired {
            let resource = resource.expect("acquire_any: acquired=true implies resource");
            self.keep(
                Holding::Lease,
                &task.id,
                Held::new(ws, resource, holder, Some(now)),
                ttl_ms,
                now,
            );
        }
        Ok(Some(acquired))
    }

    pub(super) fn held(&mut self, kind: Holding) -> &mut HashMap<TaskId, Held> {
        match kind {
            Holding::Permit => &mut self.held_permits,
            Holding::Lease => &mut self.held_leases,
        }
    }

    /// 얻은 점유를 기록한다. 같은 holder 의 재획득은 저장소의 획득 시각을 바꾸므로 그
    /// 점유를 함께 쥔 task 의 기록도 맞춘다.
    fn keep(&mut self, kind: Holding, task_id: &TaskId, new: Held, ttl_ms: Option<u64>, now: u64) {
        let held = self.held(kind);
        for other in held.values_mut().filter(|other| other.is_same(&new)) {
            other.since = new.since;
        }
        held.insert(task_id.clone(), new);
        if let Some(ttl) = ttl_ms {
            self.track_renewal(task_id, kind, ttl, now);
        }
    }

    /// 이 executor 가 얻은 점유를 돌려준다. 저장하지 못하면 기록을 남겨 다음 tick 이 다시 돌려준다. `late` 는 그렇게
    /// 다시 하는 반환이다. 그 사이 다른 쪽이 같은 holder 로 얻은 점유는 풀지 않고 자기 기록만 지운다.
    pub(super) fn release_held(&mut self, kind: Holding, task_id: &TaskId, late: bool) {
        self.ttl_renewals.remove(&(task_id.clone(), kind));
        let all = self.held(kind);
        let Some(held) = all.get(task_id).cloned() else {
            return;
        };
        let shared = |(id, other): (&TaskId, &Held)| id != task_id && other.is_same(&held);
        if late && all.iter().any(shared) {
            all.remove(task_id);
            return;
        }
        let what = held.describe(kind);
        let release = move |mem: &mut dyn MemoryStorage| release_stored(mem, kind, &held, late);
        match self.ctx.with_memory(release) {
            Ok(()) => drop(self.held(kind).remove(task_id)),
            Err(e) => self.owe(task_id, late, &what, &e),
        }
    }

    pub(super) fn release_resources(&mut self, task_id: &TaskId) {
        // permit뿐 아니라 lease·저장된 handle도 정리한다. 프로세스는 이미 끝났다(release_permit).
        self.run_procs.remove(task_id);
        self.confirmed_ends.remove(task_id);
        self.close_finished_session(task_id);
        self.late.forget(task_id);
        self.forget_renewals(task_id);
        if let Some(ws) = self.held_turns.remove(task_id) {
            self.ctx.agent_turns.release(ws, task_id);
        }
        self.release_holdings(task_id);
    }

    /// lease·permit·예산을 돌려주고, 모두 돌려준 뒤에만 handle 을 지운다. 하나라도 저장하지 못하면
    /// handle 을 남긴다. 다음 tick([`Self::retry_releases`])이 다시 돌려주고, 그 전에 러너가 끝나면
    /// 남은 handle 을 보는 정리가 돌려준다. 이미 다시 돌려줄 차례를 기다리는 task 는 그때까지 시도하지 않는다.
    fn release_holdings(&mut self, task_id: &TaskId) {
        if self.release_due.contains(task_id) {
            return;
        }
        self.return_holdings(task_id, false);
        if !self.release_due.contains(task_id) {
            self.evict_handle(task_id);
        }
    }

    fn return_holdings(&mut self, task_id: &TaskId, late: bool) {
        self.release_held(Holding::Permit, task_id, late);
        self.release_held(Holding::Lease, task_id, late);
        self.release_budget(task_id, late);
    }

    /// 앞 tick 에 저장하지 못한 점유 반환을 한 번씩 다시 한다. 새로 놓는 점유보다 먼저 불러야 같은 tick 에
    /// 두 번 시도하지 않는다.
    pub(crate) fn retry_releases(&mut self) {
        for task_id in std::mem::take(&mut self.release_due) {
            self.return_holdings(&task_id, true);
            // 또 돌려주지 못한 것이 있으면 `owe` 가 다시 넣어 둔다.
            if !self.release_due.contains(&task_id) {
                tracing::info!("agent task {task_id}: holdings settled after an earlier failure");
                self.evict_handle(&task_id);
            }
        }
    }

    /// 돌려주지 못한 점유가 있는 task 로 둔다. 경고는 처음 실패할 때만 남긴다.
    pub(super) fn owe(
        &mut self,
        task_id: &TaskId,
        late: bool,
        what: &str,
        error: &dyn std::fmt::Display,
    ) {
        if late {
            tracing::debug!("{what} of task {task_id} still not released: {error}");
        } else {
            tracing::warn!(
                "{what} of task {task_id} not released, retried every tick until it is: {error}"
            );
        }
        self.release_due.insert(task_id.clone());
    }

    /// 결과 불명으로 끝난 획득을 되돌린다. 같은 holder 의 점유만 돌려주므로 얻지 못했으면 바뀌는 것이
    /// 없다. 돌려주지 못하면 로그를 남긴다. 다음 획득이 같은 holder 로 갱신하고 회차가 끝날 때 돌려준다.
    fn release_unknown(&self, kind: Holding, held: Held, task_id: &TaskId) {
        let what = held.describe(kind);
        let release = move |mem: &mut dyn MemoryStorage| release_stored(mem, kind, &held, false);
        if let Err(e) = self.ctx.with_memory(release) {
            tracing::warn!(
                "agent task {task_id}: {what} with an unknown acquire not released: {e}"
            );
        }
    }
}
