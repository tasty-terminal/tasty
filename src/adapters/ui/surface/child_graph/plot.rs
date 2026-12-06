//! Convert the terminal tree to stable card and edge identities.
use crate::i18n::t;
use crate::runtime::child_graph::{ChildGraph, NodeId};
use std::collections::HashMap;
use tasty_ui_widgets::GraphNodeKind;
use tasty_ui_widgets::{ChildGraphCard as Card, ChildGraphLink as Link, ChildGraphPlot as Plot};
fn identity(node: &NodeId) -> String {
    match node {
        NodeId::Local(sid) => format!("surface:{sid}"),
        NodeId::External(key) => format!("external:{key}"),
        NodeId::RemoteFrontier { key, .. } => format!("frontier:{key}"),
    }
}

pub(super) fn snapshot(tree: ChildGraph, catalog: &super::catalog::Catalog, full: bool) -> Plot {
    let key = identity(&tree.base);
    let root = match tree.base {
        NodeId::Local(id) => Some(id),
        _ => None,
    };
    let mut rows = Vec::with_capacity(tree.nodes.len());
    let mut holders = HashMap::new();
    let raw = |id: &NodeId| match id {
        NodeId::Local(sid) => serde_json::json!(sid),
        NodeId::External(k) | NodeId::RemoteFrontier { key: k, .. } => serde_json::json!(k),
    };
    let base_id = raw(&tree.base);
    for n in tree.nodes {
        let mut row = serde_json::json!({"id":raw(&n.id),"parent":n.parent.as_ref().map(raw)});
        match n.id {
            NodeId::Local(sid) => {
                let Some(terminal) = catalog.terminals.get(&sid) else {
                    continue;
                };
                let (v, last) = terminal.evidence;
                if let Some(holder) = terminal.holder {
                    holders.insert(sid, holder);
                }
                row["kind"] = "surface".into();
                row["state"] = v.state.as_str().into();
                row["evidence"] = v.evidence.as_str().into();
                row["confidence"] = v.confidence.as_str().into();
                row["last_report_at"] = serde_json::json!(last);
                if let Some(e) = n.entry {
                    row["nickname"] = serde_json::json!(e.nickname);
                    row["cwd"] = serde_json::json!(e.cwd);
                    row["role"] = serde_json::json!(e.role);
                }
            }
            NodeId::External(_) => row["kind"] = "external".into(),
            NodeId::RemoteFrontier { origin, .. } => {
                row["kind"] = "remote".into();
                row["origin"] = origin.into();
            }
        }
        rows.push(row);
    }
    let (tree, _) = crate::remote::graph_hop::projection::expand(
        &serde_json::json!({"base":base_id,"nodes":rows}),
        &holders,
        full,
    );
    let rows = tree["nodes"].as_array().expect("graph rows");
    let positions: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, n)| (n["id"].clone(), i))
        .collect();
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(parent) = positions.get(&row["parent"]) {
            edges.push(Link {
                parent: *parent,
                child: i,
                gap: row["kind"] == "remote" || rows[*parent]["kind"] == "remote",
            });
        }
        let surface = row["id"].as_u64().and_then(|v| u32::try_from(v).ok());
        let kind = match row["kind"].as_str() {
            Some("external") => GraphNodeKind::External,
            Some("remote") => GraphNodeKind::Gap,
            _ => GraphNodeKind::Regular,
        };
        let id = row["id"].to_string();
        let name = row["nickname"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if let Some(id) = row["remote_surface_id"].as_u64() {
                    return format!("#{id}");
                }
                row["id"]
                    .as_str()
                    .map_or_else(|| format!("#{id}"), str::to_owned)
            });
        let state = row["state"]
            .as_str()
            .unwrap_or(if kind == GraphNodeKind::Gap {
                "unverified"
            } else {
                "unknown"
            })
            .to_owned();
        let label = match kind {
            GraphNodeKind::External => t("child_graph.card.external").into(),
            GraphNodeKind::Gap => t("child_graph.card.not_attached").into(),
            _ => t(&format!("child_graph.state.{state}")).to_owned(),
        };
        nodes.push(Card {
            base_label: t("child_graph.base_badge").into(),
            base: surface.is_some() && surface == root,
            remote_id: row["remote_surface_id"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok()),
            profile: row["attach_profile"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| surface.and_then(|sid| catalog.terminals.get(&sid)?.profile.clone())),
            workspace: row["workspace"].as_str().map(str::to_owned).or_else(|| {
                surface
                    .and_then(|sid| catalog.terminals.get(&sid))
                    .map(|term| term.workspace.clone())
            }),
            id,
            surface,
            kind,
            name,
            state,
            label,
            role: row["role"].as_str().map(str::to_owned),
            cwd: row["cwd"].as_str().map(str::to_owned),
            evidence: row["confidence"]
                .as_str()
                .map(|v| t(&format!("child_graph.confidence.{v}")).to_owned())
                .unwrap_or_default(),
            last_report: row["last_report_at"].as_u64(),
        });
    }
    for gap in tree["gaps"].as_array().into_iter().flatten() {
        let Some(&parent) = positions.get(&gap["at"]) else {
            continue;
        };
        let reason = match gap["reason"].as_str() {
            Some("stale" | "malformed") => "unverified",
            Some(s) => s,
            None => "pending",
        };
        let id = format!("gap:{}:{reason}", gap["at"]);
        if nodes.iter().any(|n| n.id == id) {
            continue;
        }
        let index = nodes.len();
        let (parent, child) = if gap["upward"] == true {
            (index, parent)
        } else {
            (parent, index)
        };
        edges.push(Link {
            parent,
            child,
            gap: true,
        });
        let name = t(&format!("child_graph.gap.{reason}")).to_owned();
        nodes.push(Card {
            id,
            surface: None,
            remote_id: None,
            base: false,
            base_label: String::new(),
            kind: GraphNodeKind::Gap,
            name,
            role: None,
            cwd: None,
            state: reason.into(),
            label: t("child_graph.card.not_attached").into(),
            evidence: String::new(),
            last_report: None,
            workspace: None,
            profile: gap["profile"].as_str().map(str::to_owned),
        });
    }
    Plot { key, nodes, edges }
}
