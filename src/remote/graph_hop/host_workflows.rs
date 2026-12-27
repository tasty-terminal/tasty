//! 호스트 하나의 workflow 실행과 그 task 실행을 한 번에 읽고, mirror 로 보낼 사본으로 줄인다.
//! 사본으로는 task 를 배정하거나 완료할 수 없다.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use tasty_ipc::graph_hop::{
    Gap, GraphHopMsg, MAX_BYTES, MAX_NODES, RemoteWorkflows, WorkflowScope,
};
use tasty_task_runtime::run_card::{CardReader, TaskDefCard, TaskRunCard};
use tasty_workflow::PinnedTask;
use tasty_workflow_runtime::view::{SlotWork, WorkflowRun};

use super::run_rows::{RunRow, pick_target, rows_of};

/// [`def_key`] → 정의의 보기.
pub(crate) type TaskDefs = BTreeMap<String, TaskDefCard>;

pub(crate) fn def_key(task: &PinnedTask) -> String {
    format!("{}@{}", task.task_id, task.version)
}

/// 두 기록은 한 시점의 것이다.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HostWorkflows {
    pub(crate) runs: Vec<WorkflowRun>,
    /// 해석하지 못한 실행의 id.
    pub(crate) unreadable: Vec<String>,
    /// task 실행 id → 보기.
    pub(crate) task_runs: BTreeMap<String, TaskRunCard>,
    /// task 실행이 없는 자리의 정의. 읽지 못한 정의는 없다.
    pub(crate) task_defs: TaskDefs,
    /// 러너가 도는가, 비정상 종료했는가.
    pub(crate) runner: (bool, bool),
    /// 목록의 행. [`Self::with_rows`] 가 채운다.
    pub(crate) rows: Vec<RunRow>,
    /// 한 프레임에 들지 않아 뺀 행의 수.
    pub(crate) rows_dropped: usize,
}

impl HostWorkflows {
    /// memory 요청의 본문 안에서 읽는다. 러너 상태는 부르는 쪽이 채운다.
    pub(crate) fn read(
        mem: &mut dyn tasty_memory::MemoryStorage,
        cards: &CardReader,
        now_ms: u64,
    ) -> Result<Self, String> {
        let listing = tasty_workflow_runtime::read::list(&*mem).map_err(|e| e.to_string())?;
        let ids: BTreeSet<String> = listing
            .runs
            .iter()
            .flat_map(|run| &run.jobs)
            .flat_map(|job| &job.slots)
            .filter_map(|slot| slot.task_run.clone())
            .collect();
        let task_runs = cards.read(mem, &ids, now_ms).map_err(|e| e.to_string())?;
        Ok(Self {
            runs: listing.runs,
            unreadable: listing.unreadable,
            task_runs,
            ..Self::default()
        })
    }

    /// 행을 센다. 끝나지 않은 실행의 시간은 `now_ms` 까지다.
    pub(crate) fn with_rows(mut self, now_ms: u64) -> Self {
        self.rows = rows_of(&self, now_ms);
        self
    }

    /// 요청이 읽는 것만 남긴다. 범위가 없는 요청은 행을 모르는 mirror 의 것이라 실행을 모두 남긴다. 행은 오래된
    /// 것부터 빼서 프레임에 맞추고, 실행 하나를 함께 싣는 답에서는 실행에 자리를 남긴다.
    pub(super) fn narrowed(self, scope: Option<&WorkflowScope>, now_ms: u64) -> Self {
        let Some(scope) = scope else {
            return self;
        };
        let mut host = self.with_rows(now_ms);
        match scope {
            WorkflowScope::Rows => {
                host.keep_run(None);
                let rows = std::mem::take(&mut host.rows);
                let limit = MAX_BYTES.saturating_sub(host.answer_bytes());
                host.rows = rows;
                host.drop_oldest_rows(limit);
            }
            WorkflowScope::Run { run_id } => {
                let picked = || pick_target(&host.rows).map(|row| row.run_id.clone());
                let run_id = run_id.clone().or_else(picked);
                host.keep_run(run_id.as_deref());
                host.drop_oldest_rows(MAX_BYTES / 4);
            }
        }
        host
    }

    /// 이 실행과 그 task 실행만 남긴다.
    fn keep_run(&mut self, run_id: Option<&str>) {
        self.runs.retain(|run| Some(run.run_id.as_str()) == run_id);
        let slots = self.runs.iter().flat_map(|run| &run.jobs);
        let used: BTreeSet<&str> = slots
            .flat_map(|job| &job.slots)
            .filter_map(|slot| slot.task_run.as_deref())
            .collect();
        self.task_runs.retain(|id, _| used.contains(id.as_str()));
    }

    /// 행을 `limit` 바이트 안에 맞춘다. 열린 실행과 최근에 바뀐 실행부터 남기고 차례는 바꾸지 않는다.
    fn drop_oldest_rows(&mut self, limit: usize) {
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        order.sort_by_key(|&at| std::cmp::Reverse(self.rows[at].keep_order()));
        // 목록의 괄호 둘. 행마다 뒤의 쉼표도 센다.
        let mut left = limit.saturating_sub(2);
        let mut kept = BTreeSet::new();
        for at in order {
            let Some(rest) = left.checked_sub(json_bytes(&self.rows[at]).saturating_add(1)) else {
                break;
            };
            left = rest;
            kept.insert(at);
        }
        self.rows_dropped = self.rows.len() - kept.len();
        let mut at = 0..;
        self.rows
            .retain(|_| at.next().is_some_and(|at| kept.contains(&at)));
    }

    /// task 실행이 없는 자리의 정의를 `definitions` 폴더에서 읽어 채운다. 파일을 읽으므로 화면 스레드와
    /// memory 요청의 본문에서 부르지 않는다.
    pub(crate) fn with_task_defs(mut self, definitions: Option<&Path>) -> Self {
        let Some(definitions) = definitions else {
            return self;
        };
        let slots = self.runs.iter().flat_map(|run| &run.jobs);
        for slot in slots.flat_map(|job| &job.slots) {
            let ran = slot.task_run.as_ref();
            let SlotWork::Task(task) = &slot.work else {
                continue;
            };
            let key = def_key(task);
            if ran.is_some_and(|id| self.task_runs.contains_key(id))
                || self.task_defs.contains_key(&key)
            {
                continue;
            }
            match TaskDefCard::read(definitions, &task.task_id, &task.version) {
                Ok(card) => {
                    self.task_defs.insert(key, card);
                }
                Err(error) => tracing::debug!("task definition {key} was not read: {error:?}"),
            }
        }
        self
    }

    /// mirror 로 보낼 사본. 실행의 입력 값과 job 의 결과, 명령의 인자를 빼고, 한 프레임에 들도록 출력을 줄인다.
    pub(super) fn for_remote(mut self) -> Result<Self, Gap> {
        let slots: usize = self
            .runs
            .iter()
            .flat_map(|run| &run.jobs)
            .map(|job| job.slots.len())
            .sum();
        if slots > MAX_NODES {
            return Err(Gap::Limit);
        }
        for run in &mut self.runs {
            run.inputs = serde_json::Value::Null;
            for job in &mut run.jobs {
                job.result = None;
            }
        }
        self.task_runs = self
            .task_runs
            .into_iter()
            .map(|(id, card)| (id, card.for_remote()))
            .collect();
        self.task_defs = self
            .task_defs
            .into_iter()
            .map(|(key, card)| (key, card.for_remote()))
            .collect();
        self.fit_a_frame();
        Ok(self)
    }

    /// 답이 한 프레임에 들 때까지 출력의 끝부분을 큰 것부터 비운다. 비운 양은 `output_dropped` 에 있다. 다 비워도
    /// 넘으면 답을 보낼 때 [`Gap::Limit`] 이 된다.
    fn fit_a_frame(&mut self) {
        let mut size = self.answer_bytes();
        if size <= MAX_BYTES {
            return;
        }
        let cards = self.task_runs.values_mut();
        let mut outputs: Vec<_> = cards
            .flat_map(TaskRunCard::outputs)
            .map(|output| (output.bytes(), output))
            .collect();
        outputs.sort_by_key(|(bytes, _)| std::cmp::Reverse(*bytes));
        for (bytes, mut output) in outputs {
            if size <= MAX_BYTES {
                return;
            }
            output.empty();
            size = size.saturating_sub(bytes).saturating_add(output.bytes());
        }
    }

    /// 이것을 실은 답의 크기. 번호는 가장 긴 것으로 센다.
    fn answer_bytes(&self) -> usize {
        let empty = GraphHopMsg::GraphWorkflowResult {
            request_id: u64::MAX,
            instance: tasty_ipc::instance::instance_id().into(),
            result: Ok(RemoteWorkflows {
                workspace: u32::MAX,
                runs: serde_json::Value::Null,
                unreadable: Vec::new(),
                task_runs: serde_json::Value::Null,
                task_defs: serde_json::Value::Null,
                runner: (false, false),
                rows: serde_json::Value::Bool(true),
                rows_dropped: u32::MAX,
            }),
        };
        [
            json_bytes(&empty),
            json_bytes(&self.runs),
            json_bytes(&self.unreadable),
            json_bytes(&self.task_runs),
            json_bytes(&self.task_defs),
            json_bytes(&self.rows),
        ]
        .into_iter()
        .fold(0, usize::saturating_add)
    }
}

fn json_bytes(value: &impl serde::Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

/// 시각의 epoch ms. 표현할 수 없으면 0 이다.
pub(crate) fn now_ms() -> u64 {
    tasty_utils::time::since_epoch(tasty_utils::time::now_system())
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(all(test, feature = "gui"))]
#[path = "tests/host_workflows_tests.rs"]
mod tests;
