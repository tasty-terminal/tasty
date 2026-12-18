use super::*;

/// `tasty remote ...` → JsonRpcRequest 매핑. `--into-gui` 가 아닌 attach 는
/// run_client 에서 raw 스트림으로 선처리되므로, 여기 도달하는 remote attach 는
/// `--into-gui`(원격 GUI mirror 위임)뿐이다.
pub(super) fn remote_command_to_method_params(
    command: &RemoteCommands,
) -> (&'static str, serde_json::Value) {
    match command {
        RemoteCommands::OfferTrust { remove } => (
            "remote.offer_trust",
            remove.as_ref().map_or_else(
                || serde_json::json!({}),
                |p| serde_json::json!({"remove":p}),
            ),
        ),
        RemoteCommands::RequestOffer {
            client,
            workspace,
            surface,
            cancel,
        } => {
            let mut p = serde_json::json!({"client":client});
            if let Some(w) = workspace {
                p["workspace_id"] = (*w).into();
            }
            if let Some(s) = surface {
                p["surface_id"] = (*s).into();
            }
            if let Some(c) = cancel {
                p["cancel"] = (*c).into();
            }
            ("remote.request_offer", p)
        }
        RemoteCommands::Attach {
            reverse: true,
            surface,
            no_reconnect,
            workspace,
            profile,
            ..
        } => {
            let (method, mut params) = match surface {
                Some(id) => (
                    "remote.offer_surface",
                    serde_json::json!({"surface_id":id,"profile":profile}),
                ),
                None => (
                    "remote.offer_workspace",
                    serde_json::json!({"workspace_id":workspace,"profile":profile}),
                ),
            };
            if *no_reconnect {
                params["no_reconnect"] = true.into();
            }
            (method, params)
        }
        attach if attach.gui_opens_tunnel() => ("remote.attach", remote::attach_params(attach)),
        RemoteCommands::Attach {
            workspace,
            target_port,
            record,
            into_gui,
            ..
        } => {
            debug_assert!(
                *into_gui,
                "non-into_gui remote attach is dispatched before request mapping"
            );
            let mut params = serde_json::json!({
                "port": target_port,
                "workspace": workspace,
            });
            // 생략하면 키를 싣지 않는다. 호스트는 알려진 홈에서 레코드를 찾는다.
            if let Some(record) = record.as_deref() {
                params[tasty_ipc::attach_record::PARAM] = record_file_or_exit(record).into();
            }
            ("attach.into_gui", params)
        }
        RemoteCommands::Check { .. } => {
            debug_assert!(false, "remote check is dispatched before request mapping");
            ("remote.check.noop", serde_json::json!({}))
        }
        RemoteCommands::Workspaces { .. } => {
            debug_assert!(
                false,
                "remote workspaces is dispatched before request mapping"
            );
            ("remote.workspaces.noop", serde_json::json!({}))
        }
        RemoteCommands::ReleaseMarker {
            surface,
            granted_seq,
        } => (
            "attach.release_marker",
            serde_json::json!({"surface_id":surface,"granted_seq":granted_seq}),
        ),
        RemoteCommands::Control {
            workspace,
            granted_seq,
            shared,
        } => (
            "attach.workspace_control",
            serde_json::json!({"workspace_id":workspace,"granted_seq":granted_seq,"shared":shared}),
        ),
        RemoteCommands::Occupy { workspace } => (
            "attach.occupy_workspace",
            serde_json::json!({"workspace_id":workspace}),
        ),
        RemoteCommands::Release { workspace } => (
            "attach.release_workspace",
            serde_json::json!({"workspace_id":workspace}),
        ),
        RemoteCommands::Refusals => ("remote.refusals", serde_json::json!({})),
        RemoteCommands::Disconnect { workspace } => (
            "remote.disconnect",
            serde_json::json!({ "workspace_id": workspace }),
        ),
        RemoteCommands::Connect { workspace } => (
            "remote.connect",
            serde_json::json!({ "workspace_id": workspace }),
        ),
        RemoteCommands::Detach {
            workspace: Some(workspace),
            ..
        } => (
            "attach.force_detach_workspace",
            serde_json::json!({ "workspace_id": workspace }),
        ),
        RemoteCommands::Detach {
            surface: Some(surface),
            ..
        } => (
            "attach.force_detach",
            serde_json::json!({ "surface_id": surface }),
        ),
        RemoteCommands::Detach { .. } => {
            unreachable!("remote detach --all is dispatched before request mapping")
        }
        RemoteCommands::NewWorkspace { .. } => {
            debug_assert!(
                false,
                "remote new-workspace is dispatched before request mapping"
            );
            ("remote.new_workspace.noop", serde_json::json!({}))
        }
    }
}
