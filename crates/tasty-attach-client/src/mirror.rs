use crate::rejection::{
    ATTACH_REJECTED, ForceDetachedRefusal, OccupiedRefusal, REJECTED_FORCE_DETACHED,
    REJECTED_OCCUPIED,
};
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
            if reason == REJECTED_OCCUPIED {
                return Err(OccupiedRefusal {
                    holder: ctrl["holder"].as_u64().and_then(|n| u32::try_from(n).ok()),
                    server: None,
                }
                .into());
            }
            // 강제 해제는 와이어 사유 전체로 판정한다(CLI·서버 writer와 같다). 문구용으로 첫 단어만 남기기 전에 본다.
            if reason == REJECTED_FORCE_DETACHED {
                return Err(ForceDetachedRefusal.into());
            }
            let reason = reason.split_whitespace().next().unwrap_or("unknown");
            anyhow::bail!("{ATTACH_REJECTED}{reason}");
        }
        // 옛 서버는 연결을 준비하는 동안의 강제 끊기를 첫 Control `force_detached`로 알린다. 지금 서버가
        // 그때 보내는 `attach_error`와 같은 거절로 읽는다.
        Some(tasty_attach_protocol::FORCE_DETACHED_EVENT) => {
            let gone = ctrl.get("reason").and_then(Value::as_str)
                == Some(tasty_attach_protocol::FORCE_DETACH_WORKSPACE_GONE);
            if gone {
                anyhow::bail!("{ATTACH_REJECTED}workspace_not_found");
            }
            return Err(ForceDetachedRefusal.into());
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
    /// 연결을 준비하는 동안의 강제 해제는 강제 해제 거절로 읽는다. 옛 서버는 첫 Control로
    /// `force_detached`를 보내므로 그것도 같은 거절로 읽고, workspace가 사라진 정리는 workspace 없음이다.
    #[test]
    fn a_force_detach_before_the_descriptor_is_read_as_a_force_detached_refusal() {
        use crate::rejection::attach_rejection_reason;
        use crate::rejection::is_force_detached_refusal;
        let reason = |ctrl: Value| {
            let error = parse_attach_descriptor(&ctrl).expect_err("not a descriptor");
            let text = error.to_string();
            let reason = attach_rejection_reason(&text).map(str::to_owned);
            assert_eq!(
                is_force_detached_refusal(&error),
                reason.as_deref() == Some(tasty_attach_protocol::ATTACH_REJECTED_FORCE_DETACHED),
                "{text}"
            );
            reason
        };
        let forced = Some(tasty_attach_protocol::ATTACH_REJECTED_FORCE_DETACHED.to_owned());
        assert_eq!(
            reason(json!({"event":"attach_error","reason":"force_detached","holder":null})),
            forced
        );
        assert_eq!(
            reason(json!({"event":"force_detached","reason":"force_detach_workspace"})),
            forced
        );
        assert_eq!(
            reason(json!({"event":"force_detached","reason":"force_detach"})),
            forced
        );
        assert_eq!(
            reason(json!({"event":"force_detached","reason":"workspace_gone"})),
            Some("workspace_not_found".to_owned())
        );
        assert_eq!(reason(json!({"event":"markdown_changed"})), None);
        // 상대가 보낸 이벤트 이름이 거절 문구를 담아도 강제 해제 거절이 아니다.
        let named = parse_attach_descriptor(
            &json!({"event":"x workspace attach rejected: force_detached"}),
        )
        .expect_err("not a descriptor");
        assert!(!is_force_detached_refusal(&named), "{named}");
        // 와이어 사유 전체가 `force_detached`일 때만 강제 해제다. 첫 단어만 같은 다른 사유는 아니다.
        for other in [
            "force_detached extra",
            "force_detached\tx",
            " force_detached",
        ] {
            let error = parse_attach_descriptor(
                &json!({"event":"attach_error","reason":other,"holder":null}),
            )
            .expect_err("not a descriptor");
            assert!(!is_force_detached_refusal(&error), "{other:?}: {error}");
        }
    }
    /// 점유 거절은 와이어 사유로만 판정한다. 다른 필드나 사유에 같은 문구가 섞여도 점유 거절이 아니다.
    #[test]
    fn an_occupied_refusal_is_read_from_the_reason_only() {
        use crate::rejection::occupied_refusal;
        let read = |ctrl: Value| {
            let error = parse_attach_descriptor(&ctrl).expect_err("not a descriptor");
            (occupied_refusal(&error), error.to_string())
        };
        let (refusal, text) =
            read(json!({"event":"attach_error","reason":"already_attached","holder":7}));
        assert_eq!(refusal.map(|refusal| refusal.holder), Some(Some(7)));
        assert_eq!(
            text,
            "workspace attach rejected: already_attached (holder 7)"
        );
        for holder in [Value::Null, json!("7"), json!(-1)] {
            let (refusal, text) =
                read(json!({"event":"attach_error","reason":"already_attached","holder":holder}));
            assert_eq!(refusal.map(|refusal| refusal.holder), Some(None));
            assert_eq!(text, "workspace attach rejected: already_attached");
        }
        for other in [
            json!({"event":"workspace attach rejected: already_attached (holder 7)"}),
            json!({"event":"attach_error","reason":"busy already_attached","holder":7}),
            json!({"event":"attach_error","reason":"already_attached x","holder":7}),
        ] {
            assert_eq!(read(other.clone()).0, None, "{other}");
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
