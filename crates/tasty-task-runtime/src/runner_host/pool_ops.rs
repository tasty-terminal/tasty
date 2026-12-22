//! 저장소 본문이 정한 풀 요소의 정리를 본문 밖에서 실행한다.
//!
//! memory writer 의 본문은 busy 나 같은 묶음의 다른 요청 때문에 다시 실행될 수 있어 저장소 밖의 효과를 내지
//! 않는다. 풀의 배정을 바꾸는 일은 배정 표 파일을 쓰므로 그런 효과다. 그래서 본문은 task 의 상태를 읽고 무엇을
//! 할지만 여기에 적고([`PoolOps`]), 본문이 끝난 뒤에 호출자가 적힌 것을 실행한다
//! ([`super::RunnerContext::settling`]). 본문이 다시 실행되면 앞 실행이 적은 것은 버린다.
//!
//! 적힌 일은 실행할 때의 배정을 보고 한다(그 주인이 쥔 요소만 옮기거나 돌려준다). 본문과 실행 사이에 호스트가
//! 멈추면 요소는 끝난 task 에 이어진 채 남고, 다시 뜬 뒤의 주기 점검이 정리한다. writer 가 본문의 결과를 확정하지
//! 못했으면 적힌 것을 실행하지 않는다. 본문과 실행 사이에 그 task 가 다시 시작되지 않게 하는 표지와, 받는 task 가
//! 그 사이 끝난 경우의 처리는 [`super::RunnerContext::settling`] 에 있다.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::pool::{Moved, Owner, PoolManager};

static POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 본문 밖에서 할 일 하나.
enum ElementOp {
    /// 끝난 task 의 요소를 받는 task 로 옮긴다. 옮기지 못했고 쓰지 못한 것도 아니면 풀로 돌려준다.
    HandOn {
        pool: String,
        element: String,
        from: Owner,
        to: Owner,
    },
    /// 그 주인이 쥔 요소를 풀로 돌려준다. `why` 가 있으면 돌려줬을 때 경고로 남긴다.
    Return {
        pool: String,
        element: String,
        from: Owner,
        why: Option<String>,
    },
    /// task 가 쥔 요소를 모두 돌려준다(넘기지 못해 이어 둔 것은 빼고).
    ReturnAll { workspace_id: u32, task_id: String },
}

/// 본문이 적어 두는 풀 요소의 정리. 복제본은 같은 목록을 가리킨다.
#[derive(Clone)]
pub(crate) struct PoolOps {
    pools: PoolManager,
    ops: Arc<Mutex<Vec<ElementOp>>>,
}

impl PoolOps {
    pub(crate) fn new(pools: PoolManager) -> Self {
        Self {
            pools,
            ops: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn list(&self) -> MutexGuard<'_, Vec<ElementOp>> {
        tasty_utils::poison::recover_mutex(self.ops.lock(), "pool ops", &POISON_REPORTED)
    }

    /// 배정을 읽는 데 쓰는 관리자. 본문에서는 읽기만 한다.
    pub(crate) fn pools(&self) -> &PoolManager {
        &self.pools
    }

    /// 본문의 실행을 시작한다. 앞 실행이 적은 것을 버린다.
    pub(crate) fn begin(&self) {
        self.list().clear();
    }

    pub(crate) fn hand_on(&self, pool: &str, element: &str, from: Owner, to: Owner) {
        self.list().push(ElementOp::HandOn {
            pool: pool.to_string(),
            element: element.to_string(),
            from,
            to,
        });
    }

    pub(crate) fn give_back(&self, pool: &str, element: &str, from: Owner, why: Option<String>) {
        self.list().push(ElementOp::Return {
            pool: pool.to_string(),
            element: element.to_string(),
            from,
            why,
        });
    }

    pub(crate) fn give_back_all(&self, workspace_id: u32, task_id: &str) {
        self.list().push(ElementOp::ReturnAll {
            workspace_id,
            task_id: task_id.to_string(),
        });
    }

    /// 적힌 것을 적힌 순서대로 실행한다. 본문이 끝나고 writer 가 그 결과를 확정한 뒤에 부른다. 요소를 넘겨받은
    /// (workspace, task id)를 돌려준다. 호출자는 그 task 가 그 사이 끝나지 않았는지 다시 본다.
    pub(crate) fn apply(&self) -> Vec<(u32, String)> {
        let mut handed = Vec::new();
        let ops = std::mem::take(&mut *self.list());
        for op in ops {
            match op {
                ElementOp::HandOn {
                    pool,
                    element,
                    from,
                    to,
                } => match self.pools.try_transfer(&pool, &element, &from, to.clone()) {
                    Moved::Done(_) => {
                        if let Owner::Task {
                            workspace_id,
                            task_id,
                            ..
                        } = to
                        {
                            handed.push((workspace_id, task_id));
                        }
                    }
                    // 받는 task 가 있는데 배정 표에 쓰지 못했다. 풀로 돌려주면 그 task 가 받을 것이 없어진다.
                    // 앞 task 에 이어 둔 채로 둔다: 받는 task 가 실행 전에 넘겨받거나 다음 정리가 다시 옮긴다.
                    Moved::NotSaved => tracing::warn!(
                        "pool '{pool}': element '{element}' not handed on, the assignment record was \
                         not written; it stays connected until it can be"
                    ),
                    Moved::NotHeld => {
                        if self.pools.release(&pool, &element, &from).is_ok() {
                            tracing::debug!("pool '{pool}': element '{element}' returned");
                        }
                    }
                },
                ElementOp::Return {
                    pool,
                    element,
                    from,
                    why,
                } => {
                    if self.pools.release(&pool, &element, &from).is_ok()
                        && let Some(why) = why
                    {
                        tracing::warn!("pool '{pool}': element '{element}' {why}; returned");
                    }
                }
                ElementOp::ReturnAll {
                    workspace_id,
                    task_id,
                } => {
                    for (pool, element) in self.pools.release_task(workspace_id, &task_id) {
                        tracing::info!(
                            "pool '{pool}': element '{element}' returned, task {task_id} stopped"
                        );
                    }
                }
            }
        }
        handed.dedup();
        handed
    }
}
