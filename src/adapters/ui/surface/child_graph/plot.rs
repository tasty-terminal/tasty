//! Convert the terminal tree to stable card and edge identities.
use crate::i18n::t;
use crate::runtime::{
    child_graph::{ChildGraph, NodeId},
    engine_read::EngineRead,
};
use std::collections::HashMap;
use tasty_ui_widgets::GraphNodeKind;
use tasty_ui_widgets::child_graph::{Card, Link, Plot};
fn identity(node: &NodeId) -> String {
    match node {
        NodeId::Local(sid) => format!("surface:{sid}"),
        NodeId::External(key) => format!("external:{key}"),
        NodeId::RemoteFrontier { key, .. } => format!("frontier:{key}"),
    }
}

pub(super) fn snapshot(tree: ChildGraph, engine: &EngineRead<'_>) -> Plot {
    let key = identity(&tree.base);
    let indices: HashMap<_, _> = tree
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();
    let mut edges = Vec::new();
    let mut nodes = Vec::new();
    for (i, node) in tree.nodes.into_iter().enumerate() {
        if let Some(parent) = node.parent.and_then(|p| indices.get(&p).copied()) {
            edges.push(Link(parent, i));
        }
        let id = identity(&node.id);
        let (surface, kind, fallback) = match node.id {
            NodeId::Local(sid) => (Some(sid), GraphNodeKind::Regular, format!("#{sid}")),
            NodeId::External(key) => (None, GraphNodeKind::External, key),
            NodeId::RemoteFrontier { key, .. } => (None, GraphNodeKind::Gap, key),
        };
        let evidence = surface.map(|sid| engine.child_evidence(sid));
        let entry = node.entry;
        let name = entry
            .as_ref()
            .and_then(|e| e.nickname.clone())
            .unwrap_or(fallback);
        let state = evidence
            .as_ref()
            .map_or("unknown", |(v, _)| v.state.as_str());
        let label = match kind {
            GraphNodeKind::External => t("child_graph.card.external").to_owned(),
            GraphNodeKind::Gap => t("child_graph.card.not_attached").to_owned(),
            _ => t(&format!("child_graph.state.{state}")).to_owned(),
        };
        nodes.push(Card {
            label,
            id,
            surface,
            kind,
            name,
            role: entry.as_ref().and_then(|e| e.role.clone()),
            cwd: entry.and_then(|e| e.cwd),
            state: state.to_owned(),
            evidence: evidence
                .as_ref()
                .map_or("", |(v, _)| v.evidence.as_str())
                .to_owned(),
            last_report: evidence.and_then(|(_, at)| at),
        });
    }
    Plot { key, nodes, edges }
}
