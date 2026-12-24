//! 네트워크에서 벗은 노드가 맡았던 workflow를 멈추는 순서. 판정의 뜻과 규칙은 `tasty_network_nodes::verdicts`에 있다.
//!
//! 이 crate를 쓰는 프로그램이 켜질 때 부르는 순서:
//!
//! 1. [`NetworkNodes::resume_stops`]를 부른다. 돌아올 때까지 실행을 시작하지 않는다.
//! 2. 돌려받은 키의 workflow를 취소한다. 취소가 저장된 뒤에 실행을 시작해도 된다.
//! 3. 그 뒤로 네트워크에서 벗으면 맡은 workflow가 멈춰야 하는 것이 된다. [`NetworkNodes::wait_for_runs_to_stop`]을
//!    되풀이해 불러 새로 나온 키를 취소한다.
//! 4. 그 workflow의 프로세스와 쥔 자원의 정리까지 확인한 키마다 [`NetworkNodes::run_stopped`]를 부른다. 결과를
//!    모르는 채 남은 것은 [`NetworkNodes::run_unknown`]을 부른다.

use crate::{NetworkNodes, Refusal};

impl NetworkNodes {
    /// 꺼지기 전에 벗은 네트워크에서 맡았던 workflow 가운데 멈춰야 하는 것의 요청 키를 돌려준다. 앞에 켜졌을 때
    /// 멈추지 못한 것도 든다. 벗지 않은 네트워크의 것은 어떻게 꺼졌든 맡은 것으로 남아 이어진다. 자기 마스터를
    /// 거부하는 설정이면 소속 정보가 남아 있어도 벗은 것이다. 그래서 설정을 옮긴 뒤에 부른다. 오류면 정하지 못한
    /// 것이 남았으니 다시 부른다.
    pub fn resume_stops(&self) -> Result<Vec<String>, Refusal> {
        let idle = self.with_outbox(|outbox| {
            let idle = outbox.entrusted.is_empty() && outbox.verdicts.is_empty();
            (idle, false)
        })?;
        // 멈출 것이 없으면 기기 키를 읽지 못하는 머신도 바로 끝난다.
        if idle {
            return Ok(Vec::new());
        }
        self.resume_leaving()?;
        let me = self.device_id()?;
        self.with_outbox(|outbox| {
            let changed = outbox.carry_verdicts(&me);
            (outbox.stopping(), changed)
        })
    }

    /// 멈추라고 한 workflow의 프로세스와 쥔 자원의 정리까지 확인했다. 새로 시작한다는 판정을 올린다. 기다리던
    /// 판정이 없으면 아무 일도 하지 않는다.
    pub fn run_stopped(&self, key: &str) -> Result<(), Refusal> {
        let me = self.device_id()?;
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
        Ok(())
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
