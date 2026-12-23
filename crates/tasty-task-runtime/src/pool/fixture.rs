//! 다른 모듈의 시험이 풀을 정의하고 배정을 들여다보는 도우미.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_agent::pool::{PoolElement, def_path};
use tasty_agent::task::contract::TaskContract;

use super::{ElementState, Owner, PoolManager, TerminalOwner};
use crate::script_exec::ScriptStop;

/// 끝난 task 의 요소 정리를 기다리는 상한.
const CLEANUP_WAIT: Duration = Duration::from_secs(10);

/// `dir` 에 정의 `def` 를 쓰고 관리자가 그 폴더를 읽게 한다.
pub(crate) fn define(pools: &PoolManager, dir: &Path, def: Value) {
    let name = def["name"].as_str().expect("a pool name").to_string();
    std::fs::write(def_path(dir, &name), def.to_string()).expect("a pool definition");
    pools.set_dir(dir.to_path_buf());
}

/// 요소 `count` 개짜리 풀을 정의한다. 요소의 id 는 `e1`…, 값은 `/<이름>/<id>` 다.
pub(crate) fn define_slots(pools: &PoolManager, dir: &Path, name: &str, count: u32) {
    let elements: Vec<Value> = (1..=count)
        .map(|n| serde_json::json!({"id": format!("e{n}"), "value": format!("/{name}/e{n}")}))
        .collect();
    define(
        pools,
        dir,
        serde_json::json!({"name": name, "elements": elements}),
    );
}

/// 풀의 요소를 쥔 task 의 id. task 가 아닌 주인은 `other` 로 적는다.
pub(crate) fn holders(pools: &PoolManager, name: &str) -> Vec<String> {
    let views = pools.list(Some(name)).expect("a pool list");
    let Some(view) = views.into_iter().next() else {
        return Vec::new();
    };
    view.elements
        .into_iter()
        .filter(|m| m.state != ElementState::Free)
        .map(|m| {
            m.owner
                .as_ref()
                .and_then(|o| o.get("task_id"))
                .and_then(Value::as_str)
                .unwrap_or("other")
                .to_string()
        })
        .collect()
}

/// 끝난 task 의 요소 정리가 끝나기를 기다린 뒤 [`holders`] 를 읽는다. 정리는 저장소에서 handle 을 지운 뒤에 요소를
/// 돌려주므로 handle 이 없어진 직후에는 요소가 아직 `Releasing` 이고 주인이 없어 `other` 로 보인다. 요소가 비었어도
/// 정리의 표지가 내려가기 전에는 그 task 의 요소를 한 번 더 돌려줄 수 있어 표지도 함께 본다.
pub(crate) fn holders_after_cleanup(
    pools: &PoolManager,
    name: &str,
    workspace_id: u32,
    task_id: &str,
) -> Vec<String> {
    let mut seen = String::new();
    let cleaned = tasty_utils::test_wait::holds_by_every(
        Instant::now() + CLEANUP_WAIT,
        Duration::from_millis(1),
        |_| {
            let clearing = pools.is_clearing(workspace_id, task_id);
            let views = pools.list(Some(name)).expect("a pool list");
            let states: Vec<(String, ElementState)> = views
                .into_iter()
                .flat_map(|view| view.elements)
                .map(|element| (element.id, element.state))
                .collect();
            let releasing = states
                .iter()
                .any(|(_, state)| *state == ElementState::Releasing);
            seen = format!("clearing {task_id}: {clearing}, elements: {states:?}");
            !clearing && !releasing
        },
    );
    assert!(
        cleaned,
        "the cleanup of pool '{name}' did not end within {CLEANUP_WAIT:?}: {seen}"
    );
    holders(pools, name)
}

/// surface `id` 의 터미널 주인.
pub(crate) fn surface(id: u32) -> Owner {
    Owner::Terminal(TerminalOwner {
        surface_id: Some(id),
        ..Default::default()
    })
}

/// 터미널(surface `id`)이 요소 하나를 받아 본다.
pub(crate) fn outsider_takes(pools: &PoolManager, name: &str, id: u32) -> Option<PoolElement> {
    pools
        .acquire(
            name,
            &surface(id),
            None,
            None,
            None,
            &Arc::new(ScriptStop::new()),
        )
        .ok()
}

/// task 를 주인으로 요소 하나를 받는다. 입력 필드의 이름은 풀 이름과 같게 둔다. 러너가 실행 전에 받은
/// 상태를 만든다.
pub(crate) fn task_takes(
    pools: &PoolManager,
    name: &str,
    workspace_id: u32,
    task_id: &str,
) -> PoolElement {
    let owner = Owner::task(workspace_id, task_id, name);
    pools
        .acquire(name, &owner, None, None, None, &Arc::new(ScriptStop::new()))
        .expect("a free element for the task")
}

/// 계약이 입력 필드 `field` 로 풀 `pool` 의 요소 하나를 받게 한다. 계약이 없으면 만든다. 저장할 task 는
/// 처음부터 이 계약으로 만든다(계약이 있는 task 와 없는 task 는 저장 자리가 다르다).
pub(crate) fn wants(contract: &mut Option<TaskContract>, field: &str, pool: &str) {
    let mut doc = contract
        .take()
        .map(|c| serde_json::to_value(c).expect("a contract"))
        .unwrap_or_else(|| serde_json::json!({"contract_version": 2}));
    if doc.get("input_schema").is_none() {
        doc["input_schema"] = serde_json::json!({"type": "object", "fields": {}});
    }
    doc["input_schema"]["fields"][field] = serde_json::json!({"type": "pool_element"});
    doc["bindings"][field] = serde_json::json!({"take": pool});
    *contract = Some(serde_json::from_value(doc).expect("a contract with an element"));
}

/// 계약이 앞 task `from` 이 `slot` 에서 넘기는 요소를 입력 필드 `field` 로 받게 한다.
pub(crate) fn receives(contract: &mut Option<TaskContract>, field: &str, from: &str, slot: &str) {
    wants(contract, field, "unused");
    let mut doc = serde_json::to_value(contract.take()).expect("a contract");
    doc["bindings"][field] =
        serde_json::json!({"from_task": from, "read": "element", "pointer": format!("/{slot}")});
    *contract = Some(serde_json::from_value(doc).expect("a receiving contract"));
}
