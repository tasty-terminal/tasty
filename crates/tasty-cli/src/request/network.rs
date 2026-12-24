//! `tasty tool network` CLI → JsonRpcRequest 매핑.

pub(super) fn network_command_to_method_params(
    command: &crate::commands::network::NetworkCommands,
) -> (&'static str, serde_json::Value) {
    use crate::commands::network::{
        NetworkCommands, NetworkExcludeCommands, NetworkLabelsCommands, NetworkMembershipCommands,
        NetworkPendingCommands, NetworkRejectCommands, NetworkSwitchArg,
    };
    match command {
        NetworkCommands::Role { role: None } => ("network.role_get", serde_json::json!({})),
        NetworkCommands::Role { role: Some(role) } => (
            "network.role_set",
            serde_json::json!({ "role": role.as_str() }),
        ),
        NetworkCommands::Labels { command: None } => ("network.labels_get", serde_json::json!({})),
        NetworkCommands::Labels {
            command: Some(NetworkLabelsCommands::Set { labels }),
        } => (
            "network.labels_set",
            serde_json::json!({ "labels": labels }),
        ),
        NetworkCommands::Labels {
            command: Some(NetworkLabelsCommands::Refresh { node }),
        } => (
            "network.labels_refresh",
            match node {
                Some(node) => serde_json::json!({ "device_id": node }),
                None => serde_json::json!({}),
            },
        ),
        NetworkCommands::Membership { command: None } => {
            ("network.membership", serde_json::json!({}))
        }
        NetworkCommands::Membership {
            command: Some(NetworkMembershipCommands::Leave),
        } => ("network.membership_leave", serde_json::json!({})),
        NetworkCommands::Reject {
            command: None | Some(NetworkRejectCommands::List),
        } => ("network.reject_list", serde_json::json!({})),
        NetworkCommands::Reject {
            command: Some(NetworkRejectCommands::Add { device_id }),
        } => (
            "network.reject_add",
            serde_json::json!({ "device_id": device_id }),
        ),
        NetworkCommands::Reject {
            command: Some(NetworkRejectCommands::Remove { device_id }),
        } => (
            "network.reject_remove",
            serde_json::json!({ "device_id": device_id }),
        ),
        NetworkCommands::DeclineNew { state: None } => {
            ("network.decline_new_get", serde_json::json!({}))
        }
        NetworkCommands::DeclineNew { state: Some(state) } => (
            "network.decline_new_set",
            serde_json::json!({ "decline_new": *state == NetworkSwitchArg::On }),
        ),
        NetworkCommands::Pending { command: None } => ("network.pending", serde_json::json!({})),
        NetworkCommands::Pending {
            command: Some(NetworkPendingCommands::RunLocal { item, origin }),
        } => (
            "network.pending_run_local",
            serde_json::json!({ "seq": item, "origin": origin }),
        ),
        NetworkCommands::HandedOver { item } => {
            ("network.handed_over", serde_json::json!({ "seq": item }))
        }
        NetworkCommands::RecordAdd { run } => {
            ("network.record_add", serde_json::json!({ "run_id": run }))
        }
        NetworkCommands::Configure {
            timeout,
            max_response,
            under,
        } => {
            let mut params = serde_json::Map::new();
            if let Some(secs) = timeout {
                params.insert("timeout_ms".into(), secs.saturating_mul(1000).into());
            }
            if let Some(bytes) = max_response {
                params.insert("max_response_bytes".into(), (*bytes).into());
            }
            if let Some(under) = under {
                params.insert("under".into(), under.clone().into());
            }
            ("network.configure", serde_json::Value::Object(params))
        }
        NetworkCommands::Exclude {
            command: None | Some(NetworkExcludeCommands::List),
        } => ("network.exclude_list", serde_json::json!({})),
        NetworkCommands::Exclude {
            command: Some(NetworkExcludeCommands::Add { device_id }),
        } => (
            "network.exclude_add",
            serde_json::json!({ "device_id": device_id }),
        ),
        NetworkCommands::Exclude {
            command: Some(NetworkExcludeCommands::Remove { device_id }),
        } => (
            "network.exclude_remove",
            serde_json::json!({ "device_id": device_id }),
        ),
        NetworkCommands::Show { failed } => {
            ("network.show", serde_json::json!({ "failed": failed }))
        }
    }
}
