//! 위 방향: 주기 통신(`network.pull`)과 "위로 올릴 목록".
//!
//! 노드는 위로 보낼 항목을 자기 목록에 담아 두고, 상위가 당길 때 응답에 싣는다. 상위는 받은 항목을 꺼져도
//! 남는 자리에 저장한 뒤에만 그 응답의 `next`를 다음 `ack`로 보내고, 노드는 `ack`를 받아야 항목을 지운다.
//! 허브는 받은 항목을 자기 목록에 더해 한 칸 더 올리고, 마스터는 받은 항목 목록에 두고 한 번만 처리한다.
//!
//! 여기에는 번호와 `ack`의 규칙만 있다. 저장은 [`Kept`] 뒤에 두어, 저장하기 전에 꺼진 경우를 시험에서 만든다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::membership::Membership;
use crate::results::{Expected, Progress, Report, WORKFLOW_KIND};
use crate::submit::{HandError, SUBMISSION_KIND, Submission};

/// 주기 통신의 메서드 이름.
pub const PULL_METHOD: &str = "network.pull";
/// 요청 채널의 한 프레임.
pub const FRAME_BYTES: u64 = 1024 * 1024;
/// 응답 하나에 싣는 항목 전체의 크기 상한. 프레임에서 `status`와 봉투의 자리를 뺀 값이다.
pub const PAGE_BYTES: u64 = FRAME_BYTES - 8 * 1024;
/// 항목 하나의 크기 상한. 어느 노드의 목록에서도 응답 하나에 혼자 실린다(자리 번호는 노드마다 달라
/// 자릿수가 늘 수 있어 그만큼을 남긴다).
pub const ITEM_BYTES: u64 = PAGE_BYTES - 64;
/// workflow 상태 하나의 크기 상한. 항목에서 기기 ID 둘, 번호와 종류의 자리를 뺀 값이다.
pub const REPORT_BYTES: u64 = ITEM_BYTES - 1024;

/// 주기 통신의 요청. 상위가 내려보내는 답(`replies`)은 아직 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub master: String,
    /// 당기는 쪽이 아는 지금 구성의 식별자.
    pub config_id: String,
    /// 앞 응답에서 받아 저장을 마친 `next`. 처음에는 0이다.
    #[serde(default)]
    pub ack: u64,
}

/// 주기 통신의 응답.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullResponse {
    pub status: Status,
    #[serde(default)]
    pub items: Vec<Carried>,
    /// 이번 응답에 실은 마지막 항목의 자리 번호. 실은 것이 없으면 받은 `ack` 그대로다.
    pub next: u64,
}

/// 노드가 당긴 쪽의 네트워크에서 소속을 벗은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Departure {
    /// 해제를 받았다.
    Released,
    /// 그 마스터를 거부한다.
    Rejected,
    /// 그 머신에서 명령으로 벗었다("연결을 끊었다").
    Left,
}

/// 답하는 노드의 지금 상태.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub role: String,
    /// 그 노드가 속한 네트워크의 마스터. 속해 있지 않으면 없다.
    #[serde(default)]
    pub master: Option<String>,
    /// 그 노드의 소속을 만든 구성 적용의 식별자. 속해 있지 않으면 없다.
    #[serde(default)]
    pub config_id: Option<String>,
    /// 당긴 쪽의 네트워크에서 소속을 벗은 까닭. 거부는 거부 목록에 있는 동안, 그 밖에는 이탈 통지 기간
    /// 동안 싣는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departed: Option<Departure>,
    /// 소속을 벗은 노드가 해제를 전하지 못한 노드의 기기 ID. 아래 허브가 알린 것도 합친다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undelivered: Vec<String>,
}

/// 당긴 쪽이 응답의 `status`에서 읽은 그 하위의 소속.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// 당긴 쪽의 네트워크에 속해 있다.
    Member,
    /// 해제를 받아 벗었다. 해제를 보낸 쪽이 이미 아는 일이다.
    Released,
    /// 마스터를 거부한다.
    Rejected,
    /// 명령으로 벗었다.
    Left,
    /// 이 네트워크의 소속을 갖고 있지 않다.
    NoMembership,
}

impl Status {
    /// 마스터가 `master`인 네트워크에서 당긴 쪽이 본 이 노드의 소속.
    pub fn seen_from(&self, master: &str) -> Seen {
        match self.departed {
            Some(Departure::Released) => Seen::Released,
            Some(Departure::Rejected) => Seen::Rejected,
            Some(Departure::Left) => Seen::Left,
            None if self.master.as_deref() == Some(master) => Seen::Member,
            None => Seen::NoMembership,
        }
    }
}

/// 소속을 벗은 노드가 그 네트워크의 주기 통신에 답할 때 싣는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub departed: Departure,
    pub undelivered: Vec<String>,
}

/// 응답에 실려 한 칸 올라가는 항목.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carried {
    /// 처음 만든 노드의 기기 ID와 그 노드가 매긴 순번. 마스터까지 바뀌지 않는다.
    pub origin: String,
    pub seq: u64,
    /// 싣는 노드의 목록에서의 자리 번호.
    pub slot: u64,
    pub kind: String,
    /// 이 항목을 받을 마스터의 기기 ID. 그 마스터의 네트워크에 속해 있을 때만 싣는다. 없으면 어느 마스터에나
    /// 싣는다. 제출은 처음 실을 때 정해지고, 받은 허브도 그대로 지킨다. 답을 잃었을 뿐 그 마스터가 받았을 수
    /// 있어, 다른 마스터까지 받으면 두 번 돈다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    #[serde(default)]
    pub body: Value,
}

impl Carried {
    /// 마스터가 `master`인 네트워크에서 실을 항목인가.
    fn goes_to(&self, master: &str) -> bool {
        self.master.as_deref().is_none_or(|own| own == master)
    }

    fn bytes(&self) -> u64 {
        serde_json::to_vec(self).map_or(u64::MAX, |bytes| bytes.len() as u64)
    }
}

/// 항목을 응답에 실어 보낸 기록.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// 마지막으로 실어 보낸 네트워크의 마스터.
    pub to: String,
    pub count: u32,
    pub first_ms: u64,
    pub last_ms: u64,
}

/// 목록에 든 항목.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(flatten)]
    pub carried: Carried,
    /// 실어 보낸 적이 없으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
}

/// 항목을 목록에 담지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushError {
    /// 항목 하나가 응답 한 프레임에 들지 않는다.
    TooLarge { bytes: u64 },
}

/// 노드의 "위로 올릴 목록". 허브가 하위마다 어디까지 받아 저장했는지(`cursors`)도 같은 파일에 두어,
/// 받은 항목과 그 `ack`가 함께 저장되거나 함께 저장되지 않게 한다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outbox {
    /// 이 노드가 만든 항목에 마지막으로 매긴 순번.
    #[serde(default)]
    pub last_seq: u64,
    /// 마지막으로 매긴 자리 번호.
    #[serde(default)]
    pub last_slot: u64,
    #[serde(default)]
    pub items: Vec<Item>,
    /// 하위의 기기 ID → 그 하위에서 받아 저장을 마친 `next`.
    #[serde(default)]
    pub cursors: BTreeMap<String, u64>,
    /// 네트워크로 맡았고 아직 끝났다고 알리지 않은 workflow: 요청 키 → 맡긴 마스터의 기기 ID. 끝났다는
    /// 항목을 담는 것과 여기서 빼는 것이 함께 저장되게 같은 파일에 둔다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entrusted: BTreeMap<String, String>,
}

impl Outbox {
    /// 항목에 이 목록의 새 자리 번호를 매겨 끝에 둔다.
    fn add(&mut self, mut carried: Carried) -> Carried {
        self.last_slot += 1;
        carried.slot = self.last_slot;
        self.items.push(Item {
            carried: carried.clone(),
            sent: None,
        });
        carried
    }

    /// 기기 ID가 `me`인 이 노드가 만든 항목을 담는다. 프레임에 들지 않는 항목은 담지 않는다.
    pub fn push(&mut self, me: &str, kind: &str, body: Value) -> Result<Carried, PushError> {
        self.push_for(None, me, kind, body)
    }

    /// 다음 순번과 자리 번호를 매긴 항목. 담지는 않는다.
    fn next(&self, master: Option<String>, me: &str, kind: &str, body: Value) -> Carried {
        Carried {
            origin: me.to_string(),
            seq: self.last_seq + 1,
            slot: self.last_slot + 1,
            kind: kind.to_string(),
            master,
            body,
        }
    }

    fn push_for(
        &mut self,
        master: Option<String>,
        me: &str,
        kind: &str,
        body: Value,
    ) -> Result<Carried, PushError> {
        let probe = self.next(master, me, kind, body);
        let bytes = probe.bytes();
        if bytes > ITEM_BYTES {
            return Err(PushError::TooLarge { bytes });
        }
        self.last_seq += 1;
        Ok(self.add(probe))
    }

    /// 맡은 workflow의 상태를 항목으로 담는다. 항목 하나의 크기를 넘으면 큰 출력부터 비운다. 끝난 것이면
    /// 맡은 목록에서 뺀다. 맡은 키가 아니면 담지 않고 거짓이다. 항목은 맡긴 마스터에게만 간다.
    pub fn report(&mut self, me: &str, mut report: Report) -> Result<bool, PushError> {
        let Some(master) = self.entrusted.get(&report.key).cloned() else {
            return Ok(false);
        };
        report.shrink(REPORT_BYTES);
        let (key, ended) = (report.key.clone(), report.ended);
        self.push_for(Some(master), me, WORKFLOW_KIND, json!(report))?;
        if ended {
            self.entrusted.remove(&key);
        }
        Ok(true)
    }

    /// 마스터에 넘길 제출을 항목으로 담는다. 이 노드가 담은 같은 제출이 목록에 있으면 담지 않고 그 항목을 준다.
    /// 하위에서 받은 항목은 키가 같아도 보지 않는다. 같은 요청인지는 마스터가 가린다. 둘째 값은 새로 담았는지다.
    pub fn hand_over(
        &mut self,
        me: &str,
        submission: &Submission,
    ) -> Result<(Carried, bool), HandError> {
        let body = json!(submission);
        let known = self.items.iter().map(|item| &item.carried).find(|item| {
            item.kind == SUBMISSION_KIND && item.origin == me && item.body["key"] == submission.key
        });
        if let Some(known) = known {
            return if known.body == body {
                Ok((known.clone(), false))
            } else {
                Err(HandError::KeyTaken)
            };
        }
        // 실을 때 받을 마스터를 적으므로 그 자리까지 센다. 기기 ID의 길이는 모두 같다.
        let sent = self.next(Some(me.to_string()), me, SUBMISSION_KIND, body);
        let bytes = sent.bytes();
        if bytes > ITEM_BYTES {
            let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
            return Err(HandError::TooLarge { bytes });
        }
        self.last_seq += 1;
        Ok((
            self.add(Carried {
                master: None,
                ..sent
            }),
            true,
        ))
    }

    /// `master`에게 갈 항목 가운데 요청 키가 `key`인 workflow의 것이 남아 있는가.
    pub fn holds(&self, master: &str, key: &str) -> bool {
        self.items.iter().map(|item| &item.carried).any(|item| {
            item.kind == WORKFLOW_KIND && item.goes_to(master) && item.body["key"] == key
        })
    }

    /// 자리 번호가 `ack` 이하이고 실어 보낸 적이 있는 항목을 지운다. 지운 것이 있으면 `true`다.
    /// 실어 보낸 적이 없는 항목은 상위가 받았을 수 없으므로 번호가 `ack` 이하여도 남긴다.
    pub fn ack(&mut self, ack: u64) -> bool {
        let before = self.items.len();
        self.items
            .retain(|item| item.carried.slot > ack || item.sent.is_none());
        self.items.len() != before
    }

    /// 자리 번호 순서로 `max_bytes`에 드는 만큼 싣고 실어 보낸 기록을 남긴다. 둘째 값은 실은 마지막
    /// 항목의 자리 번호고, 실은 것이 없으면 `ack`다. 다른 마스터에게 갈 항목은 싣지 않고 남긴다.
    pub fn page(
        &mut self,
        master: &str,
        ack: u64,
        max_bytes: u64,
        now_ms: u64,
    ) -> (Vec<Carried>, u64) {
        let mut used = 0u64;
        let mut carried = Vec::new();
        for item in &mut self.items {
            if !item.carried.goes_to(master) {
                continue;
            }
            let mut sending = item.carried.clone();
            if sending.kind == SUBMISSION_KIND {
                sending.master = Some(master.to_string());
            }
            used = used.saturating_add(sending.bytes()).saturating_add(1);
            if used > max_bytes {
                break;
            }
            item.carried.master.clone_from(&sending.master);
            let sent = item.sent.get_or_insert_with(|| Sent {
                to: String::new(),
                count: 0,
                first_ms: now_ms,
                last_ms: now_ms,
            });
            sent.to = master.to_string();
            sent.count = sent.count.saturating_add(1);
            sent.last_ms = now_ms;
            carried.push(sending);
        }
        let next = carried.last().map_or(ack, |last| last.slot);
        if !carried.is_empty() {
            self.move_behind(master, next);
        }
        (carried, next)
    }

    /// `next`까지 실으면서 건너뛴 항목이 있으면 남긴 항목을 순서대로 목록의 끝으로 옮겨 새 자리 번호를 매긴다.
    /// 앞 네트워크에서 실어 보냈지만 확인받지 못한 항목은 실어 보낸 기록이 있어, 번호가 그대로면 뒤 항목의
    /// `ack`에 함께 지워진다.
    fn move_behind(&mut self, master: &str, next: u64) {
        let skipped = |item: &Item| !item.carried.goes_to(master) && item.carried.slot < next;
        if !self.items.iter().any(skipped) {
            return;
        }
        let (stay, mut moved): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.items)
            .into_iter()
            .partition(|item| item.carried.goes_to(master));
        for item in &mut moved {
            self.last_slot += 1;
            item.carried.slot = self.last_slot;
        }
        self.items = stay;
        self.items.append(&mut moved);
    }

    /// 하위 `below`의 응답에 실린 항목을 자기 목록에 더하고, 그 하위에 다음에 보낼 `ack`를 적는다.
    /// 항목은 새 자리 번호를 받고 처음 만든 노드의 번호와 받을 마스터는 그대로 둔다.
    pub fn take(&mut self, below: &str, response: &PullResponse) {
        for item in &response.items {
            self.add(item.clone());
        }
        self.cursors.insert(below.to_string(), response.next);
    }

    /// 하위 `below`에 다음에 보낼 `ack`.
    pub fn cursor(&self, below: &str) -> u64 {
        self.cursors.get(below).copied().unwrap_or(0)
    }
}

/// `sender`가 보낸 주기 통신에 답한다. 소속 정보에 적힌 상위가 자기 네트워크의 마스터 이름으로 당길
/// 때만 `ack`를 듣고 항목을 싣는다. 다른 머신에는 `status`만 답한다. `notice`는 당긴 쪽의 네트워크에서
/// 소속을 벗은 노드가 싣는 까닭이고, 그때는 항목을 싣지 않는다. 둘째 값은 목록이 바뀌었는지다.
pub fn answer(
    outbox: &mut Outbox,
    membership: Option<&Membership>,
    role: &str,
    notice: Option<Notice>,
    sender: &str,
    request: &PullRequest,
    now_ms: u64,
) -> (PullResponse, bool) {
    let (departed, undelivered) = match notice {
        Some(notice) => (Some(notice.departed), notice.undelivered),
        None => (None, Vec::new()),
    };
    let status = Status {
        role: role.to_string(),
        master: membership.map(|own| own.master.clone()),
        config_id: membership.map(|own| own.config_id.clone()),
        departed,
        undelivered,
    };
    if departed.is_some() || !membership.is_some_and(|own| own.from_parent(&request.master, sender))
    {
        let response = PullResponse {
            status,
            items: Vec::new(),
            next: request.ack,
        };
        return (response, false);
    }
    let removed = outbox.ack(request.ack);
    let (items, next) = outbox.page(&request.master, request.ack, PAGE_BYTES, now_ms);
    let changed = removed || !items.is_empty();
    (
        PullResponse {
            status,
            items,
            next,
        },
        changed,
    )
}

/// 마스터가 처리를 마친 항목.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handled {
    pub origin: String,
    pub seq: u64,
    pub kind: String,
    #[serde(default)]
    pub body: Value,
    pub handled_at_ms: u64,
}

/// 마스터의 받은 항목 목록. 받아 저장한 항목(`waiting`)을 처리한 뒤에 꺼내고, 처리한 항목의
/// `(처음 만든 기기 ID, 순번)`을 남겨 같은 항목이 다시 와도 한 번만 처리한다. 넘어온 제출과 그 밖의 항목은
/// 따로 처리해, 어느 쪽이 막혀도 다른 쪽은 나아간다. workflow의 상태는
/// 여기 두지 않고 받는 그때 `expected`에 반영한다. 앞 항목의 처리가 막혀도 결과가 기다리지 않게 하려는 것이다.
/// 다시 온 것은 `expected`가 순번과 종결로 가린다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    /// 마스터 자신이 만든 항목에 마지막으로 매긴 순번.
    #[serde(default)]
    pub last_own_seq: u64,
    /// 하위의 기기 ID → 그 하위에서 받아 저장을 마친 `next`.
    #[serde(default)]
    pub cursors: BTreeMap<String, u64>,
    /// 받았고 아직 처리하지 않은 항목.
    #[serde(default)]
    pub waiting: Vec<Carried>,
    /// 처리한 항목.
    #[serde(default)]
    pub handled: Vec<Handled>,
    /// 결과를 기다리는 workflow: 요청 키 → 맡은 기기와 지금까지 온 것. 항목을 반영하는 것과 그 하위에
    /// 다음에 보낼 `ack`가 함께 저장되게 같은 파일에 둔다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub expected: BTreeMap<String, Expected>,
}

impl Inbox {
    fn known(&self, origin: &str, seq: u64) -> bool {
        self.waiting
            .iter()
            .any(|item| item.origin == origin && item.seq == seq)
            || self
                .handled
                .iter()
                .any(|item| item.origin == origin && item.seq == seq)
    }

    /// 받은 항목 하나를 둔다. workflow의 상태는 기다리는 쪽에 바로 반영하고, 기다리지 않는 키나 맡은 기기가
    /// 아닌 노드의 것은 버린다.
    fn put(&mut self, item: Carried) {
        if item.kind != WORKFLOW_KIND {
            self.waiting.push(item);
        } else if let Ok(report) = serde_json::from_value::<Report>(item.body)
            && let Some(expected) = self.expected.get_mut(&report.key)
        {
            expected.hear(&item.origin, item.seq, report);
        }
    }

    /// 하위 `below`의 응답에 실린 항목을 받은 항목 목록에 두고, 그 하위에 다음에 보낼 `ack`를 적는다.
    /// 이미 받았거나 처리한 항목은 다시 두지 않는다.
    pub fn take(&mut self, below: &str, response: &PullResponse) {
        for item in &response.items {
            if !self.known(&item.origin, item.seq) {
                self.put(item.clone());
            }
        }
        self.cursors.insert(below.to_string(), response.next);
    }

    pub fn cursor(&self, below: &str) -> u64 {
        self.cursors.get(below).copied().unwrap_or(0)
    }

    /// 마스터가 직접 본 변화나 자기가 돌린 workflow의 상태를 받은 항목 목록에 둔다. 하위에서 올라온
    /// 항목과 같이 꺼져도 남고 한 번만 처리된다. 순번은 마스터 자신이 마지막으로 매긴 것의 다음이다.
    pub fn add_own(&mut self, origin: &str, kind: &str, body: Value) -> u64 {
        self.last_own_seq += 1;
        let seq = self.last_own_seq;
        self.put(Carried {
            origin: origin.to_string(),
            seq,
            slot: 0,
            kind: kind.to_string(),
            master: None,
            body,
        });
        seq
    }

    /// `node`가 돌리는 `key`의 항목을 기다린다. 이미 같은 기기를 기다리고 있으면 바뀌는 것이 없고 거짓이다.
    pub fn expect(&mut self, node: &str, key: &str) -> bool {
        let same = |expected: &Expected| expected.device_id == node;
        if self.expected.get(key).is_some_and(same) {
            return false;
        }
        self.expected.insert(key.to_string(), Expected::of(node));
        true
    }

    /// 기다리는 workflow의 지금 상태.
    pub fn progress(&self, key: &str) -> Progress {
        match self.expected.get(key).map(|expected| &expected.last) {
            None => Progress::NotExpected,
            Some(Some(last)) if last.ended => Progress::Ended(last.clone()),
            Some(last) => Progress::Open(last.clone()),
        }
    }

    /// 받은 순서로 첫째인, 제출이 아닌 항목.
    pub fn next_change(&self) -> Option<&Carried> {
        self.waiting
            .iter()
            .find(|item| item.kind != SUBMISSION_KIND)
    }

    /// 아직 처리하지 않은 제출.
    pub fn submissions(&self) -> impl Iterator<Item = &Carried> {
        self.waiting
            .iter()
            .filter(|item| item.kind == SUBMISSION_KIND)
    }

    /// 처리를 마친 항목을 꺼내 처리한 것으로 적는다. `body`가 있으면 그것을 내용으로 남긴다. 기다리는 항목이
    /// 아니면 `None`이다.
    pub fn finish(
        &mut self,
        origin: &str,
        seq: u64,
        body: Option<Value>,
        now_ms: u64,
    ) -> Option<Handled> {
        let at = self
            .waiting
            .iter()
            .position(|item| item.origin == origin && item.seq == seq)?;
        let item = self.waiting.remove(at);
        let handled = Handled {
            origin: item.origin,
            seq: item.seq,
            kind: item.kind,
            body: body.unwrap_or(item.body),
            handled_at_ms: now_ms,
        };
        self.handled.push(handled.clone());
        Some(handled)
    }
}

/// 꺼져도 남는 자리. 읽은 값을 고쳐 다시 쓴다.
pub trait Kept<T> {
    fn load(&self) -> Result<T, String>;
    fn save(&mut self, value: &T) -> Result<(), String>;
}

/// 당긴 쪽이 받은 응답을 저장한다. 저장을 마친 뒤에만 그 응답의 `next`가 다음 `ack`가 된다. 저장하지
/// 못하면 저장된 값은 그대로라 다음에도 앞 `ack`가 나가고, 하위는 같은 항목을 다시 싣는다.
pub fn keep<T>(kept: &mut impl Kept<T>, take: impl FnOnce(&mut T)) -> Result<(), String> {
    let mut value = kept.load()?;
    take(&mut value);
    kept.save(&value)
}

#[cfg(test)]
#[path = "upward_tests.rs"]
mod tests;
