//! 한 묶음으로 쓸 변경을 메모리에 모은다.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use super::Report;
use super::ask::{Ask, Todo};
use crate::entrust;
use crate::error::{Error, Result};
use crate::plan::{Slot, Template, Work, contract_of};
use crate::ports::{Host, PinnedTask, RunStore, TaskContract, Write};
use crate::record::{
    BundleRecord, HeldBy, JobRecord, PendingRelease, RUN_FORMAT, RunRecord, RunState, RunView,
    SLOT_KEY_PREFIX, SlotRecord, TaskRunOwner, encode, get, index_key, release_key, run_key,
};
use crate::resolve::RunInputs;
use crate::runners::Runners;

/// 이어서 판정할 것.
pub(super) enum Step {
    /// 실행 하나의 job 과 자리.
    Judge(String),
    /// 하위 실행을 기다리는 호출 자리(실행 id, 자리 id).
    Advance(String, String),
}

struct Loaded {
    view: RunView,
    /// 읽었을 때의 기록. 바뀐 것만 쓰려고 견준다.
    before: BTreeMap<String, Value>,
}

/// 확정할 쓰기와 그 뒤에 할 일.
pub(super) struct Done {
    pub writes: Vec<Write>,
    pub todo: Todo,
    pub report: Report,
}

pub(super) struct Batch<'b> {
    pub store: &'b dyn RunStore,
    pub runners: Runners<'b>,
    pub host: &'b dyn Host,
    pub now: u64,
    runs: BTreeMap<String, Loaded>,
    contracts: BTreeMap<PinnedTask, Rc<TaskContract>>,
    pub steps: Vec<Step>,
    /// 자리 색인과 회수 기록. 값이 없으면 지운다.
    others: BTreeMap<String, Option<Value>>,
    pub todo: Todo,
    pub report: Report,
    next_run: usize,
}

impl<'b> Batch<'b> {
    pub fn new(store: &'b dyn RunStore, runners: Runners<'b>, host: &'b dyn Host) -> Self {
        Self {
            store,
            runners,
            host,
            now: host.now_ms(),
            runs: BTreeMap::new(),
            contracts: BTreeMap::new(),
            steps: Vec::new(),
            others: BTreeMap::new(),
            todo: Todo::default(),
            report: Report::default(),
            next_run: 0,
        }
    }

    fn loaded(&mut self, run_id: &str) -> Result<Option<&mut Loaded>> {
        if !self.runs.contains_key(run_id) {
            let Some(view) = RunView::load(self.store, run_id)? else {
                return Ok(None);
            };
            let before = view.entries()?;
            self.runs
                .insert(run_id.to_string(), Loaded { view, before });
        }
        Ok(self.runs.get_mut(run_id))
    }

    pub fn has_run(&mut self, run_id: &str) -> Result<bool> {
        Ok(self.loaded(run_id)?.is_some())
    }

    pub fn view_mut(&mut self, run_id: &str) -> Result<&mut RunView> {
        self.loaded(run_id)?
            .map(|l| &mut l.view)
            .ok_or_else(|| Error::RunNotFound(run_id.to_string()))
    }

    pub fn view(&mut self, run_id: &str) -> Result<&RunView> {
        self.view_mut(run_id).map(|v| &*v)
    }

    pub fn slot_mut(&mut self, run_id: &str, slot_id: &str) -> Result<&mut SlotRecord> {
        let missing = || Error::SlotNotFound {
            run_id: run_id.to_string(),
            slot_id: slot_id.to_string(),
        };
        self.view_mut(run_id)?
            .slots
            .get_mut(slot_id)
            .ok_or_else(missing)
    }

    /// 자리의 정의. 실행의 구조는 제출 뒤에 바뀌지 않는다.
    pub fn slot_def(&mut self, run_id: &str, slot_id: &str) -> Result<&Slot> {
        let missing = Error::SlotNotFound {
            run_id: run_id.to_string(),
            slot_id: slot_id.to_string(),
        };
        let view = self.view(run_id)?;
        let (j, s) = view.locate(slot_id).ok_or(missing)?;
        Ok(&view.run.jobs[j].slots[s])
    }

    pub fn contract(&mut self, work: &Work) -> Result<Rc<TaskContract>> {
        let tasks = self.runners.definitions();
        let Work::Task(pinned) = work else {
            return contract_of(work, tasks);
        };
        if let Some(known) = self.contracts.get(pinned) {
            return Ok(known.clone());
        }
        let contract = contract_of(work, tasks)?;
        self.contracts.insert(pinned.clone(), contract.clone());
        Ok(contract)
    }

    /// 새 실행의 기록. [`Self::add_run`] 으로 넣기 전에는 아무것도 바뀌지 않는다.
    /// `local` 이면 모든 자리를 이 머신에서 돌린다.
    pub fn new_run(
        &mut self,
        template: Template,
        inputs: RunInputs,
        local: bool,
    ) -> Result<RunRecord> {
        let bundles = if local {
            Vec::new()
        } else {
            entrust::plans(&template, &inputs.values, self.runners.definitions())?
        };
        let run_id = loop {
            let id = format!("w-{}-{:06}", self.now, self.next_run);
            self.next_run += 1;
            let taken = self.store.get(&run_key(&id)).map_err(Error::Store)?;
            if taken.is_none() {
                break id;
            }
        };
        Ok(RunRecord {
            record_format: RUN_FORMAT.to_string(),
            run_id,
            name: template.name,
            version: template.version,
            created_at: self.now,
            request_key: None,
            request_digest: None,
            created_by_surface: None,
            inputs: inputs.values,
            unfilled: inputs.unfilled,
            local,
            answerer: template.answerer,
            answering: Default::default(),
            held_by: HeldBy::ThisMachine,
            state: RunState::Open,
            finished_at: None,
            cancelled: false,
            jobs: template.jobs,
            parent: None,
            children: Vec::new(),
            ran_on: None,
            bundles,
        })
    }

    /// 실행을 넣고 판정할 것에 더한다.
    pub fn add_run(&mut self, run: RunRecord) -> String {
        let run_id = run.run_id.clone();
        let jobs = run
            .jobs
            .iter()
            .map(|j| (j.id.clone(), JobRecord::pending(&run_id, &j.id)))
            .collect();
        let slots = run
            .jobs
            .iter()
            .flat_map(|j| &j.slots)
            .map(|s| (s.id.clone(), SlotRecord::pending(&run_id, &s.id)))
            .collect();
        let bundles = run
            .bundles
            .iter()
            .map(|b| {
                (
                    b.id().to_string(),
                    BundleRecord::waiting(&run_id, b.id(), 0),
                )
            })
            .collect();
        let loaded = Loaded {
            view: RunView {
                run,
                jobs,
                slots,
                bundles,
            },
            before: BTreeMap::new(),
        };
        self.runs.insert(run_id.clone(), loaded);
        self.steps.push(Step::Judge(run_id.clone()));
        run_id
    }

    pub fn index(&mut self, task_run: &str, run_id: &str, slot_id: &str) -> Result<()> {
        let owner = TaskRunOwner {
            run_id: run_id.to_string(),
            slot_id: slot_id.to_string(),
        };
        self.others
            .insert(index_key(task_run), Some(encode(&owner)?));
        Ok(())
    }

    pub fn forget_index(&mut self, task_run: &str) {
        self.others.insert(index_key(task_run), None);
    }

    /// 요소 회수를 적는다. 쓰기와 같은 묶음에 두므로 요청 전에 꺼져도 잃지 않는다.
    pub fn release(&mut self, task_run: &str, fields: BTreeSet<String>) -> Result<()> {
        let key = release_key(task_run);
        let mut pending = match self.others.get(&key) {
            Some(Some(value)) => crate::record::decode(&key, value.clone(), None)?,
            _ => get::<PendingRelease>(self.store, &key, None)?.unwrap_or_default(),
        };
        pending.fields.extend(fields);
        self.others.insert(key, Some(encode(&pending)?));
        self.todo.releases.insert(task_run.to_string());
        Ok(())
    }

    pub fn ask(&mut self, ask: Ask, run_id: &str, slot_id: &str) {
        self.todo.add(ask, run_id, slot_id);
    }

    /// 판정할 것이 없을 때까지 판정한다.
    pub fn settle(&mut self) -> Result<()> {
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Judge(run) => self.judge(&run)?,
                Step::Advance(run, slot) => self.advance(&run, &slot)?,
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Done> {
        let mut writes = Vec::new();
        let mut keys = crate::key_index::Changes::default();
        for loaded in self.runs.into_values() {
            let run = &loaded.view.run;
            let created = !loaded
                .before
                .contains_key(&crate::record::run_key(&run.run_id));
            if let Some(request_key) = run.request_key.as_deref().filter(|_| created) {
                keys.add(self.store, request_key, &run.run_id)?;
            }
            let told = run.parent.is_none() && run.request_key.is_some();
            for (key, value) in loaded.view.entries()? {
                if loaded.before.get(&key) != Some(&value) {
                    if told && key.starts_with(SLOT_KEY_PREFIX) {
                        self.report.moved_runs.insert(run.run_id.clone());
                    }
                    writes.push(Write::Put { key, value });
                }
            }
        }
        writes.extend(self.others.into_iter().map(|(key, value)| match value {
            Some(value) => Write::Put { key, value },
            None => Write::Delete { key },
        }));
        writes.extend(keys.writes()?);
        Ok(Done {
            writes,
            todo: self.todo,
            report: self.report,
        })
    }
}
