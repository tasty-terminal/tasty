//! 프로세스·알림·훅·플러그인의 호스트 이벤트를 전달한다.

use serde_json::json;
use tasty_plugin_protocol::EventScope;
use tasty_plugin_protocol::events::LifecycleReason;
use tasty_plugin_protocol::events::payloads::{
    HookFired, NotificationCreated, PluginError, PluginLoaded, ProcessExited, ProcessStarted,
    ToolInvoked, ToolSource,
};

use crate::plugin::PluginManager;

pub(super) fn emit_process_started(
    mgr: &mut PluginManager,
    surface_id: u32,
    pid: u32,
    command: crate::core::host_event::Unlogged,
) {
    let payload = ProcessStarted {
        surface_id,
        pid,
        command: command.0,
    };
    mgr.emit_host_event("process.started", &payload, EventScope::Surface);
}

pub(super) fn emit_tool_invoked(
    mgr: &mut PluginManager,
    tool_id: String,
    plugin_id: Option<String>,
) {
    let source = plugin_id.map_or(ToolSource::Builtin, |plugin_id| ToolSource::Plugin {
        plugin_id,
    });
    let payload = ToolInvoked { tool_id, source };
    mgr.emit_host_event("tool.invoked", &payload, EventScope::System);
}

pub(super) fn emit_process_exited(
    mgr: &mut PluginManager,
    surface_id: u32,
    exit_code: Option<i32>,
) {
    let payload = ProcessExited {
        surface_id,
        exit_code,
    };
    mgr.emit_host_event("process.exited", &payload, EventScope::Surface);
}

pub(super) fn emit_notification_created(
    mgr: &mut PluginManager,
    id: u64,
    title: String,
    body: String,
    source: String,
    level: crate::notification::NotificationLevel,
) {
    let payload = NotificationCreated {
        id: id.to_string(),
        level: level.as_str().to_owned(),
        title,
        body,
        source,
    };
    mgr.emit_host_event("notification.created", &payload, EventScope::System);
}

pub(super) fn emit_hook_fired(
    mgr: &mut PluginManager,
    hook_id: u64,
    event_kind: String,
    surface_id: u32,
    observed: serde_json::Value,
) {
    let scope = if surface_id != 0 {
        EventScope::Surface
    } else {
        EventScope::System
    };
    let payload = HookFired {
        hook_id: hook_id.to_string(),
        event_kind,
        surface_id: if surface_id != 0 {
            Some(surface_id)
        } else {
            None
        },
        payload: observed,
    };
    mgr.emit_host_event("hook.fired", &payload, scope);
}

pub(super) fn emit_plugin_loaded(mgr: &mut PluginManager, plugin_id: String, version: String) {
    let payload = PluginLoaded { plugin_id, version };
    mgr.emit_host_event("plugin.loaded", &payload, EventScope::System);
}

/// 헤드리스와 같은 이벤트 정의를 사용하도록 App의 공통 발행 함수를 부른다.
pub(super) fn emit_plugin_enable_toggled(
    mgr: &mut PluginManager,
    plugin_id: String,
    enabled: bool,
) {
    crate::app::plugins::plugin_events::emit_enable_toggled(mgr, plugin_id, enabled);
}

pub(super) fn emit_plugin_unloaded(mgr: &mut PluginManager, plugin_id: String, reason: String) {
    let lr = match reason.as_str() {
        "ipc" => LifecycleReason::Ipc,
        "crash" => LifecycleReason::Crash,
        "owner_closed" => LifecycleReason::OwnerClosed,
        "plugin_stopped" => LifecycleReason::PluginStopped,
        _ => LifecycleReason::User,
    };
    crate::app::plugins::plugin_events::emit_unloaded(mgr, plugin_id, lr);
}

pub(super) fn emit_plugin_error(
    mgr: &mut PluginManager,
    plugin_id: String,
    error_kind: String,
    message: String,
) {
    let payload = PluginError {
        plugin_id,
        error_kind,
        message,
    };
    mgr.emit_host_event("plugin.error", &payload, EventScope::System);
}

pub(super) fn emit_plugin_registry_changed(
    mgr: &mut PluginManager,
    plugin_id: String,
    change_kind: String,
    detail: serde_json::Value,
) {
    let key = match change_kind.as_str() {
        "installed" => "plugin.installed",
        "removed" => "plugin.removed",
        other => {
            tracing::warn!("emit_plugin_registry_changed: unknown change_kind '{other}'");
            return;
        }
    };
    let payload = json!({
        "plugin_id": plugin_id,
        "detail": detail,
    });
    mgr.emit_host_event(key, &payload, EventScope::System);
}

pub(super) fn emit_plugin_surface_kind_registered(
    mgr: &mut PluginManager,
    plugin_id: String,
    kind: String,
    rendering: String,
) {
    let payload = json!({
        "plugin_id": plugin_id,
        "kind": kind,
        "rendering": rendering,
    });
    mgr.emit_host_event(
        "plugin.surface_kind_registered",
        &payload,
        EventScope::System,
    );
}

#[cfg(test)]
mod tool_tests {
    /// 본체 도구와 플러그인 도구의 출처가 구독자에게 다르게 간다.
    #[test]
    fn subscribers_receive_the_tool_and_its_source() {
        let mut mgr = crate::plugin::PluginManager::with_registries(
            std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
            std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let plugin = "com.example.tools";
        let stub = mgr.attach_caller_stub_for_test(plugin);
        mgr.event_bus
            .set_plugin_declarations(plugin, vec!["tool.*".into()], vec![]);
        mgr.event_bus
            .subscribe_plugin(plugin, 1, "tool.*".into())
            .expect("subscribes");
        super::emit_tool_invoked(&mut mgr, "setup".into(), None);
        super::emit_tool_invoked(&mut mgr, "t".into(), Some("com.example.viewer".into()));
        let received: Vec<_> = stub
            .drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_EVENT_DISPATCH)
            .map(|(_, params)| {
                assert_eq!(params["envelope"]["key"], "tool.invoked");
                params["envelope"]["payload"].clone()
            })
            .collect();
        assert_eq!(
            received,
            [
                serde_json::json!({"tool_id": "setup", "source": {"kind": "builtin"}}),
                serde_json::json!({
                    "tool_id": "t",
                    "source": {"kind": "plugin", "plugin_id": "com.example.viewer"}
                }),
            ]
        );
    }
}
