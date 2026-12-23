//! 이 머신에서 돌리지 않는 제출을 "위로 올릴 목록"에 담는 일과, 마스터가 넘어온 제출을 실행으로 만드는 일. 뜻은
//! `tasty_network_nodes::submit`에 있다.
//!
//! 마스터는 받은 제출을 저장해 둔 채로 이 프로그램에 내고, 답을 받은 뒤에 처리한 것으로 적는다. 프로그램은 요청
//! 키의 실행을 먼저 찾고 없을 때만 만들므로, 실행을 만들고 적기 전에 꺼져도 실행은 하나다. 저장소나 큐가 지금
//! 답하지 못한 것과 그 사이 이 머신이 마스터가 아니게 된 것은 거절이 아니므로 제출을 남겨 두고 다음 주기에 다시
//! 한다. 다른 변화를 그래프에 적는 일(`changes`)과는
//! 스레드가 따로라 서로 기다리지 않는다.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_ipc::protocol::ERR_IDEMPOTENCY_KEY_CONFLICT;
use tasty_network_nodes::handed::{LOCAL_RUN_KIND, LocalRun, QUERY_KIND};
use tasty_network_nodes::intake::Accepting;
use tasty_network_nodes::submit::{HandError, Handed, Stand, Submission, Submissions, Verdict};
use tasty_network_nodes::upward::Carried;
use tasty_settings::NetworkRole;

use crate::host::HostError;
use crate::results::{SUBMIT_METHOD, text};
use crate::service::lock;
use crate::store::now_ms;
use crate::{NetworkNodes, Refusal};

/// 이 프로그램에 넣은 제출의 답을 기다리는 시간.
const SUBMIT_WAIT: Duration = Duration::from_secs(30);
const INVALID_PARAMS: i64 = -32602;

/// 넘어온 제출을 실행으로 만드는 스레드의 상태.
#[derive(Default)]
pub(crate) struct Arrivals {
    running: Mutex<bool>,
    /// 아직 만들지 못한 제출의 요청 키와 그 까닭. 같은 까닭을 주기마다 다시 남기지 않는다.
    told: Mutex<BTreeMap<String, String>>,
}

type ItemId = (String, u64);

fn id_of(item: &Carried) -> ItemId {
    (item.origin.clone(), item.seq)
}

/// 제출의 오류가 다시 해도 같은 거절이면 그 까닭이다.
fn refusal(error: &Value) -> Option<String> {
    let lasting = match error["code"].as_i64()? {
        // 재시작 뒤에 남지 않는 저장소로 뜬 것은 제출의 잘못이 아니다.
        INVALID_PARAMS => error["data"]["store_durable"] != false,
        code => code == i64::from(ERR_IDEMPOTENCY_KEY_CONFLICT),
    };
    if !lasting {
        return None;
    }
    let message = error["message"].as_str().unwrap_or("refused");
    Some(match error["data"]["location"].as_str() {
        Some(location) if !location.is_empty() => format!("{message} (at {location})"),
        _ => message.to_string(),
    })
}

impl NetworkNodes {
    /// 넘어온 제출을 처리하는 스레드를 띄운다. 돌고 있으면 그 스레드가 마저 처리한다.
    pub(crate) fn handle_submissions(&self) {
        let mut running = lock(&self.inner.arrivals.running);
        if *running || self.untried(&BTreeSet::new()).is_empty() {
            return;
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("network-submissions".into())
            .spawn(move || service.work_through_submissions());
        match spawned {
            Ok(_) => *running = true,
            Err(error) => {
                tracing::warn!(%error, "the thread that takes the submissions from below did not start")
            }
        }
    }

    /// 마스터가 받아 둔 실행의 일(제출, 질의, 로컬 실행의 기록) 가운데 `tried`에 없는 것.
    fn untried(&self, tried: &BTreeSet<ItemId>) -> Vec<Carried> {
        if self.settings().role != NetworkRole::Master {
            return Vec::new();
        }
        // 목록을 읽지 못했으면 관리 스레드가 다음 주기에 다시 부른다.
        let inbox = self.seen(|view| view.inbox.clone()).unwrap_or_default();
        inbox
            .about_runs()
            .filter(|item| !tried.contains(&id_of(item)))
            .cloned()
            .collect()
    }

    /// 받은 순서로 한 번씩 해 본다. 하지 못한 것은 남기고 다음 것으로 넘어간다.
    fn work_through_submissions(&self) {
        let mut tried = BTreeSet::new();
        loop {
            let left = self.untried(&tried);
            if left.is_empty() {
                // 끝내기로 정하는 것과 새 제출을 받는 것이 엇갈리지 않게 잠금 안에서 한 번 더 본다.
                let mut running = lock(&self.inner.arrivals.running);
                if self.untried(&tried).is_empty() {
                    *running = false;
                    return;
                }
                continue;
            }
            for item in left {
                tried.insert(id_of(&item));
                match item.kind.as_str() {
                    QUERY_KIND => self.take_query(&item),
                    LOCAL_RUN_KIND => self.take_local_record(&item),
                    _ => self.take_submission(&item),
                }
            }
        }
    }

    fn take_submission(&self, item: &Carried) {
        let (origin, seq) = (item.origin.as_str(), item.seq);
        let submission: Submission = match serde_json::from_value(item.body.clone()) {
            Ok(submission) => submission,
            Err(error) => {
                tracing::warn!(%origin, seq, %error, "an item is not a submission; it is dropped");
                let body = json!({ "refused": format!("not a submission: {error}") });
                self.finish_submission(item, body);
                return;
            }
        };
        let key = submission.key.clone();
        let verdict = match self.run_of(&submission) {
            Ok(verdict) => verdict,
            Err(why) => {
                let before = lock(&self.inner.arrivals.told).insert(key.clone(), why.clone());
                if before.as_ref() != Some(&why) {
                    tracing::warn!(%origin, seq, %key, %why, "a submission from below is not turned into a run yet; it waits");
                }
                return;
            }
        };
        lock(&self.inner.arrivals.told).remove(&key);
        match &verdict {
            Verdict::RunId(run_id) => {
                tracing::info!(%origin, seq, %key, %run_id, "a submission from below became a run")
            }
            Verdict::Refused(why) => {
                tracing::warn!(%origin, seq, %key, %why, "a submission from below was refused")
            }
        }
        #[cfg(test)]
        crate::seam::reach(self, "a submission became a run");
        self.finish_submission(item, json!(submission.taken(verdict)));
    }

    pub(crate) fn finish_submission(&self, item: &Carried, body: Value) {
        let kept = self.with_inbox(|inbox| {
            let handled = inbox.finish(&item.origin, item.seq, Some(body), now_ms());
            ((), handled.is_some())
        });
        if let Err(refusal) = kept {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the submission is looked up again",
                refusal.message
            );
        }
    }

    /// 넘어온 제출을 처리하는 스레드가 돌고 있는가.
    #[cfg(test)]
    pub(crate) fn taking_submissions(&self) -> bool {
        *lock(&self.inner.arrivals.running)
    }

    /// 이 제출의 실행을 찾거나 만들게 한다. `Err`는 지금은 정하지 못한 까닭이다.
    pub(crate) fn run_of(&self, submission: &Submission) -> Result<Verdict, String> {
        // 재시작 뒤에 남지 않는 저장소로 떴으면 실행을 잃는다.
        self.takes_work().map_err(text)?;
        let answer = self
            .host()
            .call(SUBMIT_METHOD, submission.as_request(), None, SUBMIT_WAIT);
        match answer {
            Ok(answer) => {
                if let Some(run_id) = answer["run_id"].as_str() {
                    return Ok(Verdict::RunId(run_id.to_string()));
                }
                // 바로 받을 수 있을 때만 받는 제출이다. 지금 받지 못한 것이 그 제출의 결과다.
                if answer["admission"] == "busy" {
                    let why = answer["reason"].as_str().unwrap_or("busy");
                    return Ok(Verdict::Refused(why.to_string()));
                }
                Err(format!("{SUBMIT_METHOD} answered an unexpected shape"))
            }
            Err(HostError::Answered(error)) => refusal(&error)
                .map(Verdict::Refused)
                .ok_or_else(|| error.to_string()),
            Err(HostError::NoAnswer(why)) => Err(why),
        }
    }
}

impl Submissions for NetworkNodes {
    fn stand(&self) -> Result<Stand, String> {
        if self.settings().role == NetworkRole::Master {
            return Ok(Stand::Master);
        }
        let own = self.seen(|view| view.membership.clone()).map_err(text)?;
        Ok(if own.is_some() {
            Stand::Member
        } else {
            Stand::Alone
        })
    }

    fn entrusted(&self, key: &str) -> Result<bool, String> {
        let outbox = self.seen(|view| view.outbox.clone()).map_err(text)?;
        Ok(outbox.entrusted.contains_key(key))
    }

    fn accept(&self) -> Option<Accepting> {
        self.inner.intake.accept()
    }

    fn local_run(&self, key: &str) -> Result<Option<LocalRun>, String> {
        let outbox = self.seen(|view| view.outbox.clone()).map_err(text)?;
        Ok(outbox.local_run(key).cloned())
    }

    fn hand_over(&self, one: Submission) -> Result<Handed, HandError> {
        let unavailable = |refusal: Refusal| HandError::Unavailable(text(refusal));
        let me = self.device_id().map_err(unavailable)?;
        self.forget_closed();
        let kept = self
            .with_outbox(|outbox| {
                // 제출을 가르는 사이에 로컬 실행으로 바뀌었다. 담으면 마스터에서도 돈다.
                if outbox.local_run(&one.key).is_some() {
                    let why = "the submission with that request key was just taken to run on this machine; submit it again";
                    return (Err(HandError::Unavailable(why.into())), false);
                }
                let kept = outbox.hand_over(&me, &one);
                let added = matches!(kept, Ok((_, true)));
                if let Ok((item, true)) = &kept {
                    outbox.list_handed(item, &one, now_ms());
                }
                (kept, added)
            })
            .map_err(unavailable)?;
        kept.map(|(item, _)| Handed {
            origin: item.origin,
            seq: item.seq,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_answer_that_stays_the_same_refuses_a_submission() {
        for (error, refused) in [
            (
                json!({"code": -32602, "message": "no", "data": {"location": "/jobs/0"}}),
                Some("no (at /jobs/0)"),
            ),
            (json!({"code": -32063, "message": "taken"}), Some("taken")),
            (
                json!({"code": -32602, "message": "no",
                    "data": {"location": "/durability", "store_durable": false}}),
                None,
            ),
            (json!({"code": -32603, "message": "store"}), None),
            (json!({"code": -32062, "message": "queue"}), None),
            (json!({"code": -32064, "message": "ran"}), None),
            (json!({"message": "no code"}), None),
        ] {
            assert_eq!(refusal(&error).as_deref(), refused, "{error}");
        }
    }
}
