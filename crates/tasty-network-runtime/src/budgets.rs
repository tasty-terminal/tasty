//! 네트워크 창에서 읽는 인스턴스별 예산. 채널을 기다리는 동안에는 사본의 잠금을 놓는다.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::json;
use tasty_agent::budget::{Amount, Budget};
use tasty_network_nodes::NodeState;
use tasty_settings::NetworkRole;

use crate::placement::OFFER_WAIT;
use crate::service::lock;
use crate::store::now_ms;
use crate::{NetworkNodes, Refusal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetReading {
    pub at_ms: u64,
    pub budget: Budget,
    pub used: Amount,
    pub direct: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BudgetStatus {
    Reading,
    Read,
    Failed { reason: String, at_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetSeen {
    pub device_id: String,
    pub status: BudgetStatus,
    /// 갱신 중이거나 실패했을 때도 마지막 성공값과 그 시각을 유지한다.
    pub last: Option<BudgetReading>,
}

#[derive(Default)]
pub(crate) struct Readings {
    round: u64,
    rows: BTreeMap<String, (u64, BudgetSeen)>,
}

impl Readings {
    fn finish(&mut self, id: &str, round: u64, result: Result<BudgetReading, String>) {
        let Some((started, row)) = self.rows.get_mut(id) else {
            return;
        };
        if *started != round || row.status != BudgetStatus::Reading {
            return;
        }
        row.status = match result {
            Ok(reading) => {
                row.last = Some(reading);
                BudgetStatus::Read
            }
            Err(reason) => BudgetStatus::Failed {
                reason,
                at_ms: now_ms(),
            },
        };
    }
}

impl NetworkNodes {
    pub fn budgets(&self) -> Vec<BudgetSeen> {
        lock(&self.inner.budgets)
            .rows
            .values()
            .map(|(_, row)| row.clone())
            .collect()
    }

    /// 마스터 자신과 연결된 기기를 한 번씩 조회한다. 응답은 기기마다 따로 게시한다.
    pub fn refresh_budgets(&self) -> Result<(), Refusal> {
        if self.settings().role != NetworkRole::Master {
            return Err(Refusal::new(
                "not_master",
                "only a master can read network budgets",
            ));
        }
        let mut ids = BTreeSet::from([self.seen_device_id()?]);
        if let Some(graph) = self.shown_graph()? {
            ids.extend(
                graph
                    .nodes
                    .iter()
                    .filter(|n| n.state == NodeState::Connected)
                    .filter_map(|n| n.device_id.clone()),
            );
        }
        let lost = lock(&self.inner.unreached).clone();
        let (round, requests) = {
            let mut book = lock(&self.inner.budgets);
            book.round = book.round.wrapping_add(1);
            let round = book.round;
            book.rows.retain(|id, _| ids.contains(id));
            let mut requests = Vec::new();
            for id in ids {
                if book
                    .rows
                    .get(&id)
                    .is_some_and(|(_, row)| row.status == BudgetStatus::Reading)
                {
                    continue;
                }
                let last = book.rows.get(&id).and_then(|(_, row)| row.last);
                let status = if let Some(loss) = lost.get(&id) {
                    BudgetStatus::Failed {
                        reason: loss.reason.clone(),
                        at_ms: now_ms(),
                    }
                } else {
                    requests.push(id.clone());
                    BudgetStatus::Reading
                };
                book.rows.insert(
                    id.clone(),
                    (
                        round,
                        BudgetSeen {
                            device_id: id,
                            status,
                            last,
                        },
                    ),
                );
            }
            (round, requests)
        };
        for id in requests {
            let service = self.clone();
            let target = id.clone();
            let spawned = std::thread::Builder::new()
                .name("network-budget".into())
                .spawn(move || {
                    let result = service.read_budget(&target);
                    lock(&service.inner.budgets).finish(&target, round, result);
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "the network budget thread did not start");
                lock(&self.inner.budgets).finish(&id, round, Err(error.to_string()));
            }
        }
        Ok(())
    }

    fn read_budget(&self, id: &str) -> Result<BudgetReading, String> {
        #[derive(Deserialize)]
        struct Instance {
            budget: Budget,
            used: Amount,
            direct: Amount,
        }
        let response = self
            .ask(id, "agent.budget_list", json!({}), None, OFFER_WAIT)
            .map_err(|error| error.to_string())?;
        let data: Instance = serde_json::from_value(response).map_err(|error| error.to_string())?;
        Ok(BudgetReading {
            at_ms: now_ms(),
            budget: data.budget,
            used: data.used,
            direct: data.direct,
        })
    }
}

#[cfg(test)]
#[test]
fn a_late_budget_cannot_finish_a_new_read_after_a_device_returns() {
    let mut book = Readings::default();
    book.rows.insert(
        "a".into(),
        (
            2,
            BudgetSeen {
                device_id: "a".into(),
                status: BudgetStatus::Reading,
                last: None,
            },
        ),
    );
    book.finish("a", 1, Err("late".into()));
    assert_eq!(book.rows["a"].1.status, BudgetStatus::Reading);
}
