//! 다시 켜진 노드가 맡아 돌리던 workflow를 판정한다. 판정의 뜻과 규칙은 `tasty_network_nodes::verdicts`에 있고,
//! 여기서는 종료 기록과 실행 기록을 읽어 판정을 적는다.
//!
//! 이 crate를 쓰는 프로그램이 켜질 때 부르는 순서:
//!
//! 1. [`NetworkNodes::judge_restart`]를 부른다. 돌아올 때까지 실행을 시작하지 않는다.
//! 2. 돌려받은 키의 workflow를 취소한다. 취소가 저장된 뒤에 실행을 시작해도 된다.
//! 3. 그 뒤로 네트워크에서 벗으면 맡은 workflow가 멈춰야 하는 것이 된다. [`NetworkNodes::wait_for_runs_to_stop`]을
//!    되풀이해 불러 새로 나온 키를 취소한다.
//! 4. 그 workflow의 프로세스와 쥔 자원의 정리까지 확인한 키마다 [`NetworkNodes::run_stopped`]를 부른다. 결과를
//!    모르는 채 남은 것은 [`NetworkNodes::run_unknown`]을 부른다.

use serde_json::json;
use tasty_network_nodes::StopCause;
use tasty_network_nodes::verdicts::{Decision, Judged, VERDICT_KIND};

use crate::shutdown::ShutdownRecord;
use crate::{NetworkNodes, Refusal};

/// 실행 기록에서 본 workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunSeen {
    /// 기록이 없다.
    Absent,
    /// 끝나지 않았다.
    Open,
    /// 취소로 끝났다.
    Cancelled,
    /// 그 밖의 까닭으로 끝났다.
    Ended,
    /// 기록을 해석하지 못한다. 다시 읽어도 같다.
    Unreadable,
}

impl NetworkNodes {
    /// 맡아 돌리던 workflow마다 이어서 할지 새로 시작할지 적고, 멈춰야 하는 것의 요청 키를 돌려준다. 앞에 켜졌을
    /// 때 멈추지 못한 것도 든다. `seen`은 요청 키의 실행을 읽는다. 오류면 정하지 못한 것이 남았으니 다시 부른다.
    /// 지금 읽지 못한 것만 오류로 답하고, 해석하지 못하는 기록은 [`RunSeen::Unreadable`]로 답한다.
    ///
    /// 종료 기록이 없으면 모두 이어서 한다. 있으면 거기 적힌 것만 정한다. 기록이 없는 실행과 스스로 끝난 실행은
    /// 정하지 않는다. 그것은 켜진 뒤의 확인이 다룬다(`WorkflowReports::entrusted`). 기록을 해석하지 못하는 실행은
    /// 새로 시작해야 하면 멈춰야 하는 것에 넣는다. 멈춘 것을 확인할 수 없으므로 [`Self::run_unknown`]으로 끝난다.
    ///
    /// 마스터가 다른 머신에 맡겨 두고 기다리던 것은 표지가 없으면 멈춰야 하는 회차로 적는다. 멈추고 확인하는 일은
    /// 그것을 기다리는 쪽이 한다(`Progress::Stopping`).
    pub fn judge_restart(
        &self,
        seen: &dyn Fn(&str) -> Result<RunSeen, String>,
    ) -> Result<Vec<String>, Refusal> {
        let record = self.shutdown_record()?;
        let idle = self.with_outbox(|outbox| {
            let idle = outbox.entrusted.is_empty() && outbox.verdicts.is_empty();
            (idle, false)
        })?;
        // 정할 것이 없으면 기기 키를 읽지 못하는 머신도 바로 끝난다.
        if record.is_none() && idle {
            return Ok(Vec::new());
        }
        self.resume_leaving()?;
        let entrusted: Vec<String> =
            self.with_outbox(|outbox| (outbox.entrusted.keys().cloned().collect(), false))?;
        let me = self.device_id()?;
        if let Some(record) = &record {
            self.stop_what_was_awaited(&me, record)?;
        }
        let mut decided = Vec::new();
        for key in entrusted {
            let decision = match &record {
                Some(record) if !record.entrusted.contains_key(&key) => continue,
                Some(record) if !record.resume => Decision::Restart,
                _ => Decision::Resume,
            };
            let run = seen(&key).map_err(|why| Refusal::new("runs_unreadable", why))?;
            let to_stop = decision == Decision::Restart
                && matches!(run, RunSeen::Cancelled | RunSeen::Unreadable);
            if run == RunSeen::Open || to_stop {
                decided.push((key, decision));
            }
        }
        let stopping = self.with_outbox(|outbox| {
            let mut changed = outbox.carry_verdicts(&me);
            for (key, decision) in &decided {
                changed |= outbox.judge(&me, key, *decision);
            }
            (outbox.stopping(), changed)
        })?;
        if let Some(record) = &record {
            self.forget_shutdown(record)?;
        }
        Ok(stopping)
    }

    /// 표지 없이 끈 마스터가 다른 머신에 맡겨 두고 기다리던 회차를 멈춰야 하는 것으로 적는다. 그 사이에 결과가 온
    /// 것은 그대로 쓴다. 자기에게 맡긴 것은 맡은 쪽으로서 정한다.
    fn stop_what_was_awaited(&self, me: &str, record: &ShutdownRecord) -> Result<(), Refusal> {
        if record.resume || record.expected.is_empty() {
            return Ok(());
        }
        let awaited =
            |key: &str, on: &str| on != me && record.expected.get(key).is_some_and(|was| was == on);
        self.with_inbox(|inbox| ((), inbox.must_stop(StopCause::Restarted, awaited)))
    }

    /// 멈추라고 한 workflow의 프로세스와 쥔 자원의 정리까지 확인했다. 새로 시작한다는 판정을 올린다. 기다리던
    /// 판정이 없으면 아무 일도 하지 않는다.
    pub fn run_stopped(&self, key: &str) -> Result<(), Refusal> {
        let me = self.device_id()?;
        let own = self.with_outbox(|outbox| {
            let verdict = outbox.verdicts.get(key);
            (verdict.is_some_and(|one| one.master == me), false)
        })?;
        if !own {
            let master = self.with_outbox(|outbox| {
                let master = outbox.verdicts.get(key).map(|one| one.master.clone());
                (master, outbox.stopped(&me, key))
            })?;
            // 벗은 네트워크의 것인데 통지 기간도 지났으면 알릴 곳이 없다.
            if let Some(master) = master
                && !self.departed_from(&master)
                && self
                    .read_membership()?
                    .is_none_or(|own| own.master != master)
            {
                self.with_outbox(|outbox| ((), outbox.drop_verdict(key)))?;
            }
            self.mind_departure();
            return Ok(());
        }
        // 마스터가 자기 자신에게 맡긴 것은 당겨 갈 상위가 없다. 두 파일 사이에 꺼지면 다시 반영하는데 같은 일이다.
        self.with_inbox(|inbox| {
            let judged = Judged {
                key: key.to_string(),
                decision: Decision::Restart,
            };
            inbox.add_own(&me, VERDICT_KIND, json!(judged));
            ((), true)
        })?;
        self.with_outbox(|outbox| ((), outbox.drop_verdict(key)))
    }

    /// 멈추라고 한 workflow가 결과를 모르는 채 남았거나 그 기록을 해석하지 못해 멈췄다고 확인할 수 없다. 판정을 올리지 않고 지운다. 마스터는
    /// 그 실행을 조회해 확인할 수 없는 실행으로 다룬다.
    pub fn run_unknown(&self, key: &str) -> Result<(), Refusal> {
        self.with_outbox(|outbox| ((), outbox.drop_verdict(key)))?;
        self.mind_departure();
        Ok(())
    }

    /// 상위가 바뀌었다. 확인을 받지 못한 판정을 새 상위가 가져가게 다시 담는다.
    pub(crate) fn carry_verdicts_again(&self) {
        let carried = self
            .device_id()
            .and_then(|me| self.with_outbox(|outbox| ((), outbox.carry_verdicts(&me))));
        if let Err(refusal) = carried {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the verdicts are carried again when this Tasty starts again",
                refusal.message
            );
        }
    }

    /// 벗은 `master`의 네트워크에 더 알리지 않는다. 그 마스터에게 올리려던 판정을 지운다.
    pub(crate) fn forget_verdicts(&self, master: &str) {
        if let Err(refusal) = self.with_outbox(|outbox| ((), outbox.forget_verdicts(master))) {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the verdicts for the network this Tasty left stay",
                refusal.message
            );
        }
    }
}
