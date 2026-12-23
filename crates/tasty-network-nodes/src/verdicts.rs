//! 다시 켜진 노드가 맡아 돌리던 workflow마다 내린 판정.
//!
//! 판정은 "위로 올릴 목록"과 같은 파일에 둔다. 판정을 적는 것, 그 항목을 담는 것, 맡은 키를 빼는 것, 마스터의
//! 확인을 받고 지우는 것이 각각 한 번의 쓰기가 되어 두 파일 사이에 꺼지는 경우가 없다.
//!
//! - 이어서 한다: 바로 항목을 담는다. workflow는 계속 맡은 것이다.
//! - 새로 시작한다: 맡은 키에서 빼고 workflow를 멈춘다. 프로세스와 쥔 자원의 정리까지 확인한 뒤에 항목을
//!   담는다([`Outbox::stopped`]). 그래서 마스터에게 이 판정은 앞 실행이 멈췄다는 확인이기도 하다.
//!
//! 판정은 마스터가 처리했다는 확인이 내려올 때까지 남는다. 상위가 바뀌거나 다시 켜졌는데 항목이 목록에 없으면
//! 같은 순번으로 다시 담는다([`Outbox::carry_verdicts`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::upward::{Carried, Outbox};

/// 판정을 싣는 항목의 종류.
pub const VERDICT_KIND: &str = "verdict";

/// 다시 켜진 노드가 맡아 돌리던 workflow를 어떻게 하는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// 이어서 한다.
    Resume,
    /// 되살리지 않는다. 마스터가 새로 맡긴다.
    Restart,
}

/// 판정 항목의 내용.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judged {
    /// 제출의 요청 키. 새 회차는 늘 새 키로 맡기므로 키 하나가 회차 하나다.
    pub key: String,
    pub decision: Decision,
}

/// 마스터의 확인을 기다리는 판정.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub decision: Decision,
    /// 맡긴 마스터의 기기 ID.
    pub master: String,
    /// 담은 항목의 순번. 없으면 workflow가 멈췄는지 확인하는 중이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
}

/// 요청 키 → 판정.
pub type Verdicts = BTreeMap<String, Verdict>;

impl Outbox {
    /// 맡은 workflow `key`의 판정을 적는다. 맡은 것이 아니면 거짓이다. 확인을 기다리는 "새로 시작한다"가 있으면
    /// 그 키는 이미 맡은 것에서 빠졌으므로 바뀌지 않는다. 앞에 올린 "이어서 한다"는 새 판정으로 바꾼다. 마스터가
    /// 자기 자신에게 맡긴 것(`me`)을 이어서 하면 알릴 곳이 없어 적지 않는다.
    pub fn judge(&mut self, me: &str, key: &str, decision: Decision) -> bool {
        let Some(master) = self.entrusted.get(key).cloned() else {
            return false;
        };
        let known = self.verdicts.get(key).map(|verdict| verdict.decision);
        if known == Some(decision) || (decision == Decision::Resume && master == me) {
            return false;
        }
        self.drop_verdict(key);
        if decision == Decision::Restart {
            self.entrusted.remove(key);
        }
        let verdict = Verdict {
            decision,
            master,
            seq: None,
        };
        self.verdicts.insert(key.to_string(), verdict);
        if decision == Decision::Resume {
            self.carry_verdict(me, key);
        }
        true
    }

    /// 멈춰야 하는 workflow의 키. 멈춘 것을 아직 확인하지 않은 "새로 시작한다"다.
    pub fn stopping(&self) -> Vec<String> {
        let open = self.verdicts.iter().filter(|(_, one)| one.seq.is_none());
        open.map(|(key, _)| key.clone()).collect()
    }

    /// `key`의 workflow가 멈추고 정리까지 끝난 것을 확인했다. 그 판정을 항목으로 담는다. 확인을 기다리던 판정이
    /// 아니면 거짓이다.
    pub fn stopped(&mut self, me: &str, key: &str) -> bool {
        let waits = self.verdicts.get(key).is_some_and(|v| v.seq.is_none());
        if waits {
            self.carry_verdict(me, key);
        }
        waits
    }

    /// 판정을 항목으로 담는다. 한 번 매긴 순번은 바꾸지 않는다.
    fn carry_verdict(&mut self, me: &str, key: &str) {
        let Some(verdict) = self.verdicts.get_mut(key) else {
            return;
        };
        let seq = *verdict.seq.get_or_insert_with(|| {
            self.last_seq += 1;
            self.last_seq
        });
        let judged = Judged {
            key: key.to_string(),
            decision: verdict.decision,
        };
        let master = Some(verdict.master.clone());
        self.replies.expect(me, seq, None);
        self.add(Carried {
            origin: me.to_string(),
            seq,
            slot: 0,
            kind: VERDICT_KIND.to_string(),
            master,
            wants_reply: true,
            body: json!(judged),
        });
    }

    /// 확인을 받지 못한 판정 가운데 목록에 항목이 없는 것을 같은 순번으로 다시 담는다. 담은 것이 있으면 참이다.
    pub fn carry_verdicts(&mut self, me: &str) -> bool {
        let listed = |seq: u64| {
            let mut items = self.items.iter().map(|item| &item.carried);
            items.any(|item| item.origin == me && item.seq == seq)
        };
        let missing: Vec<String> = self
            .verdicts
            .iter()
            .filter(|(_, verdict)| verdict.seq.is_some_and(|seq| !listed(seq)))
            .map(|(key, _)| key.clone())
            .collect();
        for key in &missing {
            self.carry_verdict(me, key);
        }
        !missing.is_empty()
    }

    /// 마스터의 확인이 온 판정을 그 답과 함께 지운다.
    pub(crate) fn confirm_verdicts(&mut self) {
        let arrived = &mut self.replies.arrived;
        self.verdicts.retain(|_, verdict| {
            let confirmed = arrived
                .iter()
                .position(|reply| Some(reply.seq) == verdict.seq);
            if let Some(at) = confirmed {
                arrived.remove(at);
            }
            confirmed.is_none()
        });
    }

    /// 판정과 목록에 남은 그 항목을 지운다. 더 기다리지 않는 판정이라 답의 길도 지운다.
    pub fn drop_verdict(&mut self, key: &str) -> bool {
        let Some(verdict) = self.verdicts.remove(key) else {
            return false;
        };
        if let Some(seq) = verdict.seq {
            let own = |item: &Carried| item.kind == VERDICT_KIND && item.body["key"] == key;
            self.items.retain(|item| !own(&item.carried));
            self.replies.forget_own(seq);
        }
        true
    }

    /// 벗은 `master`의 네트워크에 더 알리지 않는다. 그 마스터에게 올리려던 판정을 지운다. 아직 멈추는 중인 것은
    /// 마저 멈춰야 하므로 남긴다. 지운 것이 있으면 참이다.
    pub fn forget_verdicts(&mut self, master: &str) -> bool {
        let of_it = |(key, verdict): (&String, &Verdict)| {
            (verdict.master == master && verdict.seq.is_some()).then(|| key.clone())
        };
        let keys: Vec<String> = self.verdicts.iter().filter_map(of_it).collect();
        for key in &keys {
            self.drop_verdict(key);
        }
        !keys.is_empty()
    }
}

#[cfg(test)]
#[path = "verdicts_tests.rs"]
mod tests;
