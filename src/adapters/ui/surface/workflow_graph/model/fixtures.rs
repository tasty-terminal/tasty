//! 시험용 그래프.

use super::{RunnerBadgeData, WorkflowData, WorkflowStatus, build_graph};
use crate::runtime::workflow_query::TaskDefs;
use crate::runtime::workflow_query::fixtures::{cards, edge, run, slot};
use tasty_workflow_runtime::view::EdgeKind;

/// job 하나 안에서 앞 노드에서 뒤 노드로 이어지는 사슬 그래프.
pub(crate) fn chain(id: &str, nodes: &[(&str, WorkflowStatus)]) -> WorkflowData {
    let slots = nodes.iter().map(|(id, _)| slot(id, None)).collect();
    let mut chain = run(id, vec![("the-job", slots)]);
    chain.edges = nodes
        .windows(2)
        .map(|pair| edge(pair[0].0, pair[1].0, EdgeKind::DependsOn))
        .collect();
    let mut graph = build_graph(&chain, &cards(Vec::new()), &TaskDefs::new());
    for (node, (_, status)) in graph.nodes.iter_mut().zip(nodes) {
        node.status = *status;
    }
    WorkflowData {
        workflows: Vec::new(),
        current: Some(graph),
        runner: RunnerBadgeData::default(),
        target_missing: false,
    }
}
