//! 소속 벗기. 그 머신에서 명령으로 벗을 때와 자기 마스터를 거부 목록에 넣었을 때다. 벗은 뒤 이탈 통지
//! 기간 동안에는 벗은 네트워크의 마스터와 까닭만 기억해, 그 네트워크의 주기 통신에 까닭을 답한다.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::upward::{Departure, Notice};
use tasty_network_nodes::{Membership, Undelivered};

use crate::service::lock;
use crate::store::{load_membership, remove_membership};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 이 머신이 마지막으로 벗은 소속. 다시 시작하면 남지 않는다.
#[derive(Debug, Clone)]
pub(crate) struct Departed {
    /// 벗은 네트워크의 마스터.
    master: String,
    cause: Departure,
    /// 이때까지 그 네트워크의 주기 통신에 까닭을 답한다.
    until: Instant,
    /// 아래에 해제를 전파하다 전하지 못한 노드. 아래 허브가 알린 것도 든다.
    undelivered: Vec<String>,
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
        let notice = Duration::from_secs(self.settings().leave_notice_secs);
        *lock(&self.inner.departure) = Some(Departed {
            master: left.master.clone(),
            cause,
            until: Instant::now() + notice,
            undelivered: Vec::new(),
        });
        if staging {
            self.settle_staged(false);
        }
        Ok(())
    }

    /// 소속 정보를 지운 뒤, 소속 파일의 잠금을 놓고 하는 일. 흐름상 하위마다 해제를 전파하고, 전파가
    /// 끝나면 하위 채널을 닫는다. 답은 하위마다의 전파 결과다.
    pub(crate) fn departed(&self, left: &Membership) -> Vec<Value> {
        self.refresh_polling();
        let below = self.propagate(left);
        let mut undelivered = Vec::new();
        collect_undelivered(&below, &mut undelivered);
        if !undelivered.is_empty()
            && let Some(kept) = lock(&self.inner.departure).as_mut()
            && kept.master == left.master
        {
            kept.undelivered = undelivered;
        }
        // 전파하는 사이에 새 구성 적용을 받았으면 그 하위 채널을 닫지 않는다.
        if matches!(self.read_membership(), Ok(None)) {
            self.hold(&[]);
        }
        below
    }

    /// 새 소속을 저장했다. 앞 소속을 벗은 기억을 지운다.
    pub(crate) fn forget_departure(&self) {
        *lock(&self.inner.departure) = None;
    }

    /// 마스터가 `master`인 네트워크의 주기 통신에 실을 벗은 까닭. 그 마스터를 거부하는 동안에는
    /// "거부함"이고, 그 밖에는 이탈 통지 기간 동안 기억한 까닭이다. 없으면 `None`이다.
    pub(crate) fn notice_for(&self, master: &str) -> Option<Notice> {
        let kept = {
            let mut departure = lock(&self.inner.departure);
            if departure
                .as_ref()
                .is_some_and(|kept| Instant::now() >= kept.until)
            {
                // 기간이 지나면 기억을 지우고 네트워크에 속하지 않은 Tasty와 똑같이 답한다.
                *departure = None;
            }
            departure.clone().filter(|kept| kept.master == master)
        };
        let departed = if self.rejects(master) {
            Departure::Rejected
        } else {
            kept.as_ref()?.cause
        };
        let mut undelivered = kept.map(|kept| kept.undelivered).unwrap_or_default();
        undelivered.extend(self.undelivered_targets(master));
        undelivered.sort();
        undelivered.dedup();
        Some(Notice {
            departed,
            undelivered,
        })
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
