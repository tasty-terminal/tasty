//! task 쪽에 묻고 답을 자리에 적는다. 묻기 전에 필요한 것은 모두 저장돼 있으므로, 묻다가 꺼지거나
//! 답을 받지 못해도 같은 물음을 다시 한다.

use std::collections::{BTreeMap, BTreeSet};

use super::batch::Batch;
use super::bundle::{self, BundleAnswer};
use super::{Engine, Report, SlotError};
use crate::error::{Error, Failure, Result, STAGE_PERSISTENCE};
use crate::plan::{Slot, Work};
use crate::ports::{RunRequest, TaskRunReport, TaskRunState, TaskRuns, Write};
use crate::record::{
    BundleState, PendingRelease, RELEASE_KEY_PREFIX, RunState, RunView, SlotRecord, SlotState,
    TaskRunOwner, get, index_key, release_key,
};

/// 자리 하나에 대해 task 쪽에 할 일. 멈추는 일을 먼저 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Ask {
    /// 요청이 닿았으면 그 실행을 취소한다.
    Stop,
    /// 지금 상태를 읽는다.
    Sync,
    /// 저장해 둔 키로 찾고, 없으면 요청한다.
    Find,
    /// 방금 저장한 키로 요청한다.
    Request,
    /// 함께 맡긴 자리들에 밖의 자리의 끝난 모양을 알린다.
    Fill,
}

/// 묶음을 쓴 뒤에 할 일.
#[derive(Default)]
pub(super) struct Todo {
    /// (할 일, 실행 id) → 자리 id. 함께 맡긴 자리들은 그 첫 자리 하나로 적는다.
    slots: BTreeMap<(Ask, String), Vec<String>>,
    /// 요소를 회수할 task 실행.
    pub releases: BTreeSet<String>,
}

impl Todo {
    pub fn add(&mut self, ask: Ask, run_id: &str, slot_id: &str) {
        let slots = self.slots.entry((ask, run_id.to_string())).or_default();
        if !slots.iter().any(|s| s == slot_id) {
            slots.push(slot_id.to_string());
        }
    }

    pub fn extend(&mut self, other: Self) {
        for ((ask, run_id), slots) in other.slots {
            for slot in slots {
                self.add(ask, &run_id, &slot);
            }
        }
        self.releases.extend(other.releases);
    }

    /// 저장된 실행에서 답을 받지 못한 자리마다 할 일.
    pub fn of(view: &RunView) -> Self {
        let mut todo = Self::default();
        if view.run.state == RunState::Finished {
            return todo;
        }
        for slot in view.run.jobs.iter().flat_map(|j| &j.slots) {
            let Some(rec) = view.slots.get(&slot.id) else {
                continue;
            };
            let ask = match rec.state {
                _ if matches!(slot.work, Work::Call(_)) => continue,
                _ if view.bundle(&slot.id).is_some() => continue,
                SlotState::Requesting | SlotState::Requested | SlotState::Unknown
                    if view.run.cancelled =>
                {
                    Ask::Stop
                }
                SlotState::Requesting => Ask::Find,
                SlotState::Requested | SlotState::Unknown => Ask::Sync,
                _ => continue,
            };
            todo.add(ask, &view.run.run_id, &slot.id);
        }
        for plan in &view.run.bundles {
            let state = view.bundles.get(plan.id()).map(|rec| rec.state);
            let ask = match state {
                Some(BundleState::Requesting | BundleState::Requested) if view.run.cancelled => {
                    Ask::Stop
                }
                Some(BundleState::Requesting) => Ask::Find,
                Some(BundleState::Requested) => Ask::Sync,
                _ => continue,
            };
            todo.add(ask, &view.run.run_id, plan.id());
        }
        todo
    }
}

/// task 쪽의 답.
enum Answer {
    Started(String),
    Seen(TaskRunReport),
    /// 키로 찾았거나 취소를 전한 실행과 그 지금 상태. 답을 적기 전에 꺼졌으면 이미 끝나 있을 수 있다.
    Found(String, TaskRunReport),
    /// 요청이 닿은 적이 없다.
    NeverStarted,
    /// 함께 맡긴 자리들에 대한 답.
    Bundle(BundleAnswer),
}

/// 저장된 자리로 요청을 만든다. 입력도 자리를 열 때 적은 것이라 언제 만들어도 같다.
fn request_of(rec: &SlotRecord, slot: &Slot, key: &str, here: bool) -> Result<RunRequest> {
    let Work::Task(task) = &slot.work else {
        return Err(Error::Unreadable(format!("task {} names no task", slot.id)));
    };
    let input = rec
        .input
        .clone()
        .ok_or_else(|| Error::Unreadable(format!("task {} has no stored input", slot.id)))?;
    Ok(RunRequest {
        key: key.to_string(),
        task: task.clone(),
        input: input.value,
        elements: input.elements,
        keep: slot.keep.iter().cloned().collect(),
        here,
    })
}

impl Engine<'_> {
    pub(super) fn owner_of(&self, task_run: &str) -> Result<Option<TaskRunOwner>> {
        get(&*self.store, &index_key(task_run), None)
    }

    /// 남은 일을 모두 한다. 하지 못한 일은 보고에 적고 나머지를 계속한다.
    pub(super) fn follow(&mut self, mut todo: Todo, report: &mut Report) {
        while let Some(((ask, run_id), slots)) = todo.slots.pop_first() {
            if let Err(error) = self.ask_all(ask, &run_id, &slots, report, &mut todo) {
                report.errors.push(SlotError {
                    run_id,
                    slot_id: None,
                    error,
                });
            }
        }
        for task_run in todo.releases {
            if let Err(error) = self.release(&task_run) {
                report.errors.push(SlotError {
                    run_id: task_run,
                    slot_id: None,
                    error,
                });
            }
        }
    }

    /// 한 실행의 자리들에 대해 묻고, 답을 한 묶음으로 적는다. 답을 적기 전에 꺼져도 같은 키로 같은
    /// 실행을 다시 찾는다.
    fn ask_all(
        &mut self,
        ask: Ask,
        run_id: &str,
        slots: &[String],
        report: &mut Report,
        todo: &mut Todo,
    ) -> Result<()> {
        let view = self.existing(run_id)?;
        let mut answers = Vec::new();
        for slot_id in slots {
            match self.ask(ask, &view, slot_id) {
                Ok(Some(answer)) => answers.push((slot_id, answer)),
                Ok(None) => {}
                Err(error) => report.errors.push(SlotError {
                    run_id: run_id.to_string(),
                    slot_id: Some(slot_id.clone()),
                    error,
                }),
            }
        }
        if answers.is_empty() {
            return Ok(());
        }
        self.write(report, todo, |batch| {
            answers
                .into_iter()
                .try_for_each(|(slot, answer)| batch.answered(run_id, slot, answer))
        })
    }

    /// 자리 하나에 대해 묻는다. 그 사이 물을 것이 없어졌으면 답도 없다.
    fn ask(&self, ask: Ask, view: &RunView, slot_id: &str) -> Result<Option<Answer>> {
        let (Some(rec), Some((j, s))) = (view.slots.get(slot_id), view.locate(slot_id)) else {
            return Ok(None);
        };
        let slot = &view.run.jobs[j].slots[s];
        let tasks = self.runners.for_slots(&[slot]);
        if let Some(found) = view.bundle(slot_id) {
            return Ok(bundle::ask(ask, view, found, tasks)?.map(Answer::Bundle));
        }
        match ask {
            Ask::Fill => Ok(None),
            Ask::Stop => stop(rec, tasks),
            Ask::Sync => match (&rec.task_run, rec.state) {
                (Some(id), SlotState::Requested | SlotState::Unknown) => {
                    let seen = match tasks.status(id) {
                        Ok(seen) => seen,
                        Err(_) if matches!(tasks.exists(id), Ok(false)) => gone(slot_id, id),
                        Err(error) => return Err(error.into()),
                    };
                    Ok(Some(Answer::Seen(seen)))
                }
                _ => Ok(None),
            },
            Ask::Find | Ask::Request => {
                let Some(key) = rec
                    .request_key
                    .as_ref()
                    .filter(|_| rec.state == SlotState::Requesting && !view.run.cancelled)
                else {
                    return Ok(None);
                };
                let known = if ask == Ask::Find {
                    tasks.find(key)?
                } else {
                    None
                };
                if let Some(id) = known {
                    let seen = tasks.status(&id)?;
                    return Ok(Some(Answer::Found(id, seen)));
                }
                let id = tasks.request(&request_of(rec, slot, key, view.run.local)?)?;
                Ok(Some(Answer::Started(id)))
            }
        }
    }

    /// 끝났다고 알려 온 task 실행의 자리를 맞춘다. 읽지 못하면 오류다. 다만 기록이 지워진 것이
    /// 확인되면 자리를 실패로 끝낸다.
    pub(super) fn sync_slot(
        &mut self,
        owner: &TaskRunOwner,
        task_run: &str,
        report: &mut Report,
        todo: &mut Todo,
    ) -> Result<()> {
        let Some(view) = self.load(&owner.run_id)? else {
            return Ok(());
        };
        let current = match view.bundle(&owner.slot_id) {
            Some((_, rec)) => rec.task_run.as_deref(),
            None => {
                let rec = view.slots.get(&owner.slot_id);
                rec.and_then(|r| r.task_run.as_deref())
            }
        };
        if current != Some(task_run) {
            return Ok(());
        }
        let Some(answer) = self.ask(Ask::Sync, &view, &owner.slot_id)? else {
            return Ok(());
        };
        self.write(report, todo, |batch| {
            batch.answered(&owner.run_id, &owner.slot_id, answer)
        })
    }

    /// 자리 하나를 멈춘다. 전하지 못하면 오류이고 자리는 그대로다.
    pub(super) fn stop_slot(
        &mut self,
        view: &RunView,
        slot_id: &str,
        report: &mut Report,
        todo: &mut Todo,
    ) -> Result<()> {
        let Some(answer) = self.ask(Ask::Stop, view, slot_id)? else {
            return Ok(());
        };
        let run_id = &view.run.run_id;
        self.write(report, todo, |batch| {
            batch.answered(run_id, slot_id, answer)
        })
    }

    /// 아직 전하지 못한 회수.
    pub(super) fn pending_releases(&self) -> Result<Todo> {
        let mut todo = Todo::default();
        for (key, _) in self.store.list(RELEASE_KEY_PREFIX).map_err(Error::Store)? {
            if let Some(task_run) = key.strip_prefix(RELEASE_KEY_PREFIX) {
                todo.releases.insert(task_run.to_string());
            }
        }
        Ok(todo)
    }

    fn release(&mut self, task_run: &str) -> Result<()> {
        let key = release_key(task_run);
        let Some(pending) = get::<PendingRelease>(&*self.store, &key, None)? else {
            return Ok(());
        };
        let tasks = self.runners.for_slots(&[]);
        for field in &pending.fields {
            if let Err(error) = tasks.release(task_run, field) {
                // 기록이 지워진 실행은 쥔 것이 없고 다시 불러도 오류다.
                if tasks.exists(task_run)? {
                    return Err(error.into());
                }
                break;
            }
        }
        self.store
            .commit(vec![Write::Delete { key }])
            .map_err(Error::Store)
    }
}

/// 기록이 지워진 task 실행의 보고. 결과를 읽을 길이 없고 다시 물어도 같으므로 실패다.
pub(super) fn gone(slot_id: &str, task_run: &str) -> TaskRunReport {
    TaskRunReport {
        state: TaskRunState::Failed,
        attempt_id: None,
        exit_code: None,
        output: None,
        session: None,
        error: Some(Failure::new(
            STAGE_PERSISTENCE,
            format!(
                "task {slot_id}: the record of its task run {task_run} is deleted; its result \
                 cannot be read"
            ),
        )),
        slots: BTreeMap::new(),
    }
}

fn stop(rec: &SlotRecord, tasks: &dyn TaskRuns) -> Result<Option<Answer>> {
    if rec.state.is_terminal() || rec.state == SlotState::Pending {
        return Ok(None);
    }
    let id = match (&rec.task_run, &rec.request_key) {
        (Some(id), _) => Some(id.clone()),
        (None, Some(key)) => tasks.find(key)?,
        (None, None) => None,
    };
    let Some(id) = id else {
        return Ok(Some(Answer::NeverStarted));
    };
    tasks.cancel(&id)?;
    let seen = tasks.status(&id)?;
    Ok(Some(Answer::Found(id, seen)))
}

impl Batch<'_> {
    fn answered(&mut self, run_id: &str, slot_id: &str, answer: Answer) -> Result<()> {
        match answer {
            Answer::Started(id) => self.started(run_id, slot_id, &id),
            Answer::Seen(seen) => self.observe(run_id, slot_id, seen),
            Answer::Found(id, seen) => {
                if self.slot_mut(run_id, slot_id)?.task_run.is_none() {
                    self.started(run_id, slot_id, &id)?;
                }
                self.observe(run_id, slot_id, seen)
            }
            Answer::NeverStarted => self.cancelled(run_id, slot_id),
            Answer::Bundle(answer) => self.bundle_answered(run_id, slot_id, answer),
        }
    }
}
