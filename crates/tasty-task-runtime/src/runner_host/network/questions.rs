//! 조회가 성공했을 때만 자리별 대기를 바꾼다. 첫 조회 전에는 재시작 전의 기록을 지킨다.
use std::collections::BTreeMap;

use serde_json::Value;
use tasty_agent::task::input_wait::{InputWait, RemoteWait};
use tasty_agent::{TaskId, TaskStore};
use tasty_memory::HOST_OWNER;

use super::{Board, RunnerContext, recover};

type Questions = BTreeMap<String, RemoteWait>;

#[derive(Default)]
pub(super) struct Snapshot {
    latest: Option<Questions>,
    dirty: bool,
}

impl Board {
    pub(super) fn read_questions(&self, view: &Value, here: bool) -> bool {
        let mut waits = Questions::new();
        let Some(jobs) = view["workflow"]["jobs"].as_array() else {
            return false;
        };
        for slot in jobs.iter().flat_map(super::withdraw::own_slots) {
            let (Some(id), Some(run)) = (slot["id"].as_str(), slot["task_run"].as_str()) else {
                continue;
            };
            let card = &view["task_runs"][run];
            if card["activity"]["phase"] != "awaiting_input" {
                continue;
            }
            let mut question = RemoteWait::default();
            if let Some(value) = card.get("input_wait").filter(|v| !v.is_null()) {
                let Ok(wait) = serde_json::from_value::<InputWait>(value.clone()) else {
                    tracing::warn!(slot = id, "invalid input wait on placed task");
                    return false;
                };
                question.wait = Some(wait);
            } else if let Some(since) = card["awaiting_input_since"].as_u64() {
                question.provider_since = Some(since);
            } else {
                continue;
            }
            if here {
                question.surface_id = card["surface_id"].as_u64().and_then(|n| n.try_into().ok());
            }
            waits.insert(id.to_owned(), question);
        }
        let mut snapshot = recover(&self.questions);
        if snapshot.latest.as_ref() == Some(&waits) {
            return false;
        }
        snapshot.latest = Some(waits);
        snapshot.dirty = true;
        true
    }

    pub(super) fn record_questions(&self, ctx: &RunnerContext, id: &TaskId, ticket: &Value) {
        let Some(attempt) = ticket["attempt"].as_str().map(str::to_owned) else {
            return;
        };
        let waits = {
            let mut snapshot = recover(&self.questions);
            if !std::mem::take(&mut snapshot.dirty) {
                return;
            }
            snapshot.latest.clone().unwrap_or_default()
        };
        let task = id.clone();
        match ctx.with_memory(move |mem| {
            TaskStore::new(mem, HOST_OWNER).sync_remote_waits(
                &task,
                &attempt,
                waits.clone(),
                crate::runner_host::now_ms(),
            )
        }) {
            Ok(true) => ctx.task_waker_hub.progressed(id),
            Ok(false) => {}
            Err(error) => {
                recover(&self.questions).dirty = true;
                tracing::warn!(%error, task_id=%id, "could not record questions of a placed task");
            }
        }
    }
}
