//! 맡은 workflow의 상태와 결과를 위로 올리고, 마스터에서 그것을 기다린다. 뜻과 부르는 순서는
//! `tasty_network_nodes::results`에 있고, 여기서는 파일과 스레드를 다룬다.
//!
//! 맡은 쪽은 상위가 넘긴 제출을 이 프로그램에 넣기 전에 요청 키를 적는다([`NetworkNodes::take_on`]).
//! 마스터가 자기 자신에게 맡긴 것은 당겨 갈 상위가 없으므로 받은 항목 목록에 바로 둔다.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::placement::Failure;
use tasty_network_nodes::results::WORKFLOW_KIND;
use tasty_network_nodes::upward::{PushError, REPORT_BYTES};
use tasty_network_nodes::{Progress, Report, StopCause, WorkflowReports, WorkflowResults};

use crate::service::lock;
use crate::store::now_ms;
use crate::{NetworkNodes, Refusal};

/// 맡은 머신이 workflow를 접수하는 요청.
pub(crate) const SUBMIT_METHOD: &str = "agent.workflow_submit";

/// 접수되지 않고 끝난 로컬 실행의 까닭.
const NOT_FREE: &str = "what the workflow takes was not free when it was submitted";

pub(crate) fn text(refusal: Refusal) -> String {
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
            && let Err(why) = self.service.drop_entrusted(&self.key)
        {
            tracing::warn!(key = %self.key, %why, "a workflow that was not taken stays on the list of entrusted ones");
        }
    }

    /// 적는 사이에 그 네트워크에서 벗어 제출을 받지 않는다. 이 제출이 새로 적은 것을 지운다.
    fn refused(self) {
        if !self.added {
            return;
        }
        let forgotten = self.service.with_outbox(|outbox| {
            let listed = outbox.entrusted.remove(&self.key).is_some();
            ((), outbox.drop_verdict(&self.key) || listed)
        });
        if let Err(refusal) = forgotten {
            tracing::warn!(key = %self.key, why = refusal.message, "a workflow that was not taken stays on the list of entrusted ones");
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
        drop(submitting);
        // 처리하는 사이에 벗어 멈춰야 하는 것이 됐을 수 있다.
        self.service.tell_runs_to_stop();
    }
}

impl NetworkNodes {
    /// `master`가 요청 키 `key`로 맡긴 제출을 받는다. 적지 못하면 결과를 올릴 수 없으므로 제출을 받지 않는다.
    pub(crate) fn take_on(&self, key: &str, master: &str) -> Result<Taking<'_>, Refusal> {
        *lock(&self.inner.upward.submitting)
            .entry(key.to_string())
            .or_default() += 1;
        // 파일에 적기 전에 둔다. `forget`이 이것을 못 봤으면 아래의 적기가 그 뒤에 돌아 키를 다시 적는다.
        if let Some(taken) = lock(&self.inner.upward.taken).as_mut() {
            taken.insert(key.to_string());
        }
        let mut taking = Taking {
            service: self,
            key: key.to_string(),
            added: false,
        };
        // 앞에 벗으면서 멈출 것으로 옮기지 못한 것이 있으면 먼저 옮긴다. 그 뒤에 맡는 것과 섞이지 않는다.
        self.move_left_runs()?;
        // 종료 기록은 이 목록을 읽어 적는다. 같은 잠금 안에서 보므로, 여기 적은 키는 기록에 들거나 받지 않은 것이다.
        taking.added = self.with_outbox(|outbox| {
            if let Err(refusal) = self.takes_work() {
                return (Err(refusal), false);
            }
            let known = outbox.entrusted.get(key).map(String::as_str) == Some(master);
            if !known {
                outbox.entrusted.insert(key.to_string(), master.to_string());
            }
            (Ok(!known), !known)
        })??;
        // 소속을 확인한 뒤 적기 전에 벗었으면, 벗을 때 멈출 것으로 옮긴 목록에 이 키가 없다.
        if self.device_id()? != master
            && self
                .seen(|view| view.membership.clone())?
                .is_none_or(|own| own.master != master)
        {
            taking.refused();
            return Err(Refusal::new(
                "not_member",
                "this Tasty left that master's network while it took the workflow",
            ));
        }
        Ok(taking)
    }

    fn drop_entrusted(&self, key: &str) -> Result<(), String> {
        self.with_outbox(|outbox| ((), outbox.entrusted.remove(key).is_some()))
            .map_err(text)
    }

    /// 이 노드의 "위로 올릴 목록"에 그 키의 항목이 남아 있는지 답한다.
    pub(crate) fn answer_holds(&self, master: &str, params: &Value) -> Result<Value, Value> {
        let Some(key) = params["key"].as_str() else {
            return Err(json!({ "code": -32602, "message": "missing key" }));
        };
        let held = self
            .with_outbox(|outbox| (outbox.holds(master, key), false))
            .map_err(|refusal| refusal.error())?;
        Ok(json!({ "held": held }))
    }

    /// 마스터가 자기 자신에게 맡긴 workflow의 상태를 받은 항목 목록에 둔다. 두 파일 사이에 꺼지면 맡은 키가
    /// 남아 같은 상태를 다시 알리게 되는데, 끝난 결과는 한 번만 반영된다.
    fn report_here(
        &self,
        me: &str,
        mut report: Report,
        needed: &BTreeSet<String>,
    ) -> Result<(), Refusal> {
        report.shrink(REPORT_BYTES, needed);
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
            .chain(outbox.running_here())
            .filter(|key| !submitting.contains_key(*key))
            .cloned()
            .collect())
    }

    fn report(&self, report: Report, needed: &BTreeSet<String>) -> Result<bool, String> {
        if self.stopped_by_shutdown(&report).map_err(text)? {
            return Ok(false);
        }
        // 로컬 실행은 올리지 않고 끝난 것만 적는다.
        let local = self.with_outbox(|outbox| match outbox.local_run_mut(&report.key) {
            Some(run) => {
                let ended = report.ended && run.ended_at_ms.is_none();
                if ended {
                    run.ended_at_ms = Some(now_ms());
                }
                (true, ended)
            }
            None => (false, false),
        });
        if local.map_err(text)? {
            return Ok(true);
        }
        let me = self.device_id().map_err(text)?;
        let master = self
            .with_outbox(|outbox| (outbox.entrusted.get(&report.key).cloned(), false))
            .map_err(text)?;
        match master {
            None => Ok(false),
            Some(master) if master == me => {
                self.report_here(&me, report, needed).map_err(text)?;
                Ok(true)
            }
            Some(_) => self
                .with_outbox(|outbox| {
                    let kept = outbox.report(&me, report, needed);
                    let changed = matches!(kept, Ok(true));
                    (kept, changed)
                })
                .map_err(text)?
                .map_err(|PushError::TooLarge { bytes }| {
                    format!("the state takes {bytes} bytes even without its results")
                }),
        }
    }

    fn forget(&self, key: &str) -> Result<bool, String> {
        self.with_outbox(|outbox| {
            // 로컬 실행의 실행이 지워졌다. 더 도는 것이 아니다.
            if let Some(run) = outbox.local_run_mut(key) {
                run.ended_at_ms.get_or_insert_with(now_ms);
                return (true, true);
            }
            // 확인을 마친 뒤에는 받은 제출을 모으지 않으므로 잊어도 되는지 알 수 없다.
            let free = lock(&self.inner.upward.taken)
                .as_ref()
                .is_some_and(|taken| !taken.contains(key));
            let forgotten = free && outbox.entrusted.remove(key).is_some();
            (forgotten, forgotten)
        })
        .map_err(text)
    }

    fn not_taken(&self, key: &str, run_id: &str) -> Result<(), String> {
        self.with_outbox(|outbox| {
            let entrusted = outbox.entrusted.remove(key).is_some();
            (
                (),
                outbox.local_not_taken(key, run_id, NOT_FREE) || entrusted,
            )
        })
        .map_err(text)
    }

    fn checked(&self) {
        *lock(&self.inner.upward.taken) = None;
    }
}

impl WorkflowResults for NetworkNodes {
    fn expect(&self, node: &str, key: &str) -> Result<(), String> {
        // 종료 기록은 이 목록을 읽어 적는다. 같은 잠금 안에서 보므로, 여기 적은 키는 기록에 들거나 맡기지 않은 것이다.
        self.with_inbox(|inbox| {
            let known = inbox.expected.get(key);
            if known.is_some_and(|one| one.device_id == node) {
                return (Ok(()), false);
            }
            if self.inner.shutting_down.load(Ordering::SeqCst) {
                let why = "this Tasty is shutting down and hands over nothing new";
                return (Err(Refusal::new("shutting_down", why)), false);
            }
            (Ok(()), inbox.expect(node, key))
        })
        .and_then(|kept| kept)
        .map_err(text)
    }

    fn progress(&self, key: &str) -> Result<Progress, String> {
        let inbox = self.seen(|view| view.inbox.clone()).map_err(text)?;
        let progress = inbox.progress(key);
        if progress != (Progress::Stopping { give_up: false }) {
            return Ok(progress);
        }
        let give_up = inbox
            .expected
            .get(key)
            .and_then(|one| Some(self.stop_is_out_of_reach(&one.device_id, one.stop?)))
            .unwrap_or(false);
        Ok(Progress::Stopping { give_up })
    }

    fn wait(&self, key: &str, timeout: Duration) -> Result<Progress, String> {
        crate::view::off_main("a wait for the result of a workflow");
        let deadline = Instant::now() + timeout;
        let (arrived, changed) = &self.inner.upward.arrived;
        let mut held = lock(arrived);
        loop {
            let progress = self.progress(key)?;
            let left = deadline.saturating_duration_since(Instant::now());
            let waits = matches!(
                progress,
                Progress::Open(_) | Progress::Stopping { give_up: false }
            );
            if left.is_zero() || !waits {
                return Ok(progress);
            }
            held = changed
                .wait_timeout(held, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    fn on_the_way(&self, node: &str, key: &str) -> Result<bool, Failure> {
        for above in self.way_up(node)? {
            #[cfg(test)]
            crate::seam::reach(self, "asking whether a node holds a result");
            if self.held_at(&above, key)? {
                return Ok(true);
            }
        }
        let here = self.progress(key).map_err(Failure::NotSent)?;
        Ok(matches!(here, Progress::Ended(_) | Progress::Stopped))
    }

    fn done(&self, key: &str) -> Result<(), String> {
        self.with_inbox(|inbox| ((), inbox.let_go(key)))
            .map_err(text)
    }

    fn confirm_stop(&self, node: &str, key: &str) -> Result<(), String> {
        self.with_inbox(|inbox| ((), inbox.confirm_stop(node, key)))
            .map_err(text)
    }

    fn must_stop(&self, key: &str, cause: StopCause) -> Result<(), String> {
        self.with_inbox(|inbox| ((), inbox.must_stop(cause, |known, _| known == key)))
            .map_err(text)
    }

    fn stop_cause(&self, key: &str) -> Result<Option<StopCause>, String> {
        let inbox = self.seen(|view| view.inbox.clone()).map_err(text)?;
        Ok(inbox.expected.get(key).and_then(|one| one.stop))
    }

    fn stops_left(&self) -> Result<Vec<(String, String)>, String> {
        let inbox = self.seen(|view| view.inbox.clone()).map_err(text)?;
        let stops = inbox.stops.iter();
        Ok(stops.map(|(key, on)| (on.clone(), key.clone())).collect())
    }
}
