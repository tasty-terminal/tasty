//! 전하지 못한 해제. 해제를 넘기다 다음 노드에 닿지 못한 쪽이 그 해제를 데이터 폴더에 적어 두고, 닿을
//! 때까지 주기적으로 다시 보낸다. 다음 노드가 전했다고 답하거나 자기 기록으로 적어 두었다고 답하면 기록을
//! 지운다.
//!
//! 해제는 남은 길(`route`)과 함께 `network.release`로 넘긴다. 받은 노드는 길이 비었으면 자기에게 온
//! 해제로 받고, 아니면 길의 첫 노드에 나머지를 넘긴다. 이렇게 넘겨받은 해제는 받은 노드가 지금 소속이 있든
//! 없든 넘긴다. 기록의 모양은 `tasty_network_nodes::release`에 있다.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_network_nodes::{Graph, RELEASE_METHOD, ReleaseRequest, Undelivered, UndeliveredList};
use tasty_utils::local_path::LocalPathExt as _;

use crate::channels::CallError;
use crate::membership::describe;
use crate::relay::reason_of;
use crate::service::Inner;
use crate::store::{GRAPH_FILE, UNDELIVERED_FILE, load_kept, save_kept};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 다음 노드로 가는 프로필 기록이 없어 넘기지 못한 해제의 까닭.
pub(crate) const NO_ROUTE: &str = "no_route";

/// 전하지 못한 해제를 다시 보내는 간격.
const RETRY_INTERVAL: Duration = Duration::from_secs(30);
/// 넘겨받은 해제를 다음 노드에 넘기고 답을 기다리는 시간.
const PASS_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) struct Releases {
    /// 기록 파일을 읽고 고쳐 쓰는 동안 쥔다.
    file: Mutex<()>,
    /// 다시 보내는 스레드가 돌고 있다.
    running: Mutex<bool>,
    /// 간격을 기다리지 않고 지금 다시 보낸다.
    now: AtomicBool,
    retry_ms: AtomicU64,
}

impl Default for Releases {
    fn default() -> Self {
        Self {
            file: Mutex::new(()),
            running: Mutex::new(false),
            now: AtomicBool::new(false),
            retry_ms: AtomicU64::new(u64::try_from(RETRY_INTERVAL.as_millis()).unwrap_or(u64::MAX)),
        }
    }
}

/// 해제를 다음 노드에 넘긴 결과.
#[derive(Debug)]
pub(crate) enum Passed {
    /// 다음 노드가 답했다. 그 답이다.
    Answered(Value),
    /// 다음 노드에 닿지 못해 이 노드가 적어 두었다. 닿지 못한 까닭이다.
    Kept(String),
    /// 닿지 못했는데 적어 두지도 못했다.
    Lost(String),
    /// 다음 노드로 가는 프로필 기록이 이 노드에 없다. 다시 보낼 길이 없어 적어 두지 않는다.
    NoRoute(String),
}

impl NetworkNodes {
    /// 기록을 읽어 고친다. `change`의 둘째 값이 `true`일 때만 저장한다.
    pub(crate) fn with_undelivered<R>(
        &self,
        change: impl FnOnce(&mut UndeliveredList) -> (R, bool),
    ) -> Result<R, Refusal> {
        let path = self.dir()?.join_local(UNDELIVERED_FILE);
        let unusable = |reason, error: std::io::Error| {
            Refusal::new(reason, format!("{}: {error}", path.display()))
        };
        let _held = lock_io(&self.inner.releases.file);
        let mut list: UndeliveredList =
            load_kept(&path).map_err(|error| unusable("undelivered_unreadable", error))?;
        let (result, changed) = change(&mut list);
        if changed {
            save_kept(&path, &list).map_err(|error| unusable("undelivered_unsaved", error))?;
        }
        Ok(result)
    }

    /// 소속을 벗으면서 하위에 보내려고 적어 둔 해제를 정리한다. 소속이 그대로 있으면(`member`) 버리고,
    /// 소속을 지웠으면 다시 보낼 기록으로 옮긴다. 소속 파일의 잠금을 쥔 채로 부른다.
    pub(crate) fn settle_staged(&self, member: bool) {
        let settled = self.with_undelivered(|list| {
            let changed = if member {
                list.drop_staged()
            } else {
                list.commit_staged()
            };
            ((), changed)
        });
        if let Err(refusal) = settled {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the releases of this node's leave are settled when this Tasty starts again",
                refusal.message
            );
        }
    }

    /// 그 마스터의 네트워크에서 이 노드가 해제를 전하지 못한 대상.
    pub(crate) fn undelivered_targets(&self, master: &str) -> Vec<String> {
        self.with_undelivered(|list| (list.targets(master), false))
            .unwrap_or_else(|refusal| {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
                Vec::new()
            })
    }

    /// 같은 마스터가 그 노드를 `config_id`로 다시 편입했다. 그 노드의 앞 소속을 끝내려던 기록을 지운다.
    pub(crate) fn applied_again(&self, master: &str, target: &str, config_id: &str) {
        let forgot = self.with_undelivered(|list| {
            let changed = list.applied_again(master, target, config_id);
            (changed, changed)
        });
        match forgot {
            Ok(true) => {
                tracing::info!(%target, "the node was applied again; its undelivered release is dropped")
            }
            Ok(false) => {}
            Err(refusal) => tracing::warn!(reason = refusal.reason, "{}", refusal.message),
        }
    }

    /// 해제를 `route`(다음 노드부터 대상까지)의 첫 노드에 남은 길과 함께 보낸다.
    fn send_release(
        &self,
        master: &str,
        config_id: &str,
        route: &[String],
        timeout: Duration,
    ) -> Result<Value, CallError> {
        let Some((next, rest)) = route.split_first() else {
            return Err(CallError::NotSent("the release names no node".into()));
        };
        let params = json!(ReleaseRequest {
            master: master.to_string(),
            config_id: config_id.to_string(),
            route: rest.to_vec(),
        });
        self.call_node(next, RELEASE_METHOD, params, timeout)
    }

    /// 해제를 `route`(다음 노드부터 대상까지)로 넘긴다. 다음 노드에 닿지 못했으면 이 노드의 데이터 폴더에
    /// 적어 두고 다시 보내는 스레드를 띄운다. 다음 노드가 답했으면 그 해제를 보내려고 적어 둔 기록을
    /// 지운다. 다음 노드로 가는 프로필 기록이 없으면 다시 보낼 길이 없으므로 기록을 지우고 남기지 않는다.
    pub(crate) fn pass_release(
        &self,
        master: &str,
        config_id: &str,
        route: &[String],
        timeout: Duration,
    ) -> Passed {
        let sent = self.send_release(master, config_id, route, timeout);
        let record = Undelivered::new(master, config_id, route);
        let failure = match sent {
            Ok(answer) => {
                self.settle_release(record.as_ref());
                return Passed::Answered(answer);
            }
            Err(CallError::Remote(error)) if !retried(&error) => {
                // 다음 노드가 받고 거절했다. 다시 보내도 같은 답이다.
                self.settle_release(record.as_ref());
                return Passed::Answered(json!({
                    "released": false,
                    "reason": reason_of(&error).unwrap_or("refused"),
                    "detail": error["message"],
                }));
            }
            Err(error @ CallError::NoProfile) => {
                let why = describe(&error);
                if let Some(record) = &record {
                    tracing::warn!(target = %record.target, %why, "a release has no way to its next node; it is dropped");
                }
                self.settle_release(record.as_ref());
                return Passed::NoRoute(why);
            }
            Err(error) => describe(&error),
        };
        let Some(record) = record else {
            return Passed::Lost(failure);
        };
        let target = record.target.clone();
        let kept = self.with_undelivered(|list| ((), list.add(record)));
        match kept {
            Ok(()) => {
                tracing::warn!(%target, why = %failure, "a release did not reach the next node; it is kept and sent again");
                self.start_release_retries(false);
                Passed::Kept(failure)
            }
            Err(refusal) => {
                tracing::warn!(%target, reason = refusal.reason, "{}; the release is lost", refusal.message);
                Passed::Lost(format!("{failure}; {}", refusal.message))
            }
        }
    }

    /// 그 해제를 보내려고 적어 둔 기록이 있으면 지운다.
    fn settle_release(&self, record: Option<&Undelivered>) {
        let Some(record) = record else {
            return;
        };
        if let Err(refusal) = self.with_undelivered(|list| {
            let changed = list.settle(record);
            ((), changed)
        }) {
            tracing::warn!(reason = refusal.reason, "{}", refusal.message);
        }
    }

    /// 남은 길이 있는 해제를 받았다. 다음 노드에 넘기고 그 답을 싣거나, 닿지 못해 적어 두었다고 답한다.
    /// 이 노드에 지금 소속이 있든 없든 넘긴다. 적어 두지도 못했으면 오류로 답해 보낸 쪽이 자기 기록을
    /// 지우지 않게 한다. 다음 노드로 가는 프로필 기록이 없으면 대상이 해제하지 않았다고(`no_route`)
    /// 답해 보낸 쪽도 기록을 지우게 한다.
    pub(crate) fn pass_on_release(&self, request: &ReleaseRequest) -> Result<Value, Value> {
        let passed = self.pass_release(
            &request.master,
            &request.config_id,
            &request.route,
            PASS_TIMEOUT,
        );
        match passed {
            Passed::Answered(answer) => Ok(json!({ "passed": "delivered", "answer": answer })),
            Passed::Kept(why) => Ok(json!({
                "passed": "kept",
                "at": self.device_id().ok(),
                "detail": why,
            })),
            Passed::Lost(why) => Err(Refusal::new("undelivered_unsaved", why).error()),
            Passed::NoRoute(why) => Ok(json!({
                "passed": "delivered",
                "answer": { "released": false, "reason": NO_ROUTE, "detail": why },
            })),
        }
    }

    /// 다시 보내는 스레드를 띄운다. `now`면 간격을 기다리지 않고 곧 한 번 보낸다.
    pub(crate) fn start_release_retries(&self, now: bool) {
        if now {
            self.inner.releases.now.store(true, Ordering::SeqCst);
        }
        let mut running = lock_io(&self.inner.releases.running);
        if *running {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("network-release".into())
            .spawn(move || retry_loop(&inner));
        match spawned {
            Ok(_) => *running = true,
            Err(error) => tracing::warn!(%error, "the release retry thread did not start"),
        }
    }

    /// 그 노드가 옛 소속(`config_id`)으로 답하는 것을 봤다. 그 소속을 끝내려는 기록이 있으면 지금 다시
    /// 보낸다.
    pub(crate) fn saw_old_membership(&self, device_id: &str, config_id: &str) {
        // 기록이 있는 동안에는 다시 보내는 스레드가 돈다. 돌지 않으면 파일을 읽지 않는다.
        if !*lock_io(&self.inner.releases.running) {
            return;
        }
        let kept = self.with_undelivered(|list| {
            let kept = list
                .records
                .iter()
                .any(|record| record.target == device_id && record.config_id == config_id);
            (kept, false)
        });
        if matches!(kept, Ok(true)) {
            self.start_release_retries(true);
        }
    }

    /// 기록마다 해제를 한 번 다시 보낸다. 남은 기록이 없으면 스레드를 끝내게 `false`를 돌려준다.
    fn retry_releases(&self) -> bool {
        let records = match self.with_undelivered(|list| (list.records.clone(), false)) {
            Ok(records) => records,
            Err(refusal) => {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
                return true;
            }
        };
        for record in &records {
            let sent = self.send_release(
                &record.master,
                &record.config_id,
                &record.route,
                PASS_TIMEOUT,
            );
            let settled = match &sent {
                Ok(_) => true,
                Err(CallError::Remote(error)) => !retried(error),
                // 다음 노드로 가는 프로필 기록이 없어졌다. 다시 보낼 길이 없다.
                Err(CallError::NoProfile) => true,
                Err(_) => false,
            };
            if !settled {
                continue;
            }
            if matches!(sent, Err(CallError::NoProfile)) {
                tracing::warn!(target = %record.target, "an undelivered release has no way to its next node any more; it is dropped");
            } else {
                tracing::info!(target = %record.target, answer = ?sent, "an undelivered release was passed on");
            }
            if let Err(refusal) = self.with_undelivered(|list| ((), list.settle(record))) {
                tracing::warn!(reason = refusal.reason, "{}", refusal.message);
            }
        }
        let mut running = lock_io(&self.inner.releases.running);
        let left = self
            .with_undelivered(|list| (list.records.len(), false))
            .unwrap_or(1);
        if left == 0 {
            *running = false;
        }
        left != 0
    }

    /// 시작할 때 부른다. 저장된 그래프에 내려보내는 중이던 해제가 남아 있으면(내려보내기 전에 꺼졌다) 이
    /// 노드의 기록으로 옮기고, 기록이 있으면 다시 보내는 스레드를 띄운다.
    pub(crate) fn recover_releases(&self, graph: Option<&Graph>) {
        if let Some(graph) = graph.filter(|graph| !graph.releasing.is_empty()) {
            let moved = self.with_undelivered(|list| {
                for record in &graph.releasing {
                    list.add(record.clone());
                }
                ((), true)
            });
            match (moved, self.dir()) {
                (Ok(()), Ok(dir)) => {
                    let mut cleared = graph.clone();
                    cleared.releasing.clear();
                    if let Err(error) = self.keep_graph(&dir, GRAPH_FILE, &cleared) {
                        tracing::warn!(%error, "the releases left from the last run stay on the graph");
                    }
                }
                (Err(refusal), _) | (_, Err(refusal)) => {
                    tracing::warn!(reason = refusal.reason, "{}", refusal.message);
                }
            }
        }
        let kept = self.with_undelivered(|list| (!list.records.is_empty(), false));
        if matches!(kept, Ok(true)) {
            self.start_release_retries(true);
        }
    }

    /// 다시 보내는 간격을 바꾼다.
    #[cfg(test)]
    pub(crate) fn set_release_retry(&self, interval: Duration) {
        let ms = u64::try_from(interval.as_millis()).unwrap_or(u64::MAX);
        self.inner.releases.retry_ms.store(ms, Ordering::SeqCst);
    }

    /// 이 노드가 가진 전하지 못한 해제의 기록.
    #[cfg(test)]
    pub(crate) fn undelivered(&self) -> Vec<Undelivered> {
        self.with_undelivered(|list| (list.records.clone(), false))
            .expect("undelivered")
    }
}

/// 받은 쪽의 저장 장애로 난 거절인가. 다시 보내면 달라질 수 있어 기록을 남긴다.
fn retried(error: &Value) -> bool {
    matches!(
        reason_of(error),
        Some(
            "membership_unreadable"
                | "membership_unsaved"
                | "undelivered_unsaved"
                | "undelivered_unreadable"
        )
    )
}

/// 넘긴 해제의 답에서 끝 결과를 읽는다: 대상이 해제했는지(`released`), 길 위의 노드가 적어 두었는지
/// (`kept`), 그 밖에는 대상이 해제하지 않은 까닭이다.
pub(crate) fn outcome_of(answer: &Value) -> (&'static str, Value) {
    match answer["passed"].as_str() {
        Some("kept") => (
            "kept",
            json!({ "at": answer["at"], "why": answer["detail"] }),
        ),
        Some("delivered") => outcome_of(&answer["answer"]),
        _ if answer["released"] == true => ("released", Value::Null),
        _ => ("not_released", answer["reason"].clone()),
    }
}

/// 간격마다 기록을 다시 보낸다. 서비스가 사라졌거나 멈췄거나 남은 기록이 없으면 끝난다.
fn retry_loop(inner: &Weak<Inner>) {
    const STEP: Duration = Duration::from_millis(50);
    loop {
        let started = Instant::now();
        loop {
            let Some(service) = crate::poll::alive(inner) else {
                return;
            };
            let now = service.inner.releases.now.swap(false, Ordering::SeqCst);
            let wait =
                Duration::from_millis(service.inner.releases.retry_ms.load(Ordering::SeqCst));
            drop(service);
            let left = (started + wait).saturating_duration_since(Instant::now());
            if now || left.is_zero() {
                break;
            }
            tasty_utils::time::sleep(left.min(STEP));
        }
        let Some(service) = crate::poll::alive(inner) else {
            return;
        };
        if !service.retry_releases() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_result_of_a_passed_release_is_read_through_the_nodes_that_passed_it() {
        let released = json!({"released": true, "below": []});
        assert_eq!(outcome_of(&released).0, "released");
        let through =
            json!({"passed": "delivered", "answer": {"passed": "delivered", "answer": released}});
        assert_eq!(outcome_of(&through).0, "released");
        let kept = json!({"passed": "delivered", "answer": {"passed": "kept", "at": "h2", "detail": "down"}});
        assert_eq!(
            outcome_of(&kept),
            ("kept", json!({"at": "h2", "why": "down"}))
        );
        let other = json!({"released": false, "reason": "other_config"});
        assert_eq!(outcome_of(&other), ("not_released", json!("other_config")));
    }
}
