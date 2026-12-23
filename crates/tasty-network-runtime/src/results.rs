//! 맡은 workflow의 상태와 결과를 위로 올리고, 마스터에서 그것을 기다린다. 뜻과 부르는 순서는
//! `tasty_network_nodes::results`에 있고, 여기서는 파일과 스레드를 다룬다.
//!
//! 맡은 쪽은 상위가 넘긴 제출을 이 프로그램에 넣기 전에 요청 키를 적는다([`NetworkNodes::take_on`]).
//! 마스터가 자기 자신에게 맡긴 것은 당겨 갈 상위가 없으므로 받은 항목 목록에 바로 둔다.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::results::WORKFLOW_KIND;
use tasty_network_nodes::upward::{PushError, REPORT_BYTES};
use tasty_network_nodes::{Progress, Report, WorkflowReports, WorkflowResults};

use crate::service::lock;
use crate::{NetworkNodes, Refusal};

/// 맡은 머신이 workflow를 접수하는 요청.
pub(crate) const SUBMIT_METHOD: &str = "agent.workflow_submit";

fn text(refusal: Refusal) -> String {
    format!("{} ({})", refusal.message, refusal.reason)
}

/// 이 프로그램이 처리하는 중인 제출 하나. 버려지면 처리가 끝난 것이다.
pub(crate) struct Taking<'a> {
    service: &'a NetworkNodes,
    key: String,
    /// 이 제출이 키를 새로 적었다.
    added: bool,
}

impl Taking<'_> {
    /// 제출의 답이 왔다. 자리가 없다는 답이면 접수되지 않았으므로 적은 것을 지운다. 오류와 답이 없는 것은
    /// 접수됐는지 모르므로 남긴다.
    pub(crate) fn answered(self, answer: Option<&Value>) {
        if self.added
            && answer.is_some_and(|answer| answer["admission"] == "busy")
            && let Err(why) = self.service.forget(&self.key)
        {
            tracing::warn!(key = %self.key, %why, "a workflow that was not taken stays on the list of entrusted ones");
        }
    }
}

impl Drop for Taking<'_> {
    fn drop(&mut self) {
        let mut submitting = lock(&self.service.inner.upward.submitting);
        if let Some(count) = submitting.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                submitting.remove(&self.key);
            }
        }
    }
}

impl NetworkNodes {
    /// `master`가 요청 키 `key`로 맡긴 제출을 받는다. 적지 못하면 결과를 올릴 수 없으므로 제출을 받지 않는다.
    pub(crate) fn take_on(&self, key: &str, master: &str) -> Result<Taking<'_>, Refusal> {
        *lock(&self.inner.upward.submitting)
            .entry(key.to_string())
            .or_default() += 1;
        let mut taking = Taking {
            service: self,
            key: key.to_string(),
            added: false,
        };
        taking.added = self.with_outbox(|outbox| {
            let known = outbox.entrusted.get(key).map(String::as_str) == Some(master);
            if !known {
                outbox.entrusted.insert(key.to_string(), master.to_string());
            }
            (!known, !known)
        })?;
        Ok(taking)
    }

    /// 마스터가 자기 자신에게 맡긴 workflow의 상태를 받은 항목 목록에 둔다. 두 파일 사이에 꺼지면 맡은 키가
    /// 남아 같은 상태를 다시 알리게 되는데, 끝난 결과는 한 번만 반영된다.
    fn report_here(&self, me: &str, mut report: Report) -> Result<(), Refusal> {
        report.shrink(REPORT_BYTES);
        let (key, ended) = (report.key.clone(), report.ended);
        self.with_inbox(|inbox| {
            inbox.add_own(me, WORKFLOW_KIND, json!(report));
            ((), true)
        })?;
        if ended {
            self.with_outbox(|outbox| ((), outbox.entrusted.remove(&key).is_some()))?;
        }
        Ok(())
    }
}

impl WorkflowReports for NetworkNodes {
    fn entrusted(&self) -> Result<Vec<String>, String> {
        let outbox = self.seen(|view| view.outbox.clone()).map_err(text)?;
        // 목록을 읽은 뒤에 본다. 여기 없는 제출은 이 프로그램이 이미 처리했다.
        let submitting = lock(&self.inner.upward.submitting);
        Ok(outbox
            .entrusted
            .keys()
            .filter(|key| !submitting.contains_key(*key))
            .cloned()
            .collect())
    }

    fn report(&self, report: Report) -> Result<bool, String> {
        let me = self.device_id().map_err(text)?;
        let master = self
            .with_outbox(|outbox| (outbox.entrusted.get(&report.key).cloned(), false))
            .map_err(text)?;
        match master {
            None => Ok(false),
            Some(master) if master == me => {
                self.report_here(&me, report).map_err(text)?;
                Ok(true)
            }
            Some(_) => self
                .with_outbox(|outbox| {
                    let kept = outbox.report(&me, report);
                    let changed = matches!(kept, Ok(true));
                    (kept, changed)
                })
                .map_err(text)?
                .map_err(|PushError::TooLarge { bytes }| {
                    format!("the state takes {bytes} bytes even without its results")
                }),
        }
    }

    fn forget(&self, key: &str) -> Result<(), String> {
        self.with_outbox(|outbox| ((), outbox.entrusted.remove(key).is_some()))
            .map_err(text)
    }
}

impl WorkflowResults for NetworkNodes {
    fn expect(&self, node: &str, key: &str) -> Result<(), String> {
        self.with_inbox(|inbox| ((), inbox.expect(node, key)))
            .map_err(text)
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        self.seen(|view| Ok(view.inbox.clone()?.progress(key)))
            .map_err(text)
    }

    fn wait(&self, key: &str, timeout: Duration) -> Result<Progress, String> {
        crate::view::off_main("a wait for the result of a workflow");
        let deadline = Instant::now() + timeout;
        let (arrived, changed) = &self.inner.upward.arrived;
        let mut held = lock(arrived);
        loop {
            let progress = self.progress(key)?;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !matches!(progress, Progress::Open(_)) {
                return Ok(progress);
            }
            held = changed
                .wait_timeout(held, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    fn done(&self, key: &str) -> Result<(), String> {
        self.with_inbox(|inbox| ((), inbox.expected.remove(key).is_some()))
            .map_err(text)
    }
}
