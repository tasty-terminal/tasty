use crate::rejection::ATTACH_REJECTED;
use serde_json::Value;
use std::collections::HashMap;

pub fn parse_attach_descriptor(ctrl: &Value) -> anyhow::Result<(String, Vec<Value>, Value)> {
    match ctrl.get("event").and_then(|v| v.as_str()) {
        Some("attached_workspace") => {}
        Some("attach_error") => {
            let reason = ctrl
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            if reason == "already_attached"
                && let Some(id) = ctrl["holder"].as_u64().and_then(|n| u32::try_from(n).ok())
            {
                anyhow::bail!("{ATTACH_REJECTED}{reason} (holder {id})");
            }
            let reason = reason.split_whitespace().next().unwrap_or("unknown");
            anyhow::bail!("{ATTACH_REJECTED}{reason}");
        }
        other => anyhow::bail!("unexpected attach control event: {other:?}"),
    }
    let name = ctrl
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("remote")
        .to_string();
    let surfaces = ctrl
        .get("surfaces")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let tree = ctrl.get("tree").cloned().unwrap_or(Value::Null);
    Ok((name, surfaces, tree))
}

pub fn stable_mirror_id(
    ids: &mut HashMap<u32, u32>,
    remote: u32,
    next: impl FnOnce() -> anyhow::Result<u32>,
) -> anyhow::Result<u32> {
    if remote == 0 {
        return next();
    }
    match ids.entry(remote) {
        std::collections::hash_map::Entry::Occupied(id) => Ok(*id.get()),
        std::collections::hash_map::Entry::Vacant(slot) => Ok(*slot.insert(next()?)),
    }
}

/// Only surviving IDs keep their local identity. Replacing a kind preserves
/// the ID but discards objects belonging to the previous kind.
#[derive(Debug, PartialEq, Eq)]
pub enum Mapping {
    Create,
    Keep(u32),
    Replace(u32),
}

pub fn mapping(local: Option<u32>, old_kind: Option<&str>, new_kind: &str) -> Mapping {
    match local {
        Some(id) if old_kind == Some(new_kind) => Mapping::Keep(id),
        Some(id) => Mapping::Replace(id),
        None => Mapping::Create,
    }
}

/// Validate the whole descriptor before the host retires any resource.
pub fn surface_ids(surfaces: &[Value]) -> anyhow::Result<Vec<u32>> {
    let mut seen = std::collections::HashSet::new();
    surfaces
        .iter()
        .map(|s| {
            let id = s["remote_id"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|id| *id != 0)
                .ok_or_else(|| anyhow::anyhow!("invalid remote surface ID"))?;
            anyhow::ensure!(seen.insert(id), "duplicate remote surface ID {id}");
            Ok(id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn invalid_ids_never_alias_a_live_surface() {
        for value in [json!(null), json!(0), json!(4294967297u64), json!(1)] {
            assert!(surface_ids(&[json!({"remote_id":1}), json!({"remote_id":value})]).is_err());
        }
    }
    #[test]
    fn surviving_ids_are_stable_even_when_their_kind_changes() {
        let mut ids = HashMap::new();
        assert_eq!(stable_mirror_id(&mut ids, 7, || Ok(81)).unwrap(), 81);
        assert_eq!(stable_mirror_id(&mut ids, 7, || panic!()).unwrap(), 81);
        assert_eq!(
            mapping(Some(81), Some("terminal"), "mesh"),
            Mapping::Replace(81)
        );
        assert_eq!(mapping(Some(81), Some("mesh"), "mesh"), Mapping::Keep(81));
        assert_eq!(mapping(None, None, "mesh"), Mapping::Create);
    }
}
