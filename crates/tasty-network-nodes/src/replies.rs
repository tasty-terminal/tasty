//! 아래 방향: 올라온 항목에 대한 마스터의 답.
//!
//! 답은 항목의 번호(처음 만든 노드의 기기 ID와 순번)로 가리키고, 그 항목이 올라온 길을 거꾸로 한 칸씩
//! 내려간다. 노드마다 답을 기다리는 항목이 어느 하위에서 왔는지(`routes`)를 항목과 함께 저장해 두므로,
//! 가운데 노드는 그 아래의 모양을 몰라도 된다. 답은 상위가 거는 `network.pull`의 요청에 실린다.
//!
//! 받은 노드는 답과 다음 칸을 저장한 뒤에만 받았다고 답하고, 보낸 쪽은 그 답을 받은 뒤에만 지운다. 그 사이에
//! 답을 잃으면 같은 답이 다시 온다. 답을 받아들이면 길을 지우므로, 다시 온 답은 길이 없어 버려진다. 그래서
//! 항목 하나의 답은 처음 만든 노드에 한 번만 닿는다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::upward::{PAGE_BYTES, PushError};

/// 요청 하나에 싣는 답 전체의 크기 상한. 응답에 싣는 항목과 같은 값이다.
pub const REPLIES_BYTES: u64 = PAGE_BYTES;
/// 답 하나의 크기 상한. 어떤 답도 요청 하나에 혼자 실린다.
pub const REPLY_BYTES: u64 = REPLIES_BYTES - 1;

/// 항목 하나에 대한 답.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    /// 답을 받을 항목을 처음 만든 노드의 기기 ID와 그 노드가 매긴 순번.
    pub origin: String,
    pub seq: u64,
    /// 답의 내용. 마스터가 항목을 처리했다는 확인뿐이면 `null`이다.
    #[serde(default)]
    pub body: Value,
}

impl Reply {
    fn bytes(&self) -> u64 {
        serde_json::to_vec(self).map_or(u64::MAX, |bytes| bytes.len() as u64)
    }

    fn answers(&self, origin: &str, seq: u64) -> bool {
        self.origin == origin && self.seq == seq
    }
}

/// 아래로 내려보낼 답.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// 다음 칸인 하위의 기기 ID.
    pub via: String,
    #[serde(flatten)]
    pub reply: Reply,
}

/// 노드가 가진 답과 답이 내려갈 길. 허브와 leaf는 "위로 올릴 목록"에, 마스터는 받은 항목 목록에 함께 둔다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replies {
    /// 답을 기다리는 항목: 처음 만든 기기 ID → 순번 → 그 항목이 올라온 하위. 이 노드가 만든 항목이면 하위가
    /// 없다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub routes: BTreeMap<String, BTreeMap<u64, Option<String>>>,
    /// 내려보낼 답. 받은 차례다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub down: Vec<Held>,
    /// 이 노드가 만든 항목에 온 답.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arrived: Vec<Reply>,
}

impl Replies {
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty() && self.down.is_empty() && self.arrived.is_empty()
    }

    /// 답을 기다리는 항목이 `via`에서 올라왔다. 이 노드가 만든 항목이면 `via`가 없다. 같은 항목이 다른 하위로
    /// 다시 오면 나중 것이 답의 길이다. 그 항목의 답을 이미 쥐고 있으면 그 답을 `via`로 돌리기만 한다.
    pub fn expect(&mut self, origin: &str, seq: u64, via: Option<&str>) {
        if via.is_some_and(|via| self.turn(origin, seq, via)) {
            return;
        }
        self.routes
            .entry(origin.to_string())
            .or_default()
            .insert(seq, via.map(str::to_string));
    }

    /// 아직 내려보내지 못한 그 항목의 답이 있으면 `via`로 가게 한다. 없으면 거짓이다.
    pub fn turn(&mut self, origin: &str, seq: u64, via: &str) -> bool {
        let held = self
            .down
            .iter_mut()
            .find(|held| held.reply.answers(origin, seq));
        match held {
            Some(held) => {
                held.via = via.to_string();
                true
            }
            None => false,
        }
    }

    /// 그 항목이 답을 기다리는가.
    pub fn expects(&self, origin: &str, seq: u64) -> bool {
        self.routes
            .get(origin)
            .is_some_and(|seqs| seqs.contains_key(&seq))
    }

    fn end_route(&mut self, origin: &str, seq: u64) -> Option<Option<String>> {
        let seqs = self.routes.get_mut(origin)?;
        let via = seqs.remove(&seq);
        if seqs.is_empty() {
            self.routes.remove(origin);
        }
        via
    }

    /// 이 노드가 만든 항목 `seq`의 답을 더 기다리지 않는다. 이미 온 답은 지우고 뒤에 온 답은 버려진다.
    pub(crate) fn forget_own(&mut self, seq: u64) {
        self.arrived.retain(|reply| reply.seq != seq);
        self.routes.retain(|_, seqs| {
            if matches!(seqs.get(&seq), Some(None)) {
                seqs.remove(&seq);
            }
            !seqs.is_empty()
        });
    }

    /// 답을 받아들인다. 하위에서 온 항목의 답은 그 하위로 보낼 것에, 이 노드가 만든 항목의 답은 온 답에 둔다.
    /// 기다리는 항목이 없으면 이미 받아들인 답이므로 버리고 거짓이다.
    pub fn accept(&mut self, reply: Reply) -> bool {
        match self.end_route(&reply.origin, reply.seq) {
            None => return false,
            Some(Some(via)) => self.down.push(Held { via, reply }),
            Some(None) => self.arrived.push(reply),
        }
        true
    }

    /// 항목에 답한다. 요청 하나에 혼자 실리지 않는 답은 받지 않고, 그 항목은 계속 답을 기다린다. 답을 기다리는
    /// 항목이 아니면 거짓이다.
    pub fn reply(&mut self, origin: &str, seq: u64, body: Value) -> Result<bool, PushError> {
        let reply = Reply {
            origin: origin.to_string(),
            seq,
            body,
        };
        let bytes = reply.bytes();
        if bytes > REPLY_BYTES {
            return Err(PushError::TooLarge { bytes });
        }
        Ok(self.accept(reply))
    }

    /// `via`로 갈 답을 받은 차례로 `max_bytes`에 드는 만큼 고른다. 지우지는 않는다.
    pub fn page(&self, via: &str, max_bytes: u64) -> Vec<Reply> {
        let mut used = 0u64;
        self.down
            .iter()
            .filter(|held| held.via == via)
            .map(|held| &held.reply)
            .take_while(|reply| {
                used = used.saturating_add(reply.bytes()).saturating_add(1);
                used <= max_bytes
            })
            .cloned()
            .collect()
    }

    /// `via`가 `sent`를 저장했다고 답했다. 그사이에 다른 하위로 돌린 답은 남긴다.
    pub fn delivered(&mut self, via: &str, sent: &[Reply]) {
        self.down.retain(|held| {
            held.via != via
                || !sent
                    .iter()
                    .any(|reply| reply.answers(&held.reply.origin, held.reply.seq))
        });
    }
}

#[cfg(test)]
#[path = "replies_tests.rs"]
mod tests;
