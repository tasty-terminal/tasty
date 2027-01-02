#![forbid(unsafe_code)]

//! 플러그인 매니페스트의 형식과 기본 검증.
//! 파일 감지 규칙 등 호스트 타입이 필요한 추가 검증은 plugin_bridge::manifest_validate에서 한다.

mod api_compat;

/// Whether this host implements the required plugin API.
pub fn supports_api(required: &str) -> bool {
    api_compat::supports(HOST_API_VERSION, required)
}

pub mod caller_context;
pub mod external_command;
pub mod host_actions;
pub mod host_version;
pub mod kind_capabilities;
pub mod package;
pub mod popup;
pub mod remote_attach;
pub mod settings_rule;
pub mod types;
pub mod validate;
pub mod validators;

#[cfg(test)]
#[path = "tests/external_command_tests.rs"]
mod external_command_tests;
#[cfg(test)]
#[path = "tests/hyphen_values_tests.rs"]
mod hyphen_values_tests;
#[cfg(test)]
#[path = "tests/min_tasty_version_tests.rs"]
mod min_tasty_version_tests;
#[cfg(test)]
#[path = "tests/settings_conform_tests.rs"]
mod settings_conform_tests;
#[cfg(test)]
#[path = "tests/settings_relation_tests.rs"]
mod settings_relation_tests;
#[cfg(test)]
mod tests;

pub use caller_context::{CallerContextDecl, CallerIdFormat, CallerPathEnvDecl};
pub use external_command::ExternalCommandDecl;
pub use host_actions::{INHERITABLE_HOST_ACTIONS, is_inheritable};
pub use host_version::{
    TastyVersionFit, TastyVersionTooOld, VersionShortfall, check_min_tasty_version_source,
    host_tasty_version, set_host_tasty_version, tasty_version_fit_source,
};
pub use kind_capabilities::SurfaceKindCapabilityDecl;
pub use package::PluginPackage;
/// Runtime plugin UI declarations share the same local id grammar.
pub fn is_valid_banner_id(id: &str) -> bool {
    validators::is_valid_tool_id(id)
}

pub use popup::{DEFAULT_POPUP_SIZE, PopupLayout, is_valid_popup_id, validate_popup_decl};
pub use remote_attach::RemoteAttachDecl;
pub use settings_rule::{
    ConformedSetting, DeclaredNumber, IntegerRule, NumberRule, NumberVerdict, RelationMismatch,
    SettingValue, TypedInteger, conform_pages, declared_default, judge_relations,
    keep_integer_chars, reset_broken_relations,
};
pub use types::{
    AccountPageContribute, AutoWaitDecl, BindingMode, CliArg, CliArgGroup, CliArgType,
    CliCommandDecl, CliOutputDecl, CliSubcommandDecl, CommandDecl, CommandScope,
    CompletionStrategyDecl, Contributes, Entry, EnvValuePrefixDecl, EventEmittedDecl,
    EventHookDecl, EventStability, ExtendsDecl, HOOK_TIMEOUT_MS_MAX, HOST_API_VERSION,
    HookEventDecl, HookMode, IpcHookDecl, IpcNamespaceDecl, MANIFEST_VERSION, Manifest,
    MenuItemDecl, Permission, PollingDecl, PopupAnchor, PopupContribute, PopupRendering,
    PopupScopeDecl, PopupSizeHint, PresetFieldDecl, PresetFieldInputType, SelectOptionDecl,
    SettingsCategory, SettingsConditionDecl, SettingsItemDecl, SettingsPageContribute,
    SettingsRuleDecl, StripInheritedEnvDecl, SurfaceKindDecl, SurfaceKindRendering, ToolAction,
    ToolContribute, WEBVIEW_COLOR_SCHEMES, WEBVIEW_ZOOM_MAX, WEBVIEW_ZOOM_MIN, WebViewDefaultsDecl,
};
