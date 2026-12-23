//! 시험이 함께 쓰는 응답과 그래프.

use crate::graph::{ConfigRecord, Graph, Outcome};
use crate::update::{reconfigured, set_applied};
use crate::wire::{
    ConfigureResponse, LinkReport, LinkResult, NodeInfo, ROLE_HUB, ROLE_LEAF, ROLE_MASTER,
};

pub(crate) fn config(config_id: &str) -> ConfigRecord {
    ConfigRecord {
        config_id: config_id.into(),
        configured_at_ms: 1,
        max_depth: 5,
        exclude: Vec::new(),
        timeout_ms: 10_000,
        max_response_bytes: 1024 * 1024,
        outcome: Outcome::Completed,
    }
}

pub(crate) fn info(id: &str, role: &str) -> NodeInfo {
    NodeInfo {
        device_id: id.into(),
        role: role.into(),
        version: Some("0.1.0".into()),
        labels: Some(vec![format!("label.{id}")]),
        stop: None,
    }
}

pub(crate) fn master() -> NodeInfo {
    info("m", ROLE_MASTER)
}

pub(crate) fn hub(id: &str, links: Vec<LinkReport>) -> LinkReport {
    LinkReport {
        machine: id.into(),
        result: LinkResult::Reached,
        to: Some(id.into()),
        detail: None,
        response: Some(ConfigureResponse {
            node: info(id, ROLE_HUB),
            too_large: false,
            links_unread: false,
            links,
        }),
    }
}

pub(crate) fn leaf(id: &str) -> LinkReport {
    let mut link = hub(id, Vec::new());
    if let Some(response) = link.response.as_mut() {
        response.node.role = ROLE_LEAF.into();
    }
    link
}

pub(crate) fn failed(id: &str, result: LinkResult) -> LinkReport {
    LinkReport {
        machine: id.into(),
        result,
        to: Some(id.into()),
        detail: Some("why".into()),
        response: None,
    }
}

/// `links`로 구성하고 "연결됨" 노드 모두에 `config_id`를 적용한 그래프.
pub(crate) fn established(prev: Option<&Graph>, config_id: &str, links: &[LinkReport]) -> Graph {
    let mut graph = reconfigured(prev, config(config_id), &master(), links, 5);
    for step in crate::plan::applies(&graph.clone(), config_id) {
        set_applied(&mut graph, &step.device_id, config_id);
    }
    graph
}

pub(crate) fn state(graph: &Graph, id: &str) -> crate::NodeState {
    graph
        .node(id)
        .unwrap_or_else(|| panic!("no node {id}"))
        .state
}

/// `id`가 이미 지나온 노드라 멈춘 답을 받은 연결선.
pub(crate) fn visited(id: &str, role: &str) -> LinkReport {
    LinkReport {
        machine: id.into(),
        result: LinkResult::AlreadyVisited,
        to: Some(id.into()),
        detail: None,
        response: Some(ConfigureResponse {
            node: NodeInfo {
                device_id: id.into(),
                role: role.into(),
                version: None,
                labels: None,
                stop: Some(crate::Stop::AlreadyVisited),
            },
            too_large: false,
            links_unread: false,
            links: Vec::new(),
        }),
    }
}
