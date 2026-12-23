//! 네트워크의 머신 가운데 골라 맡긴다. 후보와 순서는 네트워크 노드([`tasty_network_nodes::WorkflowNodes`])가
//! 정한다.

use serde_json::Value;
use tasty_network_nodes::{Needs, TaskNeeds};

use super::machine::Node;
use super::{Choice, Target, hand_over};
use crate::runner_host::Network;

/// 이름의 목록인 필드.
fn names(params: &Value, field: &str) -> Vec<String> {
    params[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect()
}

/// 맡길 workflow 가 머신에 요구하는 것. 맡길 내용은 [`tasty_agent::task::placed::submission`] 이 만든다.
pub(super) struct Entrust {
    pub(super) needs: Needs,
    /// 같은 머신에서만 쓸 수 있는 요소를 실행 입력으로 받았다. 그런 workflow 는 이 머신에서 돈다.
    pub(super) only_here: bool,
}

impl Entrust {
    /// 해석된 params 에서 읽는다.
    pub(super) fn read(params: &Value) -> Result<Self, String> {
        let tasks = params["tasks"].as_array().into_iter().flatten();
        Ok(Self {
            needs: Needs {
                tasks: tasks.map(needs).collect::<Result<_, _>>()?,
            },
            only_here: bound_here(params),
        })
    }
}

/// task 하나를 맡을 머신이 갖춰야 하는 것. [`tasty_agent::task::placed::needs`] 가 적은 모양이다.
pub(crate) fn needs(task: &Value) -> Result<TaskNeeds, String> {
    let mut needs = TaskNeeds {
        labels: names(task, "labels"),
        pools: names(task, "pools"),
        session: task["session"].as_str().map(str::to_string),
        now: task["now"] == true,
        ..TaskNeeds::default()
    };
    if let Some(resources) = task.get("resources").filter(|value| !value.is_null()) {
        let amount = tasty_agent::budget::units::parse_request(resources)?;
        needs.cpu_millis = amount.cpu_millis;
        needs.memory_mib = amount.memory_mib;
        needs.limits = tasty_agent::budget::units::parse_limits(resources)?;
    }
    Ok(needs)
}

/// 같은 머신에서만 쓸 수 있는 요소를 받은 입력. 그런 task 는 이 머신에서 돈다.
fn bound_here(params: &Value) -> bool {
    names(params, "elements")
        .iter()
        .any(|field| params["input"][field]["same_machine"] == true)
}

/// 머신을 골라 맡긴다. 맡기는 것은 task 하나나, 같은 머신에서 돌아야 하는 task 들의 workflow 다. `Err` 는 기다려도 풀리지 않는 실패다.
pub(super) fn place(
    key: &str,
    params: &Value,
    network: Option<&Network>,
    announce: &dyn Fn(&Target) -> bool,
) -> Result<Choice, String> {
    let Some(network) = network.filter(|network| network.nodes.is_master()) else {
        return Ok(Choice::Wait(
            "this Tasty is not the master of a network, so it gives no work to a machine".into(),
        ));
    };
    let entrust = Entrust::read(params)?;
    let choice = network.nodes.choose(&entrust.needs, entrust.only_here)?;
    let ready = choice.ready.into_iter().map(|one| {
        let node = Node {
            network: network.clone(),
            device_id: one.device_id,
        };
        (one.name, node)
    });
    hand_over(ready, choice.notes, key, params, announce)
}
