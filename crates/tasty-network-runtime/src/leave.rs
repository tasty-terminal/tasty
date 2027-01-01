//! 소속 벗기. 그 머신에서 명령으로 벗을 때와 자기 마스터를 거부 목록에 넣었을 때다. 벗은 뒤 이탈 통지
//! 기간 동안에는 벗은 네트워크의 마스터와 까닭을 기억해, 그 네트워크의 주기 통신에 까닭과 멈춤 확인을 답하고 옛
//! 상위에는 끝난 결과도 싣는다.
//! 기간은 맡은 workflow를 모두 멈추고 아래에 해제를 전파하고 아래 노드도 멈춘 때부터 센다.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::upward::{Departure, Notice};
use tasty_network_nodes::{Membership, StoppedRun, Undelivered};

use crate::poll::Pull;
use crate::service::lock;
use crate::store::{load_membership, remove_membership};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 이 머신이 마지막으로 벗은 소속. 다시 시작하면 까닭은 남지 않고, 알릴 멈춤 확인이 남았을 때만 다시 만든다.
#[derive(Debug, Clone)]
pub(crate) struct Departed {
    /// 벗은 네트워크의 마스터.
    master: String,
    /// 벗을 때의 상위. 끝난 결과를 이 노드에만 싣는다. 다시 시작했으면 없다.
    parent: Option<String>,
    cause: Option<Departure>,
    /// 아래에 해제를 전파하는 중이다.
    propagating: bool,
    /// 이때까지 그 네트워크의 주기 통신에 답한다. 멈추는 일이나 전파가 남아 있으면 없다.
    until: Option<Instant>,
    /// 아래에 해제를 전파하다 전하지 못한 노드. 아래 허브가 알린 것도 든다.
    undelivered: Vec<String>,
    /// 아래 노드가 알린 멈춤 확인.
    stopped: BTreeSet<StoppedRun>,
}

impl Departed {
    fn from(master: &str, cause: Option<Departure>) -> Self {
        Self {
            master: master.to_string(),
            parent: None,
            cause,
            propagating: false,
            until: None,
            undelivered: Vec::new(),
            stopped: BTreeSet::new(),
        }
    }
}

impl NetworkNodes {
    /// 이 머신이 그 마스터를 거부하는가.
    pub(crate) fn rejects(&self, master: &str) -> bool {
        self.settings().reject_masters.iter().any(|id| id == master)
    }

    /// 이 머신이 스스로 소속을 벗는다. 소속을 지우고, 허브면 흐름상 하위마다 해제를 전파한다. 답은
    /// 벗었는지와 하위마다의 전파 결과다. 파일을 고치고 하위를 기다리므로 주 스레드에서 부르지 않는다.
    pub fn leave(&self) -> Result<Value, Refusal> {
        self.depart(Departure::Left, |_| true)
    }

    /// 자기 마스터를 거부 목록에 넣었으면 소속을 벗는다. 주 스레드에서 부르므로 사본만 보고, 벗는 일은
    /// 따로 띄운 스레드가 한다.
    pub(crate) fn leave_rejected_master_later(&self) {
        let rejected = self
            .seen(|view| view.membership.clone())
            .ok()
            .flatten()
            .is_some_and(|own| self.rejects(&own.master));
        if !rejected {
            return;
        }
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("network-leave".into())
            .spawn(move || service.leave_rejected_master());
        if let Err(error) = spawned {
            tracing::warn!(%error, "the leave thread did not start; the membership of the rejected master stays");
        }
    }

    /// 자기 마스터를 거부 목록에 넣었으면 소속을 벗는다. 네트워크 스레드에서 부른다.
    pub(crate) fn leave_rejected_master(&self) {
        match self.depart(Departure::Rejected, |own| self.rejects(&own.master)) {
            Ok(answer) if answer["left"] == true => {
                tracing::info!(master = %answer["master"], "left the network of a master this Tasty rejects");
            }
            Ok(_) => {}
            Err(refusal) => tracing::warn!(
                reason = refusal.reason,
                "{}; the membership of the rejected master stays",
                refusal.message
            ),
        }
    }

    fn depart(
        &self,
        cause: Departure,
        leaving: impl Fn(&Membership) -> bool,
    ) -> Result<Value, Refusal> {
        let path = self.membership_path()?;
        let unusable = |reason, error: std::io::Error| {
            Refusal::new(reason, format!("{}: {error}", path.display()))
        };
        let left = {
            let _held = lock_io(&self.inner.membership_file);
            let current =
                load_membership(&path).map_err(|error| unusable("membership_unreadable", error))?;
            let Some(current) = current.filter(|own| leaving(own)) else {
                return Ok(json!({ "left": false, "reason": "no_membership" }));
            };
            self.drop_membership(&path, &current, cause)?;
            current
        };
        #[cfg(test)]
        crate::seam::reach(self, "membership_dropped");
        let below = self.departed(&left);
        Ok(json!({ "left": true, "master": left.master, "below": below }))
    }

    /// 소속 정보를 지운다. 스스로 벗을 때, 마스터를 거부할 때, 해제를 받았을 때 모두 여기를 지난다. 소속
    /// 파일의 잠금을 쥔 채로 부른다.
    ///
    /// 허브는 지우기 전에 흐름상 하위마다 보낼 해제를 전하지 못한 해제의 파일에 적어 둔다. 지운 뒤에 그것을
    /// 다시 보낼 기록으로 옮기고, 하위가 답한 것부터 지운다(`departed`). 적은 뒤 지우기 전에 꺼졌으면
    /// 소속이 그대로 있으므로 다시 켜질 때 적어 둔 것을 버리고, 지운 뒤에 꺼졌으면 다시 켜질 때 기록으로
    /// 옮겨 보낸다(`settle_staged`). 벗은 까닭도 같은 잠금 안에서 기억해, 같은 때에 온 구성 적용이 저장한
    /// 새 소속과 엇갈리지 않게 한다.
    pub(crate) fn drop_membership(
        &self,
        path: &Path,
        left: &Membership,
        cause: Departure,
    ) -> Result<(), Refusal> {
        let staged: Vec<Undelivered> = left
            .below
            .iter()
            .filter_map(|child| {
                Undelivered::new(
                    &left.master,
                    child.config_id.as_deref()?,
                    std::slice::from_ref(&child.device_id),
                )
            })
            .collect();
        let staging = !staged.is_empty();
        if staging {
            self.with_undelivered(|list| {
                let changed = list.stage(staged);
                ((), changed)
            })?;
        }
        if let Err(error) = remove_membership(path) {
            if staging {
                self.settle_staged(true);
            }
            return Err(Refusal::new(
                "membership_unsaved",
                format!("{}: {error}", path.display()),
            ));
        }
        self.publish(|view| view.membership = Ok(None));
        self.remember_departure(Departed {
            parent: Some(left.parent.clone()),
            propagating: true,
            ..Departed::from(&left.master, Some(cause))
        });
        if staging {
            self.settle_staged(false);
        }
        let below = left.below.iter();
        self.linger(
            &left.master,
            &left.config_id,
            below.map(|child| child.device_id.clone()),
        );
        self.stop_runs_of(&left.master);
        Ok(())
    }

    /// 소속 정보를 지운 뒤, 소속 파일의 잠금을 놓고 하는 일. 흐름상 하위마다 해제를 전파하고, 전파가
    /// 끝나면 하위 채널을 닫는다. 답은 하위마다의 전파 결과다.
    pub(crate) fn departed(&self, left: &Membership) -> Vec<Value> {
        self.refresh_polling();
        let below = self.propagate(left);
        let mut undelivered = Vec::new();
        collect_undelivered(&below, &mut undelivered);
        if let Some(kept) = lock(&self.inner.departure).as_mut()
            && kept.master == left.master
        {
            kept.propagating = false;
            kept.undelivered = undelivered;
        }
        self.mind_departure();
        // 전파하는 사이에 새 구성 적용을 받았으면 그 하위 채널을 닫지 않는다.
        if matches!(self.read_membership(), Ok(None)) {
            self.hold(&[]);
        }
        below
    }

    /// 벗은 소속을 기억한다. 다른 마스터의 네트워크를 벗은 앞의 기억은 버린다.
    fn remember_departure(&self, departed: Departed) {
        let before = lock(&self.inner.departure).replace(departed.clone());
        if let Some(before) = before.filter(|before| before.master != departed.master) {
            self.forget_verdicts(&before.master);
        }
    }

    /// 꺼지기 전에 `master`의 네트워크를 벗었다. 켜진 뒤에 벗은 기억이 이미 있으면 그대로 둔다.
    fn remember_earlier_departure(&self, master: &str) {
        let before = {
            let mut departure = lock(&self.inner.departure);
            if departure.as_ref().is_some_and(|kept| kept.master == master) {
                return;
            }
            departure.replace(Departed::from(master, None))
        };
        if let Some(before) = before {
            self.forget_verdicts(&before.master);
        }
    }

    /// `master`의 네트워크에 다시 들어갔다. 그 소속을 벗은 기억을 지운다. 다른 마스터의 네트워크를 벗은 기억은
    /// 남아 옛 상위에 계속 답한다.
    pub(crate) fn forget_departure(&self, master: &str) {
        let mut departure = lock(&self.inner.departure);
        if departure.as_ref().is_some_and(|kept| kept.master == master) {
            *departure = None;
        }
    }

    /// `master`의 네트워크를 벗은 기억이 있는가.
    pub(crate) fn departed_from(&self, master: &str) -> bool {
        lock(&self.inner.departure)
            .as_ref()
            .is_some_and(|kept| kept.master == master)
    }

    /// 벗은 기억이 남아 있는가.
    pub(crate) fn is_departing(&self) -> bool {
        lock(&self.inner.departure).is_some()
    }

    /// 벗은 네트워크의 아래 노드가 알린 멈춤 확인을 더한다. 그 네트워크를 벗은 기억이 없으면 거짓이다.
    pub(crate) fn add_stopped_below(&self, master: &str, run: &StoppedRun) -> bool {
        let mut departure = lock(&self.inner.departure);
        let Some(kept) = departure.as_mut().filter(|kept| kept.master == master) else {
            return false;
        };
        kept.stopped.insert(run.clone());
        true
    }

    /// 꺼지기 전에 벗은 네트워크의 일을 마저 한다. 소속이 없는데 맡은 것으로 남은 workflow는 소속을 지운 직후
    /// 꺼진 것이고, 남은 판정은 멈추거나 알리다 꺼진 것이다.
    pub(crate) fn resume_leaving(&self) -> Result<(), Refusal> {
        let me = self.device_id()?;
        // 거부한 마스터의 소속은 곧 벗는다([`Self::leave_rejected_master_later`]). 거부한 직후 꺼졌을 수 있다.
        let own = self.read_membership()?.map(|own| own.master);
        let own = own.filter(|master| !self.rejects(master));
        let left = self.with_outbox(|outbox| {
            let verdicts = outbox.verdicts.values().map(|one| &one.master);
            let masters: BTreeSet<String> = outbox
                .entrusted
                .values()
                .chain(verdicts)
                .filter(|master| **master != me && Some(*master) != own.as_ref())
                .cloned()
                .collect();
            let mut changed = false;
            for master in &masters {
                changed |= outbox.leave(&me, master);
            }
            (masters, changed)
        })?;
        for master in left {
            self.remember_earlier_departure(&master);
        }
        self.mind_departure();
        self.refresh_polling();
        Ok(())
    }

    /// 벗은 뒤의 일이 끝났는지 보고, 끝났으면 통지 기간을 세기 시작한다. 기간이 지났으면 기억과 그 마스터에게
    /// 알리려던 것을 지운다. 그 뒤로는 네트워크에 속하지 않은 Tasty와 똑같이 답한다.
    ///
    /// 벗을 때 멈출 것을 옮겨 적지 못했으면 다시 적는다. 적을 때까지는 일이 끝나지 않은 것이다.
    pub(crate) fn mind_departure(&self) {
        let moved = self.move_left_runs();
        if let Err(refusal) = &moved {
            tracing::debug!(
                reason = refusal.reason,
                "{}; the runs of the network this Tasty left are not told to stop yet",
                refusal.message
            );
        }
        let Some(kept) = lock(&self.inner.departure).clone() else {
            return;
        };
        let busy = kept.propagating
            || moved.is_err()
            || self
                .with_outbox(|outbox| (outbox.is_stopping(&kept.master), false))
                .unwrap_or(true)
            || !self.settling_behind(&kept.master).is_empty();
        let over = {
            let mut departure = lock(&self.inner.departure);
            let Some(kept) = departure.as_mut().filter(|now| now.master == kept.master) else {
                return;
            };
            let now = Instant::now();
            if busy {
                kept.until = None;
                return;
            }
            let notice = Duration::from_secs(self.settings().leave_notice_secs);
            let over = now >= *kept.until.get_or_insert(now + notice);
            if over {
                *departure = None;
            }
            over
        };
        if over {
            self.forget_verdicts(&kept.master);
        }
    }

    /// 마스터가 `master`인 네트워크의 주기 통신에 실을 것. 벗은 까닭은 그 마스터를 거부하는 동안에는 "거부함"이고,
    /// 그 밖에는 이탈 통지 기간 동안 기억한 까닭이다. 그 네트워크를 벗은 것이 아니면 아래 노드의 상태만 싣는다.
    /// `own`은 이 노드의 지금 소속이다.
    pub(crate) fn notice_for(
        &self,
        master: &str,
        own: Option<&Membership>,
    ) -> Result<Notice, Refusal> {
        self.mind_departure();
        let kept = lock(&self.inner.departure)
            .clone()
            .filter(|kept| kept.master == master);
        let rejected = self.rejects(master).then_some(Departure::Rejected);
        if kept.is_none() && rejected.is_none() {
            let pulls = self.pulls();
            let told = self.told_in(&pulls);
            // 하위는 소속 정보에서 읽는다. 다시 뜬 허브는 당길 대상을 정하기 전에도 답한다.
            let mut unheard = told.unheard;
            unheard.extend(
                own.into_iter()
                    .flat_map(|own| &own.below)
                    .map(|child| &child.device_id)
                    .filter(|id| pulls.get(*id).is_none_or(Pull::is_unheard))
                    .cloned(),
            );
            let mut unapplied = Vec::new();
            if let Some(own) = own.filter(|own| own.master == master) {
                unapplied = told.unapplied;
                unapplied.extend(crate::rejoin::unapplied_below(own, &pulls));
            }
            return Ok(Notice {
                unapplied,
                settling: told.settling.into_iter().collect(),
                silent: told.silent.into_iter().collect(),
                unheard: unheard.into_iter().collect(),
                ..Notice::default()
            });
        }
        let mut notice = Notice {
            departed: rejected.or(kept.as_ref().and_then(|kept| kept.cause)),
            undelivered: self.undelivered_targets(master),
            ..Notice::default()
        };
        if let Some(kept) = kept {
            let me = self.device_id()?;
            let (stopping, stopped) = self.with_outbox(|outbox| {
                let stopped = outbox.stopped_runs(&me, master);
                ((outbox.is_stopping(master), stopped), false)
            })?;
            notice.left_parent = kept.parent;
            notice.undelivered.extend(kept.undelivered);
            notice.settling = self.settling_behind(master);
            if kept.propagating || stopping || self.has_left_runs(master) {
                notice.settling.push(me);
            }
            notice.stopped = stopped;
            notice.stopped.extend(kept.stopped);
        }
        notice.undelivered.sort();
        notice.undelivered.dedup();
        Ok(notice)
    }
}

/// 전파 결과에서 해제를 전하지 못해 적어 둔 노드를 모은다. 해제를 받은 하위 허브가 자기 아래에 전하지
/// 못한 것도 그 답에 실려 있다.
fn collect_undelivered(below: &[Value], into: &mut Vec<String>) {
    for sent in below {
        if sent["kept"] == true
            && let Some(device_id) = sent["device_id"].as_str()
        {
            into.push(device_id.to_string());
        }
        if let Some(deeper) = sent.pointer("/answer/below").and_then(Value::as_array) {
            collect_undelivered(deeper, into);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_undelivered_nodes_of_the_hubs_below_are_gathered_too() {
        let below = vec![
            json!({"device_id": "a", "delivered": true, "answer": {"released": true, "below": [
                {"device_id": "x", "delivered": false, "kept": true},
                {"device_id": "y", "delivered": true, "answer": {"released": true, "below": []}},
            ]}}),
            json!({"device_id": "b", "delivered": false, "kept": true}),
            // 이 노드를 거쳐 적용된 적이 없어 보낼 해제가 없던 하위는 적어 둔 것이 아니다.
            json!({"device_id": "c", "delivered": false, "detail": "no apply"}),
        ];
        let mut found = Vec::new();
        collect_undelivered(&below, &mut found);
        assert_eq!(found, ["x", "b"]);
    }
}
