//! 데스크톱 설정과 설정 문서(TOML) 사이의 변환.
//!
//! [`make_sections`]는 지금 설정에서 고른 섹션을 문서에 넣을 꼴로 만들고, [`import`]는 문서에서 고른 섹션을 지금
//! 설정에 적용한 결과([`ImportPlan`])를 만든다. 파일을 읽거나 쓰지 않는다. 문서 형식과 섹션 정의는
//! `tasty-account-doc`이 정본이다.

#![forbid(unsafe_code)]

mod export;
mod import;
mod missing;
mod sections;
mod target;
mod theme;

#[cfg(test)]
mod classify;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use tasty_account_doc::Platform;
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::{PluginSettingValue, Settings};
use tasty_themes::ThemeEntry;

pub use export::{MadeSections, SkippedSection, make_sections};
pub use import::{
    AdjustedPlugin, DropCause, DroppedValue, ImportPlan, ImportRequest, NotInstalledPlugin,
    PlanError, SectionChange, check_plugin_rules, import,
};
pub use target::{current_platform, desktop_target};
pub use theme::{NewTheme, SelectedTheme};

pub use tasty_account_doc as doc;

/// 플러그인 id → 명령 id → 사용자가 바꾼 단축키. `plugins.toml`의 `keybindings`와 같은 꼴이다.
pub type PluginShortcuts = BTreeMap<String, BTreeMap<String, ShortcutOverride>>;

/// 플러그인 하나의 설정값.
pub type PluginValues = BTreeMap<String, PluginSettingValue>;

/// 이 기기의 지금 설정.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub platform: Platform,
    pub settings: &'a Settings,
    pub shortcuts: &'a PluginShortcuts,
    /// 테마 폴더에서 읽은 테마.
    pub themes: &'a [ThemeEntry],
}

/// 이 기기에 설치된 플러그인.
pub trait InstalledPlugins {
    fn is_installed(&self, plugin_id: &str) -> bool;

    /// 플러그인의 선언에 맞지 않는 값과 맞춘 값. 플러그인을 켤 때와 같은 규칙이다.
    fn conform(&self, plugin_id: &str, values: &PluginValues) -> PluginValues;

    /// 플러그인의 관계 규칙이 요구하는 값과 다른 설정 항목의 id. 규칙이 모두 맞으면 비어 있다. `values`는 이미
    /// 맞춘 값이다.
    fn broken_relations(&self, plugin_id: &str, values: &PluginValues) -> Vec<String>;

    /// 모든 관계 규칙이 맞도록 선언의 기본값으로 돌린 값. 규칙이 요구하는 항목을 먼저 돌리고, 그래도 어긋나면
    /// 규칙의 조건 항목도 돌린다. `values`는 이미 맞춘 값이다.
    fn reset_broken_relations(&self, plugin_id: &str, values: &PluginValues) -> PluginValues;

    /// 플러그인이 설정 `key`에 선언한 기본값. 선언하지 않은 설정이면 없다. 플러그인을 꺼 두었어도 같다.
    fn setting_default(&self, plugin_id: &str, key: &str) -> Option<PluginSettingValue>;

    /// 플러그인이 명령 `command`에 선언한 기본 단축키. 기본 단축키가 없는 명령은 [`ShortcutOverride::None`]이고,
    /// 선언하지 않은 명령이면 없다. 플러그인을 꺼 두었어도 같다.
    fn command_default(&self, plugin_id: &str, command: &str) -> Option<ShortcutOverride>;
}

/// 받는 기기의 플러그인과 맞지 않는 값을 다루는 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub missing_plugin: MissingPlugin,
    pub plugin_rules: PluginRules,
}

/// 문서에 든, 이 기기에 설치되지 않은 플러그인의 설정과 단축키. 어느 쪽이든 이 기기에 이미 저장된 값 가운데 문서의
/// 값으로 바꾸지 않는 것은 그대로 남는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingPlugin {
    /// 저장한다. 나중에 플러그인을 설치하면 쓰인다.
    Keep,
    /// 저장하지 않고 플러그인과 값의 수를 알린다.
    Drop,
}

/// 설치된 플러그인의 관계 규칙에 어긋난 설정값. 값 하나가 선언과 맞지 않으면 어느 쪽이든 선언에 맞춘다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginRules {
    /// 규칙이 맞을 때까지 어긋난 규칙의 항목만 선언의 기본값으로 돌려 저장하고 알린다.
    Conform,
    /// `plugin_settings` 섹션 전체를 읽을 수 없는 것으로 다룬다.
    RefuseSection,
}

impl Policy {
    /// 앱이 쓰는 방식.
    pub const APP: Self = Self {
        missing_plugin: MissingPlugin::Drop,
        plugin_rules: PluginRules::Conform,
    };
}
