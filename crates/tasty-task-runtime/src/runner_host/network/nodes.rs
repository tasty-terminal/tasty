//! 마스터가 네트워크의 머신에 맡기는 갈래. 맡긴 곳은 기기 ID 와 요청 키로 가리킨다. 후보와 순서는
//! 네트워크 노드([`tasty_network_nodes::WorkflowNodes`])가 정한다.

use std::sync::Arc;

use serde_json::Value;
use tasty_ipc::host_call::HostIpcInjector;
use tasty_machines::Usage;

use super::machine::{self, Reach};
use super::{Choice, Placed, Target, hand_over};
use crate::runner_host::RunnerContext;

/// 네트워크의 머신에 workflow 를 맡기는 길.
pub(super) type Nodes = Arc<dyn tasty_network_nodes::WorkflowNodes>;

/// 맡은 머신에서 그 실행을 가리키는 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Run {
    /// 직접 맡긴 실행. 그 머신의 workflow id(`w:<실행 id>`)와 실행 id 다.
    Listed { workflow: String, run_id: String },
    /// 네트워크의 머신에 맡긴 실행. 그 머신의 기기 ID 와 제출의 멱등 키다.
    Keyed { device_id: String, key: String },
}

impl Placed {
    /// 맡긴 머신의 이름과, 네트워크의 머신이면 기기 ID.
    pub(super) fn site(&self) -> (&str, Option<&str>) {
        let device = match &self.run {
            Run::Listed { .. } => None,
            Run::Keyed { device_id, .. } => Some(device_id.as_str()),
        };
        (&self.machine, device)
    }
}

impl Target {
    /// 네트워크의 머신이 이 키의 제출을 접수했다.
    pub(super) fn accepted_by(&self, device_id: &str) -> Placed {
        Placed {
            machine: self.machine.clone(),
            run: Run::Keyed {
                device_id: device_id.to_string(),
                key: self.key.clone(),
            },
            runner_on: self.runner_on.clone(),
        }
    }
}

/// 머신이 모두 가져야 하는 라벨.
pub(super) fn labels(params: &Value) -> Vec<&str> {
    params
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// 요청한 예산과, 예산 말고 맡을 머신에 있어야 하는 것.
pub(super) fn demands(params: &Value) -> Result<(Usage, machine::Needs), String> {
    let demand = match params.get("resources") {
        None | Some(Value::Null) => Usage::default(),
        Some(resources) => {
            let amount = tasty_agent::budget::units::parse_request(resources)?;
            Usage {
                cpu_millis: amount.cpu_millis,
                memory_mib: amount.memory_mib,
            }
        }
    };
    let needs = machine::Needs {
        limits: match params.get("resources") {
            None | Some(Value::Null) => Default::default(),
            Some(resources) => tasty_agent::budget::units::parse_limits(resources)?,
        },
        pools: params
            .get("pools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pool| pool.as_str().map(str::to_string))
            .collect(),
    };
    Ok((demand, needs))
}

/// 같은 머신에서만 쓸 수 있는 요소를 받은 입력. 그런 task 는 이 머신에서 돈다.
pub(super) fn bound_here(params: &Value) -> Option<&str> {
    params
        .get("elements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|field| params["input"][*field]["same_machine"] == true)
}

/// 마스터가 네트워크의 머신 가운데 골라 맡긴다. 맡기는 것은 task 하나짜리 workflow 다.
pub(super) fn place_on_nodes(
    nodes: &Nodes,
    key: &str,
    params: &Value,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    let (demand, needs) = demands(params)?;
    let needs = tasty_network_nodes::Needs {
        tasks: vec![tasty_network_nodes::TaskNeeds {
            labels: labels(params).into_iter().map(str::to_string).collect(),
            cpu_millis: demand.cpu_millis,
            memory_mib: demand.memory_mib,
            limits: needs.limits,
            pools: needs.pools,
        }],
    };
    let choice = nodes.choose(&needs, bound_here(params).is_some())?;
    let ready: Vec<_> = choice
        .ready
        .iter()
        .map(|one| {
            let node = machine::Node {
                nodes: nodes.clone(),
                device_id: one.device_id.clone(),
            };
            (one.name.as_str(), Reach::Node(node))
        })
        .collect();
    hand_over(ready.into_iter(), choice.notes, key, params, announce)
}

impl RunnerContext {
    /// 맡기는 스레드가 머신에 닿는 길.
    pub(super) fn ways(&self) -> (Option<HostIpcInjector>, Option<Nodes>) {
        (self.host_ipc.get().cloned(), self.network.get().cloned())
    }
}
