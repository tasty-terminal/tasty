//! 멈춰야 하는 회차. 소속을 벗은 노드는 그 네트워크에서 맡은 workflow를 멈추고, 마스터는 멈췄다는 확인을 받은
//! 뒤에 새 회차를 맡긴다.
//!
//! - 벗은 노드: 맡은 키를 "새로 시작한다" 판정([`crate::verdicts`])으로 옮긴다([`Outbox::leave`]). 벗기 전에
//!   멈춰서 끝난 것도 옮긴다. 스스로 끝난 것은 옮기지 않고 결과 항목으로 알린다. 멈추고 정리하기 전에 꺼졌으면 다시 켜진 뒤 마저 한다. 멈춤 확인은 옛 상위의 주기 통신에 대한
//!   답([`crate::upward::Status::stopped`])에 싣는다.
//! - 소속이 남은 허브: 아래에서 받은 확인을 항목([`STOPPED_KIND`])으로 올린다.
//! - 마스터: 멈춰야 하는 회차에 까닭을 적어 두고([`Inbox::must_stop`]) 확인을 기다린다. 확인을 받지 못한 채 더
//!   기다리지 않기로 했으면 그 키를 [`Inbox::stops`]에 남겨 멈추라고 계속 알린다.

use std::collections::btree_map::Entry;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::results::{Report, WORKFLOW_KIND};
use crate::upward::{Inbox, Outbox, PushError};
use crate::verdicts::Verdict;

/// 아래 노드의 멈춤 확인을 싣는 항목의 종류.
pub const STOPPED_KIND: &str = "run_stopped";

/// 멈춤 확인 하나. 그 기기에서 그 workflow의 프로세스와 쥔 자원의 정리까지 끝났다.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StoppedRun {
    /// workflow를 맡았던 기기 ID.
    pub device_id: String,
    /// 제출의 요청 키.
    pub key: String,
}

/// 마스터가 맡긴 회차를 멈추고 새로 시작하는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopCause {
    /// 맡은 노드가 네트워크에서 벗었다.
    Left,
    /// 함께 맡긴 task 가운데 시작했는지 모르는 것이 있다. 나머지는 아직 돌 수 있다.
    StartUnknown,
    /// 함께 맡긴 task 가운데 결과를 잃은 것이 있다. 나머지는 아직 돌 수 있다.
    ResultLost,
}

impl Outbox {
    /// `me`인 이 노드가 `master`의 네트워크에서 벗었다. 그 마스터가 맡긴 workflow를 멈춰야 하는 것으로 옮긴다.
    /// 끝난 보고가 목록에 남은 것 가운데 멈춰서 끝난 것도 옮긴다. 마스터는 그 보고를 결과로 치지 않아 멈춤 확인이
    /// 따로 있어야 한다. 바뀐 것이 있으면 참이다.
    pub fn leave(&mut self, me: &str, master: &str) -> bool {
        let of_it = |(key, own): (&String, &String)| (own == master).then(|| key.clone());
        let keys: Vec<String> = self.entrusted.iter().filter_map(of_it).collect();
        for key in &keys {
            self.start_over(key);
        }
        let mut changed = !keys.is_empty();
        for key in self.stopped_ends(me, master) {
            if let Entry::Vacant(free) = self.verdicts.entry(key) {
                let master = master.to_string();
                free.insert(Verdict { master, seq: None });
                changed = true;
            }
        }
        changed
    }

    /// 목록에 남은, 이 노드가 `master`에게 올릴 끝난 보고 가운데 멈춰서 끝난 것의 키.
    fn stopped_ends(&self, me: &str, master: &str) -> Vec<String> {
        let items = self.items.iter().map(|item| &item.carried);
        items
            .filter(|item| {
                item.kind == WORKFLOW_KIND
                    && item.origin == me
                    && item.master.as_deref() == Some(master)
            })
            .filter_map(|item| serde_json::from_value::<Report>(item.body.clone()).ok())
            .filter(Report::was_stopped)
            .map(|report| report.key)
            .collect()
    }

    /// `master`가 맡긴 workflow 가운데 멈춘 것을 아직 확인하지 않은 것이 있는가.
    pub fn is_stopping(&self, master: &str) -> bool {
        self.verdicts
            .values()
            .any(|one| one.master == master && one.seq.is_none())
    }

    /// `master`가 맡긴 workflow 가운데 이 노드(`me`)가 멈춘 것을 확인한 것.
    pub fn stopped_runs(&self, me: &str, master: &str) -> Vec<StoppedRun> {
        self.verdicts
            .iter()
            .filter(|(_, one)| one.master == master && one.seq.is_some())
            .map(|(key, _)| StoppedRun {
                device_id: me.to_string(),
                key: key.clone(),
            })
            .collect()
    }

    /// 아래 노드의 멈춤 확인을 `master`에게 갈 항목으로 담는다.
    pub fn carry_stopped(
        &mut self,
        me: &str,
        master: &str,
        run: &StoppedRun,
    ) -> Result<(), PushError> {
        self.push_for(Some(master.to_string()), me, STOPPED_KIND, json!(run))
            .map(drop)
    }
}

impl Inbox {
    /// 기다리는 workflow 가운데 `picked`가 고른 것(요청 키, 맡은 기기 ID)을 멈춰야 하는 것으로 적는다. 끝났거나
    /// 이미 멈춘 것은 그대로 둔다. 바뀐 것이 있으면 참이다.
    pub fn must_stop(&mut self, cause: StopCause, picked: impl Fn(&str, &str) -> bool) -> bool {
        let mut changed = false;
        for (key, one) in &mut self.expected {
            if one.stop.is_none() && !one.stopped && !one.ended() && picked(key, &one.device_id) {
                one.stop = Some(cause);
                changed = true;
            }
        }
        changed
    }

    /// `device_id`에서 `key`의 workflow가 멈춘 것을 확인했다. 기다리는 쪽에 적고, 계속 알리던 것이면 지운다.
    /// 바뀐 것이 있으면 참이다.
    pub fn confirm_stop(&mut self, device_id: &str, key: &str) -> bool {
        let mut changed = false;
        if let Some(one) = self.expected.get_mut(key)
            && one.device_id == device_id
            && !one.ended()
            && !one.stopped
        {
            one.stopped = true;
            changed = true;
        }
        if self.stops.get(key).is_some_and(|on| on == device_id) {
            self.stops.remove(key);
            changed = true;
        }
        changed
    }

    /// `key`를 더 기다리지 않는다. 멈춤 확인을 받지 못한 채 놓는 것이면 멈추라고 계속 알릴 것에 남긴다. 기다리는
    /// 키가 아니면 거짓이다.
    pub fn let_go(&mut self, key: &str) -> bool {
        let Some(one) = self.expected.remove(key) else {
            return false;
        };
        if one.stop.is_some() && !one.stopped && !one.ended() {
            self.stops.insert(key.to_string(), one.device_id);
        }
        true
    }
}

#[cfg(test)]
#[path = "stops_tests.rs"]
mod tests;
