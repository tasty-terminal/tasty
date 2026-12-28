//! 마스터가 자기에게 맡긴 실행 가운데, 맡긴 task 실행이 더는 기다리지 않는 것을 닫는다.
//!
//! 여러 자리를 한 머신에 맡기면 그 머신에 `placed:` 로 시작하는 요청 키의 실행이 따로 생긴다. 밖의 결과를 채우는 것도
//! 멈추는 것도 맡긴 task 실행이 하므로, 그 기록이 사라지면 결과를 기다리던 실행은 스스로 끝나지 못한다. 맡긴 task
//! 실행의 기록이 이 머신에 있는 것만 가릴 수 있어, 다른 마스터에게서 맡은 실행은 건드리지 않는다.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tasty_network_nodes::WorkflowNodes;
use tasty_network_runtime::NetworkNodes;
use tasty_task_runtime::{PlacedKey, TaskService};
use tasty_workflow::RunState;
use tasty_workflow_runtime::read;

use super::Workflows;

/// 켠 뒤 처음 찾기까지. 켤 때 앞 프로세스의 일을 이어받고 네트워크 상태를 읽는 것과 겹치지 않게 한다.
pub(super) const FIRST_AFTER: Duration = Duration::from_secs(60);
/// 다시 찾는 간격. 실행 기록을 모두 읽는 일이고 드물게만 생기므로 자주 하지 않는다.
pub(super) const EVERY: Duration = Duration::from_secs(600);
/// 만든 지 이만큼 지나지 않은 실행은 두고 본다.
const YOUNG: Duration = Duration::from_secs(60);

pub(crate) struct Orphans {
    own: Workflows,
    tasks: TaskService,
    network: NetworkNodes,
}

impl Orphans {
    pub(crate) fn new(own: Workflows, tasks: TaskService, network: NetworkNodes) -> Self {
        Self {
            own,
            tasks,
            network,
        }
    }

    /// 남은 실행을 찾아 취소한다. 읽지 못했거나 가릴 수 없는 것은 그대로 두고 다음에 다시 본다.
    pub(crate) fn close(&self, now_ms: u64) {
        // 마스터가 아니면 맡긴 task 실행의 기록이 다른 머신에 있다.
        if !self.network.is_master() {
            return;
        }
        let listed = self.own.memory.run_blocking(0, |mem| read::list(&*mem));
        let found = match listed.map_err(|error| error.to_string()) {
            Ok(Ok(found)) => found,
            Ok(Err(error)) => {
                tracing::warn!(%error, "workflow runs left by placed tasks were not looked for");
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "workflow runs left by placed tasks were not looked for");
                return;
            }
        };
        let young = u64::try_from(YOUNG.as_millis()).unwrap_or(u64::MAX);
        for run in found.runs {
            if self.own.stopping.load(Ordering::Acquire) {
                return;
            }
            let Some(key) = run.request_key.filter(|key| key.starts_with("placed:")) else {
                continue;
            };
            let skip = run.state != RunState::Open
                || now_ms.saturating_sub(run.created_at) < young
                || self.own.undecided.contains(&run.run_id);
            if skip || !self.abandoned(&key) {
                continue;
            }
            match self.own.stop_run(&run.run_id) {
                Ok(()) => tracing::warn!(
                    run_id = %run.run_id, %key,
                    "a workflow run was cancelled because the task that placed it no longer waits for it"
                ),
                Err(error) => tracing::warn!(
                    run_id = %run.run_id, %key, %error,
                    "a workflow run left by a placed task was not cancelled"
                ),
            }
        }
    }

    /// 이 머신이 맡겼고, 맡긴 task 실행이 더는 기다리지 않는 키인가. 알 수 없으면 거짓이다.
    fn abandoned(&self, key: &str) -> bool {
        match self.network.entrusted_by_another(key) {
            Ok(false) => {}
            Ok(true) => return false,
            Err(error) => {
                tracing::debug!(%key, %error, "who placed a workflow run is not known");
                return false;
            }
        }
        match self.tasks.placed_key(key) {
            Ok(PlacedKey::Abandoned) => true,
            Ok(PlacedKey::Awaited | PlacedKey::Foreign) => false,
            Err(error) => {
                tracing::debug!(%key, %error, "whether a placed task waits is not known");
                false
            }
        }
    }
}
