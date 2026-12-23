//! 마스터에 넘긴 제출의 뒷일: 상태와 결과를 묻기, 로컬 실행으로 바꾸기, 끝난 로컬 실행의 기록 넣기.
//!
//! 제출한 노드는 넘긴 제출마다 [`HandedItem`] 하나를 "위로 올릴 목록"과 같은 파일에 둔다. 항목이 올라가 목록에서
//! 지워진 뒤에도 남는다. 항목을 빼는 것과 로컬 실행으로 등록하는 것, 질의를 담는 것과 물은 것을 적는 것이 한 번의
//! 쓰기로 함께 저장되므로, 그 사이에 꺼져도 제출이 사라지거나 두 곳에 남지 않는다.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::replies::{REPLY_BYTES, Reply};
use crate::results::Report;
use crate::submit::{SUBMISSION_KIND, Submission, Verdict};
use crate::upward::{Carried, Inbox, Outbox, PushError};

/// 넘긴 workflow의 상태와 결과를 묻는 항목의 종류. 내용은 [`Query`]이고 답은 [`Answer`]다.
pub const QUERY_KIND: &str = "workflow_query";
/// 끝난 로컬 실행의 기록을 싣는 항목의 종류. 내용은 [`LocalRunRecord`]다.
pub const LOCAL_RUN_KIND: &str = "local_run";
/// 답에서 결과 밖의 것(항목 번호, 실행 id)이 차지하는 자리.
const ANSWER_ROOM: u64 = 1024;

/// 상태를 묻는 제출.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    /// 제출의 요청 키.
    pub key: String,
}

/// 마스터의 답.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// `state`는 `waiting`(받았고 아직 실행이 아니다), `refused`(실행을 만들지 않았다), `not_found`(그 키의 실행이
    /// 없다. 오래돼 지워졌을 수 있다)이거나 실행의 상태 이름이다.
    #[serde(flatten)]
    pub report: Report,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// 실행을 만들지 않은 까닭.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

impl Answer {
    /// 실행이 없는 답.
    pub fn without_a_run(key: &str, state: &str) -> Self {
        Self {
            report: Report {
                key: key.to_string(),
                state: state.to_string(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// 답 하나의 크기에 들게 큰 출력부터 비운다.
    fn body(mut self) -> Value {
        self.report
            .shrink(REPLY_BYTES - ANSWER_ROOM, &BTreeSet::new());
        json!(self)
    }
}

/// 끝난 로컬 실행의 기록.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRunRecord {
    /// 정의와 입력, 요청 키.
    #[serde(flatten)]
    pub submission: Submission,
    /// 기록을 넣은 시각.
    pub recorded_at_ms: u64,
    /// job 결과와 task 출력. 이 crate는 해석하지 않는다.
    pub run: Value,
}

/// 손으로 하는 로컬 실행이 이 프로그램의 실행 기록에 닿는 자리. 저장소와 엔진을 기다린다. `Err`는 지금은 하지 못한
/// 까닭이고 나중에 다시 부른다.
pub trait RunRecords: Send + Sync {
    /// 로컬 실행으로 바꾼 제출의 실행을 찾고, 없으면 만든다. 요청으로 다시 제출하지 않는다. 같은 키의 요청에는 앞서
    /// 넘겼다는 답이 보관돼 있어 실행이 만들어지지 않는다.
    fn start(&self, submission: &Submission) -> Result<Verdict, String>;

    /// 기기 ID가 `ran_on`인 노드에서 돈 실행을 끝난 실행으로 저장한다. 같은 요청 키의 실행이 이미 있으면 새로 만들지
    /// 않고 그 실행으로 답한다.
    fn keep(&self, ran_on: &str, record: &LocalRunRecord) -> Result<Verdict, String>;
}

/// 답을 기다리는 질의.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// 질의 항목의 순번.
    pub seq: u64,
    pub at_ms: u64,
}

/// 마지막으로 받은 답의 요약. 내용은 부르는 쪽이 따로 저장한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    pub at_ms: u64,
    pub state: String,
    pub ended: bool,
}

/// 로컬 실행으로 바꾼 제출.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRun {
    /// 바꾼 시각.
    pub at_ms: u64,
    /// 정의와 입력. 기록을 넣은 뒤에는 쓸 곳이 없어 지운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission: Option<Submission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// 이 머신이 실행을 만들지 않은 까닭.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// 기록을 넣은 시각.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_at_ms: Option<u64>,
}

impl LocalRun {
    /// 아직 실행을 만들지 못했고 다시 해 볼 것인가.
    pub fn to_start(&self) -> bool {
        self.run_id.is_none() && self.refused.is_none()
    }

    /// 실행이 있고 끝나지 않았는가.
    pub fn running(&self) -> bool {
        self.run_id.is_some() && self.ended_at_ms.is_none()
    }
}

/// 이 노드가 넘긴 제출 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandedItem {
    /// 제출의 요청 키.
    pub key: String,
    #[serde(default)]
    pub name: Option<String>,
    pub at_ms: u64,
    /// 마지막으로 실어 보낸 네트워크의 마스터. 실어 보낸 적이 없으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    /// 답을 기다리는 질의. 물은 순서다. 답이 오래 오지 않아 다시 물었으면 둘 이상이다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<Asked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<Heard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalRun>,
}

impl HandedItem {
    /// 더 볼 것이 없어진 시각. 마스터에서 끝났다고 들은 때나 로컬 실행이 끝난 때다.
    fn closed_at(&self) -> Option<u64> {
        match &self.local {
            Some(local) => local.ended_at_ms,
            None => self.heard.as_ref().filter(|h| h.ended).map(|h| h.at_ms),
        }
    }
}

/// 로컬 실행으로 바꾸지 않은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotLocal {
    /// 그런 제출이 없다.
    NoSuchItem,
    /// 다른 노드가 만든 항목이다.
    FromBelow,
    /// 이 제출이나 요청 키가 같은 다른 제출을 위로 실어 보낸 적이 있다.
    AlreadySent,
}

/// 기록을 넣지 않은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRecorded {
    /// 로컬 실행으로 바꾼 제출의 실행이 아니다.
    NotALocalRun,
    TooLarge {
        bytes: u64,
    },
}

impl Outbox {
    /// 새로 담은 제출 항목을 넘긴 제출로 적는다.
    pub fn list_handed(&mut self, item: &Carried, submission: &Submission, now_ms: u64) {
        let one = HandedItem {
            key: submission.key.clone(),
            name: submission.workflow["name"].as_str().map(str::to_string),
            at_ms: now_ms,
            master: None,
            asked: Vec::new(),
            heard: None,
            local: None,
        };
        self.handed.insert(item.seq, one);
    }

    /// `master`에게 실어 보낸 항목 가운데 이 노드가 넘긴 제출이 있으면 그 마스터를 적는다.
    pub(crate) fn note_sent(&mut self, items: &[Carried], master: &str) {
        for item in items.iter().filter(|item| item.kind == SUBMISSION_KIND) {
            // 아래에서 받은 제출의 순번은 다른 노드의 것이라 같은 수일 수 있다.
            if let Some(one) = self.handed.get_mut(&item.seq)
                && item.body["key"] == one.key
            {
                one.master = Some(master.to_string());
            }
        }
    }

    /// 항목 `(origin, seq)`인 제출을 로컬 실행으로 등록하고 목록에서 뺀다. 답은 그 요청 키다. 이미 바꾼 것이면 등록은
    /// 그대로이고, 실행을 만들지 못한 까닭이 있었으면 지워 다시 해 보게 한다. 저장은 부르는 쪽이 한 번에 한다.
    pub fn take_local(
        &mut self,
        me: &str,
        origin: &str,
        seq: u64,
        now_ms: u64,
    ) -> Result<String, NotLocal> {
        let listed = |item: &&crate::upward::Item| {
            item.carried.kind == SUBMISSION_KIND
                && item.carried.origin == origin
                && item.carried.seq == seq
        };
        let found = self.items.iter().find(listed);
        if origin != me {
            return Err(match found {
                Some(_) => NotLocal::FromBelow,
                None => NotLocal::NoSuchItem,
            });
        }
        let body = found.map(|item| item.carried.body.clone());
        let key = &self.handed.get(&seq).ok_or(NotLocal::NoSuchItem)?.key;
        // 상위가 가져간 제출을 같은 키로 다시 내면 새 순번을 받는다. 그것까지 여기서 돌리면 마스터와 두 번 돈다.
        let sent = found.is_some_and(|item| item.sent.is_some())
            || self
                .handed
                .values()
                .any(|other| other.key == *key && other.master.is_some());
        let one = self.handed.get_mut(&seq).ok_or(NotLocal::NoSuchItem)?;
        if let Some(local) = &mut one.local {
            local.refused = None;
            return Ok(one.key.clone());
        }
        // 목록에 없으면 상위가 이미 가져갔다.
        let (Some(body), false) = (body, sent) else {
            return Err(NotLocal::AlreadySent);
        };
        let submission: Submission =
            serde_json::from_value(body).map_err(|_| NotLocal::NoSuchItem)?;
        one.local = Some(LocalRun {
            at_ms: now_ms,
            submission: Some(submission),
            run_id: None,
            refused: None,
            ended_at_ms: None,
            recorded_at_ms: None,
        });
        let key = one.key.clone();
        self.items
            .retain(|item| item.carried.origin != me || item.carried.seq != seq);
        Ok(key)
    }

    /// 요청 키가 `key`인 로컬 실행.
    pub fn local_run(&self, key: &str) -> Option<&LocalRun> {
        self.handed
            .values()
            .filter(|one| one.key == key)
            .find_map(|one| one.local.as_ref())
    }

    pub fn local_run_mut(&mut self, key: &str) -> Option<&mut LocalRun> {
        self.handed
            .values_mut()
            .filter(|one| one.key == key)
            .find_map(|one| one.local.as_mut())
    }

    /// 로컬 실행 `run_id`가 접수되지 않고 끝났다. 까닭 `why`로 거절된 것과 같이 두어 같은 명령이 다시 해 보게 한다. 그
    /// 실행을 만든 제출이 아니면 거짓이다.
    pub fn local_not_taken(&mut self, key: &str, run_id: &str, why: &str) -> bool {
        match self.local_run_mut(key) {
            Some(run) if run.run_id.as_deref() == Some(run_id) => {
                run.run_id = None;
                run.ended_at_ms = None;
                run.refused = Some(why.to_string());
                true
            }
            _ => false,
        }
    }

    /// 끝나지 않은 로컬 실행의 요청 키.
    pub fn running_here(&self) -> impl Iterator<Item = &String> {
        self.handed
            .values()
            .filter(|one| one.local.as_ref().is_some_and(LocalRun::running))
            .map(|one| &one.key)
    }

    /// 아직 실행을 만들지 못한 로컬 실행.
    pub fn to_start_here(&self) -> impl Iterator<Item = &Submission> {
        self.handed
            .values()
            .filter_map(|one| one.local.as_ref())
            .filter(|local| local.to_start())
            .filter_map(|local| local.submission.as_ref())
    }

    /// 넘긴 제출 `seq`의 상태를 묻는 항목을 담는다. 앞서 물은 것이 아직 올라가지 않았거나 물은 지 `late_ms`가 지나지
    /// 않았으면 새로 묻지 않고 거짓이다. 지났으면 답이 오던 길이 끊겼을 수 있으므로 새로 묻는다. 앞의 답도 계속
    /// 기다려 먼저 오면 받는다. 실어 보낸 적이 없는 제출은 물을 곳이 없다.
    pub fn ask(&mut self, me: &str, seq: u64, now_ms: u64, late_ms: u64) -> bool {
        let Some(one) = self.handed.get(&seq) else {
            return false;
        };
        let Some(master) = one.master.clone() else {
            return false;
        };
        let key = one.key.clone();
        if let Some(asked) = one.asked.last() {
            // 아직 올라가지 않은 질의는 그대로 있다.
            let listed = self
                .items
                .iter()
                .any(|item| item.carried.origin == me && item.carried.seq == asked.seq);
            if listed || now_ms < asked.at_ms.saturating_add(late_ms) {
                return false;
            }
        }
        let Ok(item) = self.push_query(master, me, QUERY_KIND, json!(Query { key })) else {
            return false;
        };
        if let Some(one) = self.handed.get_mut(&seq) {
            one.asked.push(Asked {
                seq: item.seq,
                at_ms: now_ms,
            });
        }
        true
    }

    /// 온 답 가운데 넘긴 제출의 것: (제출의 순번, 답). 한 제출의 답이 여럿이면 나중에 물은 것의 답이다.
    pub fn answers_to_keep(&self) -> Vec<(u64, Reply)> {
        let of = |one: &HandedItem| {
            let asked = |reply: &&Reply| one.asked.iter().any(|asked| asked.seq == reply.seq);
            let arrived = self.replies.arrived.iter().filter(asked);
            arrived.max_by_key(|reply| reply.seq).cloned()
        };
        self.handed
            .iter()
            .filter_map(|(seq, one)| Some((*seq, of(one)?)))
            .collect()
    }

    /// 제출 `seq`의 답을 저장했다. 온 답에서 지우고 요약을 적는다. 답으로 읽지 못했으면 `heard`가 없다. 그보다 먼저
    /// 물은 것은 더 기다리지 않고, 끝났다는 답이면 나중에 물은 것도 기다리지 않는다. 그런 질의의 답은 이미 왔어도
    /// 지운다.
    pub fn answer_kept(&mut self, seq: u64, reply: &Reply, heard: Option<Heard>) {
        let mut over = vec![reply.seq];
        if let Some(one) = self.handed.get_mut(&seq)
            && one.asked.iter().any(|asked| asked.seq == reply.seq)
        {
            let ended = heard.as_ref().is_some_and(|heard| heard.ended);
            one.asked.retain(|asked| {
                let waits = !ended && asked.seq > reply.seq;
                if !waits {
                    over.push(asked.seq);
                }
                waits
            });
            if heard.is_some() {
                one.heard = heard;
            }
        }
        for question in over {
            self.replies.forget_own(question);
        }
    }

    /// 실행 `run_id`의 기록을 항목으로 담는다. 이미 담았으면 담지 않고 그때의 시각을 준다.
    pub fn record_local(
        &mut self,
        me: &str,
        run_id: &str,
        run: Value,
        now_ms: u64,
    ) -> Result<u64, NotRecorded> {
        let one = self
            .handed
            .values()
            .filter_map(|one| one.local.as_ref())
            .find(|local| local.run_id.as_deref() == Some(run_id))
            .ok_or(NotRecorded::NotALocalRun)?;
        if let Some(at) = one.recorded_at_ms {
            return Ok(at);
        }
        let submission = one.submission.clone().ok_or(NotRecorded::NotALocalRun)?;
        let key = submission.key.clone();
        let record = LocalRunRecord {
            submission,
            recorded_at_ms: now_ms,
            run,
        };
        self.push(me, LOCAL_RUN_KIND, json!(record))
            .map_err(|PushError::TooLarge { bytes }| NotRecorded::TooLarge { bytes })?;
        if let Some(local) = self.local_run_mut(&key) {
            local.recorded_at_ms = Some(now_ms);
            local.submission = None;
            local.ended_at_ms.get_or_insert(now_ms);
        }
        Ok(now_ms)
    }

    /// 끝난 것을 안 지 `keep_ms`가 지난 제출을 지우고 그 순번을 준다. 그때는 실행 기록도 지워져 볼 것이 없다.
    pub fn forget_closed(&mut self, now_ms: u64, keep_ms: u64) -> Vec<u64> {
        let old = |one: &HandedItem| {
            one.closed_at()
                .is_some_and(|at| at.saturating_add(keep_ms) <= now_ms)
        };
        let gone: Vec<u64> = self
            .handed
            .iter()
            .filter(|(_, one)| old(one))
            .map(|(seq, _)| *seq)
            .collect();
        self.handed.retain(|seq, _| !gone.contains(seq));
        gone
    }
}

impl Inbox {
    /// 실행이 없는 요청 키에 대해 이 마스터가 아는 것.
    pub fn answer_without_a_run(&self, key: &str) -> Answer {
        let same = |body: &Value| body["key"] == key;
        let waiting = |item: &&Carried| item.kind == SUBMISSION_KIND && same(&item.body);
        if self.waiting.iter().any(|item| waiting(&item)) {
            return Answer::without_a_run(key, "waiting");
        }
        let refused = self
            .handled
            .iter()
            .rev()
            .filter(|one| one.kind == SUBMISSION_KIND && same(&one.body))
            .find_map(|one| one.body["refused"].as_str());
        match refused {
            Some(why) => Answer {
                refused: Some(why.to_string()),
                ..Answer::without_a_run(key, "refused")
            },
            None => Answer::without_a_run(key, "not_found"),
        }
    }

    /// 질의를 꺼내고 답을 둔다. 같은 질의가 다시 와도 다시 답하면 되므로 처리한 목록에 남기지 않는다. 기다리는 항목이
    /// 아니면 거짓이다.
    pub fn answer_query(&mut self, origin: &str, seq: u64, answer: Option<Answer>) -> bool {
        let before = self.waiting.len();
        self.waiting
            .retain(|item| item.origin != origin || item.seq != seq);
        if self.waiting.len() == before {
            return false;
        }
        let body = answer.map_or(Value::Null, Answer::body);
        if self.replies.reply(origin, seq, body).is_err() {
            self.replies.accept(Reply {
                origin: origin.to_string(),
                seq,
                body: Value::Null,
            });
        }
        true
    }
}

#[cfg(test)]
#[path = "handed_tests.rs"]
mod tests;
