//! 런타임이 게시한 현재 그래프와 마지막 시도, 장부를 창에서 읽을 값으로 바꾼다.

use serde::Deserialize;
use serde_json::Value;
use tasty_network_nodes::{Edge, Node, NodeState, wire::LinkResult as Wire};
use tasty_network_runtime::{BudgetReading, BudgetSeen, BudgetStatus, Refusal};
use tasty_settings::NetworkRole as Role;
use tasty_ui_widgets::network::*;

use crate::adapters::ui::surface::workflow_graph::model::format_clock_dated;

#[derive(PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub role: NetworkRole,
    pub read: NetworkRead,
    pub graph: NetworkGraph,
    pub reach: ReachMap,
    pub attempt: Option<FailedAttempt>,
    pub running: Option<String>,
    pub budgets: BudgetMap,
}

impl Snapshot {
    pub fn empty(role: Role) -> Self {
        Self {
            role: convert_role(role),
            read: NetworkRead::Ready,
            graph: NetworkGraph::default(),
            reach: ReachMap::new(),
            attempt: None,
            running: None,
            budgets: BudgetMap::new(),
        }
    }

    pub fn load(
        &mut self,
        current: Result<Value, Refusal>,
        failed: Value,
        run: Value,
        rows: Vec<BudgetSeen>,
    ) {
        let current = match current {
            Ok(value) => value,
            Err(e) => {
                self.read = if e.reason == "state_loading" {
                    NetworkRead::Loading
                } else {
                    NetworkRead::Error(e.message)
                };
                return;
            }
        };
        let now = crate::clock::now().as_millisecond().unsigned_abs();
        let stamp = |ms| format_clock_dated(ms, now);
        self.running = run["config_id"]
            .as_str()
            .filter(|_| run["state"] == "running")
            .map(str::to_owned);
        self.attempt = attempt_of(&current, &failed, &run, stamp);
        match graph_of(current, stamp) {
            Ok((graph, reach)) => {
                self.graph = graph;
                self.reach = reach;
            }
            Err(error) => {
                self.read = NetworkRead::Error(error.to_string());
                return;
            }
        }
        self.budgets = rows.into_iter().map(|row| budget(row, stamp)).collect();
        let copy = super::ui::copy();
        for node in &self.graph.nodes {
            if node.state != NodeConfigState::Connected
                && let Some(id) = &node.id
            {
                self.budgets.insert(
                    id.clone(),
                    BudgetRead::Failed {
                        reason: copy.result(node.state).into(),
                        previous: None,
                    },
                );
            }
        }
    }
}

fn convert_role(role: Role) -> NetworkRole {
    match role {
        Role::Master => NetworkRole::Master,
        Role::Hub => NetworkRole::Hub,
        Role::Leaf => NetworkRole::Leaf,
    }
}

fn state(s: NodeState) -> NodeConfigState {
    match s {
        NodeState::Connected => NodeConfigState::Connected,
        NodeState::NoFlow => NodeConfigState::NoFlow,
        NodeState::OtherNetwork => NodeConfigState::OtherNetwork,
        NodeState::Rejected => NodeConfigState::Rejected,
        NodeState::Left => NodeConfigState::Left,
        NodeState::NoMembership => NodeConfigState::NoMembership,
        NodeState::Excluded => NodeConfigState::Excluded,
        NodeState::OldVersion => NodeConfigState::OldVersion,
        NodeState::OtherMaster => NodeConfigState::OtherMaster,
        NodeState::TooLarge => NodeConfigState::TooLarge,
        NodeState::NoResponse => NodeConfigState::NoResponse,
        NodeState::Unreachable => NodeConfigState::Unreachable,
        NodeState::UnreachableUnidentified => NodeConfigState::UnreachableUnidentified,
    }
}
fn link(r: Wire) -> LinkResult {
    match r {
        Wire::Reached => LinkResult::Reached,
        Wire::AlreadyVisited => LinkResult::AlreadyVisited,
        Wire::Unreachable => LinkResult::Failed(NodeConfigState::Unreachable),
        Wire::NoResponse => LinkResult::Failed(NodeConfigState::NoResponse),
        Wire::OldVersion => LinkResult::Failed(NodeConfigState::OldVersion),
        Wire::Excluded => LinkResult::Failed(NodeConfigState::Excluded),
        Wire::OtherMaster => LinkResult::Failed(NodeConfigState::OtherMaster),
        Wire::TooLarge => LinkResult::Failed(NodeConfigState::TooLarge),
        Wire::OtherNetwork => LinkResult::Failed(NodeConfigState::OtherNetwork),
        Wire::Rejected => LinkResult::Failed(NodeConfigState::Rejected),
    }
}

#[derive(Deserialize)]
struct Shown {
    nodes: Vec<ShownNode>,
    links: Vec<Edge>,
}
#[derive(Deserialize)]
struct ShownNode {
    #[serde(flatten)]
    node: Node,
    reach: Option<Value>,
}

fn graph_of(
    value: Value,
    stamp: impl Fn(u64) -> String,
) -> serde_json::Result<(NetworkGraph, ReachMap)> {
    let config = &value["config"];
    let mut graph = NetworkGraph {
        config_id: config["config_id"].as_str().map(str::to_owned),
        at: config["configured_at_ms"].as_u64().map(&stamp),
        ..Default::default()
    };
    let shown: Shown = serde_json::from_value(value)?;
    let mut reach = ReachMap::new();
    for ShownNode { node, reach: r } in shown.nodes {
        if let (Some(id), Some(r)) = (&node.device_id, r)
            && let Some(reachable) = r["reachable"].as_bool()
        {
            reach.insert(
                id.clone(),
                Some(Reach {
                    reachable,
                    last: r["last_pulled_at_ms"].as_u64().map(&stamp),
                    since: r["failing_since_ms"].as_u64().map(&stamp),
                    reason: r["reason"].as_str().map(str::to_owned),
                    behind: r["behind"].as_str().map(str::to_owned),
                }),
            );
        }
        graph.nodes.push(NetworkNode {
            id: node.device_id,
            role: node.role.as_deref().and_then(Role::parse).map(convert_role),
            depth: node.depth,
            parent: node.parent,
            version: node.version,
            labels: node.labels,
            state: state(node.state),
            names: node
                .names
                .into_iter()
                .map(|n| NodeName {
                    hub: n.hub,
                    machine: n.machine,
                })
                .collect(),
        });
    }
    graph.links = shown
        .links
        .into_iter()
        .map(|e| NetworkLink {
            from: e.from,
            to: e.to,
            machine: e.machine,
            result: link(e.result),
            detail: e.detail,
        })
        .collect();
    Ok((graph, reach))
}

fn attempt_of(
    current: &Value,
    failed: &Value,
    run: &Value,
    stamp: impl Fn(u64) -> String,
) -> Option<FailedAttempt> {
    let saved = &failed["config"];
    // nodes는 master.rs의 summary·not_run에서는 개수이고 labels.rs의 refresh_labels에서는 배열이다.
    let (id, reason) = if run["state"] == "failed" && !run["nodes"].is_array() {
        (run["config_id"].as_str()?, run["reason"].as_str()?)
    } else {
        let at = saved["configured_at_ms"].as_u64()?;
        if current["config"]["configured_at_ms"]
            .as_u64()
            .is_some_and(|t| t >= at)
        {
            return None;
        }
        (
            saved["config_id"].as_str()?,
            saved["outcome"]["reason"].as_str()?,
        )
    };
    let graph = if saved["config_id"] == id {
        graph_of(failed.clone(), stamp).ok().map(|(graph, _)| graph)
    } else {
        None
    };
    Some(FailedAttempt {
        id: id.into(),
        reason: reason.into(),
        at: graph
            .as_ref()
            .and_then(|g| g.at.clone())
            .unwrap_or_default(),
        graph,
    })
}

fn budget(row: BudgetSeen, stamp: impl Fn(u64) -> String) -> (String, BudgetRead) {
    let previous = row.last.map(
        |BudgetReading {
             at_ms,
             budget,
             used,
             direct,
         }| BudgetValues {
            at: stamp(at_ms),
            cpu: Axis {
                budget: budget.cpu_millis.map(u64::from),
                used: used.cpu_millis.into(),
                direct: direct.cpu_millis.into(),
            },
            memory: Axis {
                budget: budget.memory_mib.map(u64::from),
                used: used.memory_mib.into(),
                direct: direct.memory_mib.into(),
            },
        },
    );
    let read = match row.status {
        BudgetStatus::Reading => BudgetRead::Loading(previous),
        BudgetStatus::Read => previous.map_or(BudgetRead::Loading(None), BudgetRead::Ready),
        BudgetStatus::Failed { reason, .. } => BudgetRead::Failed { reason, previous },
    };
    (row.device_id, read)
}

#[cfg(test)]
#[path = "tests/data_tests.rs"]
mod tests;
