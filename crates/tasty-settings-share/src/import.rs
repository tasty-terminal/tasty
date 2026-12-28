//! 문서에서 고른 섹션을 지금 설정에 적용한 결과를 만든다.

use std::collections::{BTreeMap, BTreeSet};

use tasty_account_doc::{
    Document, DropReason, ImportError, Problem, Section, SectionError, SectionKind,
};
use tasty_settings::Settings;

use crate::missing::{self, Missing, PluginCount, Written};
use crate::sections::{appearance, bars, general, keybindings, plugin_settings, small};
use crate::{
    InstalledPlugins, MissingPlugin, NewTheme, PluginRules, PluginShortcuts, Policy, SelectedTheme,
    Source, desktop_target, theme,
};

/// 가져오기 하나의 입력.
#[derive(Clone, Copy)]
pub struct ImportRequest<'a> {
    pub document: &'a Document,
    pub chosen: &'a [SectionKind],
    /// 받는 기기의 지금 설정.
    pub source: Source<'a>,
    /// 테마 폴더에 있는 파일의 id. 읽지 못한 파일도 든다.
    pub theme_files: &'a BTreeSet<String>,
    pub plugins: &'a dyn InstalledPlugins,
    pub policy: Policy,
}

/// 가져오기가 만들 상태와 사용자에게 알릴 것. 아직 아무것도 바뀌지 않았다.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    pub settings: Settings,
    pub shortcuts: PluginShortcuts,
    /// 새로 만들 테마 파일. 내용이 같은 테마가 있으면 `None`이다.
    pub new_theme: Option<NewTheme>,
    /// 테마 섹션을 골랐으면 고르는 테마.
    pub theme: Option<SelectedTheme>,
    /// 고른 섹션마다 바뀌는 값.
    pub sections: Vec<SectionChange>,
    /// 문서에 있지만 저장하지 않는 값.
    pub dropped: Vec<DroppedValue>,
    /// 문서에 값이 있지만 설치되지 않은 플러그인. [`MissingPlugin::Drop`]이면 버린 값이고
    /// [`MissingPlugin::Keep`]이면 저장했지만 지금은 쓰이지 않는 값이다.
    pub not_installed: Vec<NotInstalledPlugin>,
    /// 플러그인의 선언에 맞춰 바꾼 값.
    pub adjusted: Vec<AdjustedPlugin>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectionChange {
    pub kind: SectionKind,
    /// 바뀌는 값의 경로.
    pub changed: Vec<String>,
    /// 화면에 말하는 바뀌는 값의 수. 플러그인의 값은 `changed`의 경로 대신, 저장된 것이 없으면 선언의 기본값으로 보고
    /// 명령과 설정 하나씩 센다. 그래서 0이어도 `changed`에 경로가 있을 수 있다.
    pub changes: usize,
    /// `changes` 가운데 섹션에 없어 기본값으로 돌아가는 값의 수. 테마 섹션은 언제나 0이다.
    pub reset: usize,
    /// `changes` 가운데 섹션에 없는 동작이면서, 기본 키의 일부나 전부를 섹션의 다른 동작이 쓰고 있어 기본 키를 모두
    /// 얻지 못하는 것의 수. `reset`과 겹치지 않는다.
    pub default_taken: usize,
    /// 저장하는 꼴에서 달라지는 자리와 쓸 값. 값을 지우는 자리는 `None`이다.
    pub written: BTreeMap<String, Option<toml::Value>>,
    /// 문서에 없어 기본값을 쓰는 값의 경로.
    pub defaulted: Vec<String>,
    /// 설치되지 않은 플러그인의 값. [`ImportPlan::not_installed`] 가운데 이 섹션의 것이다.
    pub not_installed: Vec<NotInstalledPlugin>,
    /// 그 밖의 이유로 버린 값의 수.
    pub unusable: usize,
    /// [`ImportPlan::dropped`] 가운데 이 섹션의 것이 있는 자리.
    pub dropped: std::ops::Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedValue {
    pub path: String,
    pub cause: DropCause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropCause {
    /// 문서 규칙에 따라 이 앱이 읽지 않는 값.
    Document(DropReason),
    /// 어느 바에도 놓이지 않은 도구 모음.
    NotPlaced,
    /// 설치되지 않은 플러그인의 값([`MissingPlugin::Drop`]).
    PluginNotInstalled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotInstalledPlugin {
    pub id: String,
    /// 문서에 든 설정값과 명령 단축키의 수.
    pub values: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustedPlugin {
    pub id: String,
    pub keys: Vec<String>,
}

/// 계획을 만들 수 없는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Document(ImportError),
    /// 새 테마 파일에 붙일 이름이 남지 않았다.
    NoThemeName,
}

impl From<ImportError> for PlanError {
    fn from(error: ImportError) -> Self {
        Self::Document(error)
    }
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Document(error) => error.fmt(f),
            Self::NoThemeName => f.write_str("no free name for the theme file"),
        }
    }
}

impl std::error::Error for PlanError {}

/// 고른 섹션을 모두 적용한 계획을 만든다. 고르지 않은 섹션과 내보내지 않는 값은 지금 설정을 남긴다.
/// 고른 섹션 가운데 하나라도 읽을 수 없으면 실패한다.
pub fn import(request: &ImportRequest<'_>) -> Result<ImportPlan, PlanError> {
    let source = &request.source;
    // 결과가 고른 순서와 관계없도록 명세의 순서로 적용한다.
    let names: Vec<&str> = SectionKind::ALL
        .iter()
        .filter(|kind| request.chosen.contains(kind))
        .map(|kind| kind.name())
        .collect();
    let read = request
        .document
        .import(&names, &desktop_target(source.platform))?;
    let mut draft = Draft {
        request,
        plan: ImportPlan {
            settings: source.settings.clone(),
            shortcuts: source.shortcuts.clone(),
            new_theme: None,
            theme: None,
            sections: Vec::new(),
            dropped: Vec::new(),
            not_installed: Vec::new(),
            adjusted: Vec::new(),
        },
        not_installed: BTreeMap::new(),
    };
    for section in read {
        let kind = section.section.kind();
        let before = (draft.plan.settings.clone(), draft.plan.shortcuts.clone());
        let dropped = draft.plan.dropped.len();
        let lacking = missing::lacking(&section, request.document);
        for value in section.dropped {
            draft.drop_value(value.path, DropCause::Document(value.reason));
        }
        check_plugin_rules(&section.section, request.plugins, request.policy)
            .map_err(ImportError::Unreadable)?;
        draft.apply(section.section, &section.defaulted)?;
        let stored = stored(&before.0, &before.1);
        let written = written(&stored, &draft.plan);
        let compared = Written {
            before: &stored,
            changed: &written,
        };
        let plugin = draft.plugin_count(kind, &before, dropped);
        // 테마는 값의 수 대신 테마의 이름으로 알린다.
        let missing = if kind == SectionKind::Theme {
            Missing::default()
        } else {
            missing::count(&lacking, &compared)
        };
        // 고친 색을 새 테마로 옮기면 저장 자리만 달라지므로 테마의 변경은 보이는 색으로 견준다.
        let changed: Vec<String> = if kind == SectionKind::Theme {
            let after = &draft.plan.settings.appearance;
            theme::changes(&before.0.appearance, after, source.themes)
        } else {
            written.keys().cloned().collect()
        };
        draft.plan.sections.push(SectionChange {
            kind,
            changes: changed
                .iter()
                .filter(|path| !missing::is_plugin_value(path))
                .count()
                + plugin.changes,
            changed,
            reset: missing.reset + plugin.reset,
            default_taken: missing.default_taken,
            written,
            defaulted: section.defaulted,
            not_installed: counted(std::mem::take(&mut draft.not_installed)),
            unusable: draft.plan.dropped[dropped..]
                .iter()
                .filter(|value| value.cause != DropCause::PluginNotInstalled)
                .count(),
            dropped: dropped..draft.plan.dropped.len(),
        });
    }
    let mut total = BTreeMap::new();
    for plugin in draft.plan.sections.iter().flat_map(|s| &s.not_installed) {
        *total.entry(plugin.id.clone()).or_default() += plugin.values;
    }
    draft.plan.not_installed = counted(total);
    Ok(draft.plan)
}

fn counted(plugins: BTreeMap<String, usize>) -> Vec<NotInstalledPlugin> {
    plugins
        .into_iter()
        .map(|(id, values)| NotInstalledPlugin { id, values })
        .collect()
}

/// 관계 규칙에 어긋난 플러그인의 값이 있어 정책에 따라 읽을 수 없는 섹션이면 그 이유. 가져오기 전에 섹션을 고르게
/// 하는 목록도 같은 판정을 쓴다.
pub fn check_plugin_rules(
    section: &Section,
    plugins: &dyn InstalledPlugins,
    policy: Policy,
) -> Result<(), SectionError> {
    let (Section::PluginSettings(section), PluginRules::RefuseSection) =
        (section, policy.plugin_rules)
    else {
        return Ok(());
    };
    for (id, mut values) in plugin_settings::from_doc((**section).clone()) {
        if !plugins.is_installed(&id) {
            continue;
        }
        values.extend(plugins.conform(&id, &values));
        if let Some(item) = plugins.broken_relations(&id, &values).first() {
            return Err(SectionError {
                path: child(&child("plugin_settings", &id), item),
                problem: Problem::NotAllowed,
            });
        }
    }
    Ok(())
}

struct Draft<'a> {
    request: &'a ImportRequest<'a>,
    plan: ImportPlan,
    /// 지금 섹션에서 설치되지 않은 플러그인마다 문서에 든 값의 수.
    not_installed: BTreeMap<String, usize>,
}

impl Draft<'_> {
    fn drop_value(&mut self, path: String, cause: DropCause) {
        self.plan.dropped.push(DroppedValue { path, cause });
    }

    /// `defaulted`는 문서에 없어 문서 읽기가 채운 자리다.
    fn apply(&mut self, section: Section, defaulted: &[String]) -> Result<(), PlanError> {
        let settings = &mut self.plan.settings;
        match section {
            Section::Language(s) => small::apply_language(*s, settings),
            Section::Keybindings(s) => {
                let shortcuts = keybindings::apply(*s, settings);
                self.apply_shortcuts(shortcuts);
            }
            Section::General(s) => general::apply(*s, &mut settings.general),
            Section::TerminalInput(s) => small::apply_terminal_input(*s, settings),
            Section::Appearance(s) => appearance::apply(*s, &mut settings.appearance),
            Section::Theme(s) => {
                let (selected, new) = theme::apply(
                    &s,
                    self.request.source.themes,
                    self.request.theme_files,
                    &mut settings.appearance,
                )
                .map_err(|_| PlanError::NoThemeName)?;
                self.plan.theme = Some(selected);
                self.plan.new_theme = new;
            }
            Section::Notification(s) => small::apply_notification(*s, settings),
            Section::Accessibility(s) => small::apply_accessibility(*s, settings),
            Section::Overlay(s) => small::apply_overlay(*s, settings),
            Section::ModifierHint(s) => small::apply_modifier_hint(*s, settings),
            Section::RemoteAttach(s) => small::apply_remote_attach(*s, settings),
            Section::Bars(s) => {
                let mut dropped = Vec::new();
                bars::apply(&s, &mut settings.bars, defaulted, &mut dropped);
                for path in dropped {
                    self.drop_value(path, DropCause::NotPlaced);
                }
            }
            Section::TaskPipeline(s) => small::apply_task_pipeline(*s, settings),
            Section::AnomalyDetection(s) => small::apply_anomaly_detection(*s, settings),
            Section::ChildGraph(s) => small::apply_child_graph(*s, settings),
            Section::Performance(s) => small::apply_performance(*s, settings),
            Section::PluginSettings(s) => self.apply_plugin_settings(*s),
            // 데스크톱이 읽지 않는 섹션은 문서 읽기가 먼저 거절한다.
            other => {
                let name = other.kind().name().to_owned();
                return Err(ImportError::NotOnThisPlatform(name).into());
            }
        }
        Ok(())
    }

    /// 방금 적용한 섹션이 바꾸는 플러그인의 값. `dropped`부터가 이 섹션에서 버린 값이다.
    fn plugin_count(
        &self,
        kind: SectionKind,
        (settings, shortcuts): &(Settings, PluginShortcuts),
        dropped: usize,
    ) -> PluginCount {
        let (after, plugins) = (&self.plan, self.request.plugins);
        match kind {
            SectionKind::Keybindings => {
                let dropped = &after.dropped[dropped..];
                missing::plugin_shortcuts(shortcuts, &after.shortcuts, dropped, plugins)
            }
            SectionKind::PluginSettings => {
                missing::plugin_settings(settings, &after.settings, plugins)
            }
            _ => PluginCount::default(),
        }
    }

    /// 플러그인의 값 `count`개를 저장할지. 설치되지 않은 플러그인이면 정책을 따르고 알릴 것에 적는다.
    fn keeps_plugin(&mut self, id: &str, path: &str, count: usize) -> bool {
        if self.request.plugins.is_installed(id) {
            return true;
        }
        let keeps = self.request.policy.missing_plugin == MissingPlugin::Keep;
        if count > 0 {
            *self.not_installed.entry(id.to_owned()).or_default() += count;
            if !keeps {
                self.drop_value(child(path, id), DropCause::PluginNotInstalled);
            }
        }
        keeps
    }

    /// 이 기기에 저장된 값 가운데 설치되지 않은 플러그인의 것. 섹션을 바꿔도 남긴다.
    fn stored_for_missing<T: Clone>(&self, stored: &BTreeMap<String, T>) -> BTreeMap<String, T> {
        stored
            .iter()
            .filter(|(id, _)| !self.request.plugins.is_installed(id))
            .map(|(id, values)| (id.clone(), values.clone()))
            .collect()
    }

    fn apply_shortcuts(&mut self, shortcuts: PluginShortcuts) {
        let mut plugins = self.stored_for_missing(self.request.source.shortcuts);
        for (id, commands) in shortcuts {
            if self.keeps_plugin(&id, "keybindings.plugin_commands", commands.len()) {
                plugins.insert(id, commands);
            }
        }
        self.plan.shortcuts = plugins;
    }

    fn apply_plugin_settings(&mut self, section: tasty_account_doc::sections::PluginSettings) {
        let mut plugins = self.stored_for_missing(&self.plan.settings.plugin_settings);
        for (id, mut values) in plugin_settings::from_doc(section) {
            if !self.keeps_plugin(&id, "plugin_settings", values.len()) {
                continue;
            }
            if self.request.plugins.is_installed(&id) {
                let mut adjusted = self.request.plugins.conform(&id, &values);
                values.extend(adjusted.clone());
                if self.request.policy.plugin_rules == PluginRules::Conform {
                    let reset = self.request.plugins.reset_broken_relations(&id, &values);
                    values.extend(reset.clone());
                    adjusted.extend(reset);
                }
                if !adjusted.is_empty() {
                    self.plan.adjusted.push(AdjustedPlugin {
                        id: id.clone(),
                        keys: adjusted.into_keys().collect(),
                    });
                }
            }
            plugins.insert(id, values);
        }
        self.plan.settings.plugin_settings = plugins;
    }
}

/// 저장하는 꼴의 값마다의 경로와 값.
fn stored(settings: &Settings, shortcuts: &PluginShortcuts) -> BTreeMap<String, toml::Value> {
    let mut out = leaves(settings, "");
    out.extend(leaves(shortcuts, "plugin_shortcuts"));
    out
}

/// 섹션 하나를 적용해 저장하는 꼴에서 달라진 자리와 새 값.
fn written(
    before: &BTreeMap<String, toml::Value>,
    plan: &ImportPlan,
) -> BTreeMap<String, Option<toml::Value>> {
    let after = stored(&plan.settings, &plan.shortcuts);
    let paths: BTreeSet<String> = before.keys().chain(after.keys()).cloned().collect();
    paths
        .into_iter()
        .filter(|path| before.get(path) != after.get(path))
        .map(|path| {
            let value = after.get(&path).cloned();
            (path, value)
        })
        .collect()
}

/// 저장하는 꼴의 값마다의 경로. 배열은 값 하나로 본다.
pub(crate) fn leaves<T: serde::Serialize>(value: &T, root: &str) -> BTreeMap<String, toml::Value> {
    let mut out = BTreeMap::new();
    if let Ok(value) = toml::Value::try_from(value) {
        collect_leaves(value, root.to_owned(), &mut out);
    }
    out
}

/// `path` 아래 `key`의 경로. TOML 키처럼 점이나 다른 글자가 든 키는 따옴표로 묶어, 서로 다른 자리의 경로가 같아지지
/// 않게 한다.
pub(crate) fn child(path: &str, key: &str) -> String {
    let bare = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let key = if !key.is_empty() && key.bytes().all(bare) {
        key.to_owned()
    } else {
        format!("{key:?}")
    };
    if path.is_empty() {
        key
    } else {
        format!("{path}.{key}")
    }
}

fn collect_leaves(value: toml::Value, path: String, out: &mut BTreeMap<String, toml::Value>) {
    match value {
        toml::Value::Table(table) => {
            for (key, value) in table {
                collect_leaves(value, child(&path, &key), out);
            }
        }
        leaf => {
            out.insert(path, leaf);
        }
    }
}
