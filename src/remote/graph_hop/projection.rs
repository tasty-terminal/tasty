//! Expand the same local tree for the CLI and the visual graph.
use super::{local, mirrors};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tasty_ipc::graph_hop::{Address, Gap, NodeKey, Piece};

pub(crate) fn expand(tree: &Value, holders: &HashMap<u32, u32>, full: bool) -> (Value, bool) {
    let Some(rows) = tree["nodes"].as_array() else {
        return (tree.clone(), false);
    };
    let origins: HashMap<&str, u64> = rows
        .iter()
        .filter_map(|n| Some((n.get("id")?.as_str()?, n.get("origin")?.as_u64()?)))
        .collect();
    let mut combined = Piece::default();
    let mut ids = HashMap::new();
    let mut gaps = Vec::new();
    let mut pending = false;
    for row in rows {
        let Some(sid) = row["id"].as_u64().and_then(|v| u32::try_from(v).ok()) else {
            continue;
        };
        ids.insert(local(sid), sid);
        let down = mirrors::read(sid, full);
        let up = row["parent"]
            .as_str()
            .and_then(|k| origins.get(k))
            .map(|origin| {
                (
                    local(sid),
                    mirrors::read_parent(sid, *origin, holders.get(&sid).copied(), full),
                )
            });
        for ((address, result), upward) in down
            .into_iter()
            .map(|v| (v, false))
            .chain(up.map(|v| (v, true)))
        {
            ids.insert(address, sid);
            match result {
                Ok(p) => {
                    combined.nodes.extend(p.nodes);
                    combined.frontiers.extend(p.frontiers);
                    combined.aliases.extend(p.aliases);
                }
                Err(gap) => {
                    pending |= gap == Gap::Pending;
                    gaps.push(json!({"at":sid,"reason":gap,"upward":upward}));
                }
            }
        }
    }
    if combined.nodes.is_empty() && gaps.is_empty() && combined.frontiers.is_empty() {
        return (tree.clone(), false);
    }
    for _ in 0..super::MAX_HOPS {
        let previous = ids.len();
        for alias in &combined.aliases {
            if let Some(id) = ids.get(&alias.mirror).copied() {
                ids.entry(alias.original.clone()).or_insert(id);
            }
        }
        if previous == ids.len() {
            break;
        }
    }
    fn wire_id(key: &NodeKey, ids: &HashMap<Address, u32>) -> Value {
        match key {
            NodeKey::Surface(a) => ids.get(a).map_or_else(
                || json!(format!("{}/{}", a.instance, a.surface)),
                |n| json!(n),
            ),
            NodeKey::External { instance, key } => json!(format!("{instance}/{key}")),
        }
    }
    for f in &combined.frontiers {
        gaps.push(json!({"at":wire_id(&NodeKey::Surface(f.at.clone()),&ids),"reason":f.gap,"profile":f.profile,"upward":f.upward}));
    }
    let mut output = tree.clone();
    let out = output["nodes"].as_array_mut().expect("validated nodes");
    let mut positions: HashMap<_, _> = out
        .iter()
        .enumerate()
        .map(|(i, n)| (n["id"].clone(), i))
        .collect();
    for n in mirrors::canonical_nodes(combined) {
        let id = wire_id(&n.id, &ids);
        let parent = n.parent.as_ref().map(|k| wire_id(k, &ids));
        let mut remote = json!({"id":id,"kind":if matches!(n.id,NodeKey::Surface(_)){"surface"}else{"external"},"nickname":n.nickname,"role":n.role,"cwd":n.cwd,"state":n.state,"evidence":n.evidence,"confidence":n.confidence,"last_report_at":n.last_report_at});
        if let NodeKey::Surface(a) = n.id {
            remote["machine"] = json!(a.instance);
            remote["remote_surface_id"] = json!(a.surface);
        }
        if let Some(i) = positions.get(&id) {
            let existing = &mut out[*i];
            for (k, v) in remote.as_object().expect("node object") {
                if !v.is_null()
                    && (existing[k].is_null()
                        || matches!(
                            k.as_str(),
                            "state" | "evidence" | "confidence" | "last_report_at"
                        ))
                {
                    existing[k] = v.clone();
                }
            }
            if parent.is_some()
                && (existing["parent"].is_null()
                    || existing["parent"]
                        .as_str()
                        .is_some_and(|p| origins.contains_key(p)))
            {
                existing["parent"] = json!(parent);
            }
        } else {
            remote["parent"] = json!(parent);
            positions.insert(id, out.len());
            out.push(remote);
        }
    }
    let parents: HashSet<_> = out
        .iter()
        .filter_map(|n| n["parent"].as_str().map(str::to_owned))
        .collect();
    out.retain(|n| n["kind"] != "remote" || n["id"].as_str().is_some_and(|s| parents.contains(s)));
    output["gaps"] = json!(gaps);
    (output, pending)
}
