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
    let mut reached = HashMap::new();
    let eligible = super::lost::eligible(
        &tree["base"],
        rows.iter().map(|r| (&r["id"], &r["parent"])),
        full,
    );
    combined.frontiers = super::state().lost.frontiers(&eligible);
    let mut ids = HashMap::new();
    let mut profiles = HashMap::new();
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
                    None,
                    mirrors::read_parent(sid, *origin, holders.get(&sid).copied(), full),
                )
            });
        for ((address, profile, result), upward) in down
            .into_iter()
            .map(|v| (v, false))
            .chain(up.map(|v| (v, true)))
        {
            if address.instance != tasty_ipc::instance::instance_id()
                && let Some(profile) = &profile
            {
                profiles
                    .entry(address.instance.clone())
                    .or_insert_with(|| profile.clone());
            }
            ids.insert(address, sid);
            match result.and_then(|p| {
                if combined.frontiers.len() + p.frontiers.len() > tasty_ipc::graph_hop::MAX_NODES {
                    return Err(Gap::Limit);
                }
                super::routing::merge_piece(&mut reached, &mut combined.aliases, p)
            }) {
                Ok(frontiers) => combined.frontiers.extend(frontiers),
                Err(gap) => {
                    pending |= gap == Gap::Pending;
                    gaps.push(json!({"at":sid,"reason":gap,"upward":upward,"profile":profile}));
                }
            }
        }
    }
    combined.nodes = reached.into_values().collect();
    if combined.nodes.is_empty() && gaps.is_empty() && combined.frontiers.is_empty() {
        return (tree.clone(), false);
    }
    resolve_aliases(&combined.aliases, &mut profiles, &mut ids);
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
        let mut remote = json!({"id":id,"index":n.index,"kind":if matches!(n.id,NodeKey::Surface(_)){"surface"}else{"external"},"nickname":n.nickname,"role":n.role,"cwd":n.cwd,"state":n.state,"evidence":n.evidence,"confidence":n.confidence,"last_report_at":n.last_report_at});
        if let NodeKey::Surface(a) = n.id {
            remote["attach_profile"] = json!(profiles.get(&a.instance));
            remote["workspace"] = json!(n.workspace);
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
    cut_cycles(out, &mut gaps);
    output["gaps"] = json!(gaps);
    (output, pending)
}

fn resolve_aliases(
    aliases: &[tasty_ipc::graph_hop::Alias],
    profiles: &mut HashMap<String, String>,
    ids: &mut HashMap<Address, u32>,
) {
    for alias in aliases {
        if let Some(profile) = &alias.profile {
            profiles
                .entry(alias.original.instance.clone())
                .or_insert_with(|| profile.clone());
        }
    }
    for _ in 0..super::MAX_HOPS {
        let previous = ids.len();
        for alias in aliases {
            if let Some(id) = ids.get(&alias.mirror).copied() {
                ids.entry(alias.original.clone()).or_insert(id);
            }
        }
        if previous == ids.len() {
            break;
        }
    }
}

/// Each node has at most one parent. A join with an already completed path is harmless.
fn cut_cycles(rows: &mut [Value], gaps: &mut Vec<Value>) {
    let positions: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, n)| (n["id"].clone(), i))
        .collect();
    let mut seen = vec![None; rows.len()];
    for start in 0..rows.len() {
        let mut at = start;
        while seen[at].is_none() {
            seen[at] = Some(start);
            let Some(&next) = positions.get(&rows[at]["parent"]) else {
                break;
            };
            if seen[next] == Some(start) {
                gaps.push(json!({"at":rows[at]["id"],"reason":"cycle","upward":true,"target":rows[next]["id"]}));
                rows[at]["parent"] = Value::Null;
                break;
            }
            at = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cycle_is_cut_once_and_a_joined_branch_keeps_its_parent() {
        let mut nodes = vec![
            json!({"id":"a/1","parent":"b/1"}),
            json!({"id":"b/1","parent":"a/1"}),
            json!({"id":"a/2","parent":"a/1"}),
        ];
        let mut gaps = Vec::new();
        cut_cycles(&mut nodes, &mut gaps);
        assert_eq!(
            gaps,
            vec![json!({"at":"b/1","reason":"cycle","upward":true,"target":"a/1"})]
        );
        assert!(nodes[1]["parent"].is_null());
        assert_eq!(nodes[2]["parent"], "a/1");
    }
}
