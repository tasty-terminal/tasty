//! `tasty webhook` CLI → JsonRpcRequest 매핑.

use super::{CLI_WARNINGS_PARAMS_KEY, WEBHOOK_CONFIG_DEPRECATED, parse_json_arg_or_exit};

pub(super) fn webhook_command_to_method_params(
    command: &crate::commands::WebhookCommands,
) -> (&'static str, serde_json::Value) {
    use crate::commands::WebhookCommands as W;
    match command {
        W::Register {
            methods,
            handler,
            sequence,
            persistent,
            ttl_secs,
            count,
            auth_location,
            auth_key,
            auth_token,
        } => {
            // 파싱 오류를 null로 보내면 서버가 다른 사유로 거절하므로 여기서 알린다.
            let sequence_value = sequence
                .as_deref()
                .map(|s| parse_json_arg_or_exit("--sequence", s));
            let auth_value = auth_location.as_deref().map(|loc| {
                serde_json::json!({
                    "location": loc,
                    "key": auth_key,
                    "token": auth_token,
                })
            });
            (
                "webhook.register",
                serde_json::json!({
                    // 빈 배열은 거절되므로 미지정은 null로 보내 서버 기본값 POST를 사용한다.
                    "methods": (!methods.is_empty()).then_some(methods),
                    "handler": handler,
                    "sequence": sequence_value,
                    "persistent": persistent,
                    "ttl_secs": ttl_secs,
                    "count": count,
                    "auth": auth_value,
                }),
            )
        }
        W::List => ("webhook.list", serde_json::json!({})),
        W::Info { id } => ("webhook.info", serde_json::json!({ "id": id })),
        W::Unregister { id } => ("webhook.unregister", serde_json::json!({ "id": id })),
        W::Sweep => ("webhook.sweep", serde_json::json!({})),
        W::Port { port, unset } => (
            "webhook.config",
            serde_json::json!({ "port": port, "unset_port": unset }),
        ),
        W::AllowExternal { value } => (
            "webhook.config",
            serde_json::json!({ "allow_external": value.as_deref().map(|v| v == "on") }),
        ),
        W::Config { port } => (
            "webhook.config",
            serde_json::json!({
                "port": port,
                CLI_WARNINGS_PARAMS_KEY: [WEBHOOK_CONFIG_DEPRECATED],
            }),
        ),
    }
}
