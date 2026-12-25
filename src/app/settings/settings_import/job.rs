//! 가져오기 한 번의 작업. 문서를 읽고 계획을 만들어 파일을 바꾼다. file writer 스레드가 실행한다.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_plugin_manifest::{
    SettingsPageContribute, conform_pages, declared_default, judge_relations,
    reset_broken_relations,
};
use tasty_settings::{PluginSettingValue, Settings};
use tasty_settings_share::doc::{
    Document, DocumentError, ImportError, MAX_DOCUMENT_BYTES, Problem, SectionError, SectionKind,
    SectionState,
};
use tasty_settings_share::{
    DropCause, ImportPlan, ImportRequest, InstalledPlugins, NotInstalledPlugin, PlanError,
    PluginValues, Policy, Source, check_plugin_rules, current_platform, desktop_target,
};
use tasty_utils::local_path::LocalPathExt as _;

use super::commit::{Commit, CommitError, Committed, FailedFile, ImportLocks};
use super::recovery::{Announce, themes_dir};
use super::{ImportSource, PreviewUse};
use crate::plugin_bridge::setting_value::{plugin_values, stored_setting_value};

/// 접수 때 설치된 플러그인과 그 설정 선언.
#[derive(Debug, Clone, Default)]
pub(crate) struct Installed(pub(crate) BTreeMap<String, InstalledPlugin>);

#[derive(Debug, Clone)]
pub(crate) struct InstalledPlugin {
    /// 매니페스트의 이름.
    pub(crate) name: String,
    pub(crate) pages: Vec<SettingsPageContribute>,
    /// 선언한 명령과 그 기본 단축키.
    pub(crate) commands: BTreeMap<String, ShortcutOverride>,
}

impl Installed {
    fn pages(&self, plugin_id: &str) -> &[SettingsPageContribute] {
        self.0
            .get(plugin_id)
            .map_or(&[], |plugin| plugin.pages.as_slice())
    }
}

impl InstalledPlugins for Installed {
    fn is_installed(&self, plugin_id: &str) -> bool {
        self.0.contains_key(plugin_id)
    }

    fn conform(&self, plugin_id: &str, values: &PluginValues) -> PluginValues {
        conform_pages(self.pages(plugin_id), plugin_values(Some(values)))
            .into_iter()
            .map(|change| (change.storage_key, stored_setting_value(change.after)))
            .collect()
    }

    fn broken_relations(&self, plugin_id: &str, values: &PluginValues) -> Vec<String> {
        self.pages(plugin_id)
            .iter()
            .flat_map(|page| judge_relations(page, plugin_values(Some(values))))
            .flat_map(|mismatch| mismatch.unmet_items)
            .collect()
    }

    fn reset_broken_relations(&self, plugin_id: &str, values: &PluginValues) -> PluginValues {
        self.pages(plugin_id)
            .iter()
            .flat_map(|page| reset_broken_relations(page, plugin_values(Some(values))))
            .map(|(key, value)| (key, stored_setting_value(value)))
            .collect()
    }

    fn setting_default(&self, plugin_id: &str, key: &str) -> Option<PluginSettingValue> {
        declared_default(self.pages(plugin_id), key).map(stored_setting_value)
    }

    fn command_default(&self, plugin_id: &str, command: &str) -> Option<ShortcutOverride> {
        self.0.get(plugin_id)?.commands.get(command).cloned()
    }
}

/// 작업의 입력. 메인 스레드가 만든 값만 담는다.
pub(crate) struct ImportJob {
    pub(crate) source: ImportSource,
    /// 고른 섹션. `None`이면 이 기기가 가져올 수 있는 섹션 전부다.
    pub(crate) sections: Option<Vec<SectionKind>>,
    /// 계획만 만들고 아무것도 바꾸지 않는다.
    pub(crate) dry_run: bool,
    pub(crate) preview: PreviewUse,
    pub(crate) home: PathBuf,
    pub(crate) settings: Settings,
    /// 지금 쓰는 플러그인 단축키.
    pub(crate) shortcuts: ShortcutOverrides,
    /// 그 가운데 파일에 저장된 값.
    pub(crate) saved_shortcuts: ShortcutOverrides,
    pub(crate) plugins: Installed,
    pub(crate) policy: Policy,
    /// 앞선 가져오기의 기록을 처리했거나 이번 것을 되돌리지 못했으면 알릴 곳.
    pub(crate) announce: Option<Announce>,
}

/// 끝난 작업.
pub(crate) struct ImportOutput {
    /// 요청에 돌려줄 내용.
    pub(crate) report: Value,
    /// 바꾼 파일의 내용. 계획만 만들었으면 `None`이다.
    pub(crate) applied: Option<Applied>,
}

pub(crate) struct Applied {
    pub(crate) settings: Settings,
    pub(crate) committed: Committed,
}

/// 가져오지 못한 이유. `reason`은 호출자가 구별하는 값이고 바뀌지 않는다.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ImportFailure {
    pub(crate) reason: &'static str,
    pub(crate) message: String,
    /// 문서를 읽었으면 그 섹션의 목록. 어느 섹션을 왜 쓸 수 없는지 담는다.
    pub(crate) document_sections: Option<Vec<Value>>,
    /// 파일이 TOML이 아니다. `reason`은 `not_a_settings_document`다.
    pub(crate) not_toml: bool,
    /// 쓰지 못한 파일. `reason`은 `not_saved`다.
    pub(crate) file: Option<FailedFile>,
    /// 지금의 미리보기. `reason`은 [`PREVIEW_CHANGED`]다.
    pub(crate) preview: Option<Value>,
}

/// 문서의 섹션과 미리보기에는 설정값이 들어 있어 뺀다.
impl std::fmt::Debug for ImportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportFailure")
            .field("reason", &self.reason)
            .field("message", &self.message)
            .field("not_toml", &self.not_toml)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// 파일을 되돌리지 못해 결과를 알 수 없다.
pub(crate) const OUTCOME_UNKNOWN: &str = "outcome_unknown";
/// 미리보기를 보인 뒤 파일이나 지금 설정이 바뀌어 결과가 달라진다.
pub(crate) const PREVIEW_CHANGED: &str = "preview_changed";

impl ImportFailure {
    fn new(reason: &'static str, message: impl ToString) -> Self {
        Self {
            reason,
            message: message.to_string(),
            document_sections: None,
            not_toml: false,
            file: None,
            preview: None,
        }
    }

    fn document(error: &DocumentError) -> Self {
        let reason = match error {
            DocumentError::TooLarge { .. } => "too_large",
            DocumentError::NewerVersion { .. } => "newer_version",
            _ => "not_a_settings_document",
        };
        Self {
            not_toml: matches!(error, DocumentError::Syntax(_) | DocumentError::NotUtf8),
            ..Self::new(reason, error)
        }
    }

    fn plan(error: &PlanError) -> Self {
        let reason = match error {
            PlanError::Document(ImportError::NotInDocument(_)) => "section_not_in_document",
            PlanError::Document(ImportError::NotOnThisPlatform(_)) => "section_not_on_platform",
            PlanError::Document(_) => "section_unreadable",
            PlanError::NoThemeName => "no_theme_name",
        };
        Self::new(reason, error)
    }

    fn commit(error: &CommitError) -> Self {
        let (reason, file) = match error {
            CommitError::Unchanged { file, .. } => ("not_saved", file.clone()),
            CommitError::Unknown(_) => (OUTCOME_UNKNOWN, None),
        };
        Self {
            file,
            ..Self::new(reason, error.message())
        }
    }
}

impl ImportJob {
    pub(crate) fn run(self) -> Result<ImportOutput, ImportFailure> {
        let document = match &self.source {
            ImportSource::Document(document) => document.clone(),
            ImportSource::File(path) => {
                let bytes = read_document(path)?;
                let document = Document::parse(&bytes);
                Arc::new(document.map_err(|error| ImportFailure::document(&error))?)
            }
        };
        let listed = Listed::read(&document, &self.plugins, self.policy);
        let sections = listed.sections.clone();
        self.run_listed(&document, listed)
            .map_err(|error| ImportFailure {
                document_sections: Some(sections),
                ..error
            })
    }

    fn run_listed(
        self,
        document: &Document,
        listed: Listed,
    ) -> Result<ImportOutput, ImportFailure> {
        let chosen = match &self.sections {
            Some(chosen) => chosen.clone(),
            None => listed.available.clone(),
        };
        if chosen.is_empty() {
            return Err(ImportFailure::new(
                "nothing_to_import",
                "the document has no section this app can import",
            ));
        }
        if self.dry_run {
            let plan = self.plan(document, &listed, &chosen)?;
            return Ok(ImportOutput {
                report: self.output(&plan, listed.sections),
                applied: None,
            });
        }
        // 앞선 가져오기의 복구가 테마와 설정 파일을 바꿀 수 있다. 계획과 미리보기의 대조는 그 뒤의 파일로 한다.
        let unlocked = |error: CommitError| ImportFailure::commit(&error);
        let mut locks =
            ImportLocks::acquire(&self.home, self.announce.as_ref()).map_err(unlocked)?;
        let mut plan = self.plan(document, &listed, &chosen)?;
        if plan.new_theme.is_some() {
            locks.add_themes(&self.home).map_err(unlocked)?;
            plan = self.plan(document, &listed, &chosen)?;
        }
        let report = self.output(&plan, listed.sections);
        Ok(ImportOutput {
            report,
            applied: Some(self.commit(plan, locks)?),
        })
    }

    /// 지금 파일들로 계획을 만든다. 화면이 보인 미리보기와 결과가 다르면 새 미리보기로 거절한다.
    fn plan(
        &self,
        document: &Document,
        listed: &Listed,
        chosen: &[SectionKind],
    ) -> Result<ImportPlan, ImportFailure> {
        let themes = tasty_themes::rescan()
            .map_err(|error| ImportFailure::new("themes_unreadable", error))?;
        let theme_files = theme_files(&themes_dir(&self.home))
            .map_err(|error| ImportFailure::new("themes_unreadable", error))?;
        let plan = |chosen: &[SectionKind]| {
            tasty_settings_share::import(&ImportRequest {
                document,
                chosen,
                source: Source {
                    platform: current_platform(),
                    settings: &self.settings,
                    shortcuts: &self.shortcuts,
                    themes: &themes,
                },
                theme_files: &theme_files,
                plugins: &self.plugins,
                policy: self.policy,
            })
            .map_err(|error| ImportFailure::plan(&error))
        };
        if let PreviewUse::Matches(shown) = &self.preview {
            // 미리보기는 쓸 수 있는 섹션 전부로 만들었으므로 같은 것을 다시 만들어 고른 섹션만 견준다.
            // 고르지 않은 섹션의 계획을 만들 수 없으면 고른 섹션만으로 만든다.
            let all = plan(&listed.available).or_else(|_| {
                let still: Vec<_> = (listed.available.iter().copied())
                    .filter(|kind| chosen.contains(kind))
                    .collect();
                plan(&still)
            })?;
            let now = comparable(self.report(&all, listed.sections.clone()), &all);
            let changed = differing(shown, &now, chosen);
            if !changed.is_empty() {
                let mut now = now;
                now["changed_sections"] = json!(changed);
                return Err(ImportFailure {
                    preview: Some(now),
                    ..ImportFailure::new(
                        PREVIEW_CHANGED,
                        "the file or the current settings changed after the preview",
                    )
                });
            }
        }
        let plan = plan(chosen)?;
        plan.settings
            .validate_runtime()
            .map_err(|error| ImportFailure::new("invalid_settings", error))?;
        Ok(plan)
    }

    fn output(&self, plan: &ImportPlan, document_sections: Vec<Value>) -> Value {
        let report = self.report(plan, document_sections);
        match self.preview {
            PreviewUse::Comparable => comparable(report, plan),
            PreviewUse::None | PreviewUse::Matches(_) => report,
        }
    }

    fn commit(self, plan: ImportPlan, locks: ImportLocks) -> Result<Applied, ImportFailure> {
        let new_theme = plan.new_theme.is_some();
        // 저장하지 못한 채 쓰는 단축키는 지금 값과 같아도 파일에 없다.
        let imports_shortcuts =
            (plan.sections.iter()).any(|section| section.kind == SectionKind::Keybindings);
        let writes_shortcuts = plan.shortcuts != self.shortcuts
            || (imports_shortcuts && plan.shortcuts != self.saved_shortcuts);
        let commit = Commit {
            home: self.home,
            settings: plan.settings,
            shortcuts: writes_shortcuts.then_some((self.saved_shortcuts, plan.shortcuts)),
            theme: plan.new_theme,
            announce: self.announce,
        };
        let committed = commit
            .execute(locks)
            .map_err(|error| ImportFailure::commit(&error))?;
        // 메인 스레드가 새 설정을 적용하기 전에 새 테마를 목록에 올린다. 실패해도 설정에 색이 들어 있어 화면은 맞다.
        if new_theme && let Err(error) = tasty_themes::rescan() {
            tracing::warn!(%error, "themes rescan failed after an import");
        }
        Ok(Applied {
            settings: commit.settings,
            committed,
        })
    }

    fn report(&self, plan: &ImportPlan, document_sections: Vec<Value>) -> Value {
        json!({
            "path": match &self.source {
                ImportSource::File(path) => Some(path.display().to_string()),
                ImportSource::Document(_) => None,
            },
            "dry_run": self.dry_run,
            "document_sections": document_sections,
            "sections": plan.sections.iter().map(|section| json!({
                "name": section.kind.name(),
                "changed": section.changed,
                "changes": section.changes,
                "reset": section.reset,
                "default_taken": section.default_taken,
                "defaulted": section.defaulted,
                "plugins_not_installed": not_installed(&section.not_installed),
                "unusable": section.unusable,
            })).collect::<Vec<_>>(),
            "dropped": plan.dropped.iter().map(|value| json!({
                "path": value.path,
                "reason": drop_reason(value.cause),
            })).collect::<Vec<_>>(),
            "plugins_not_installed": not_installed(&plan.not_installed),
            "plugins_adjusted": plan.adjusted.iter().map(|plugin| json!({
                "id": plugin.id,
                "name": self.plugins.0.get(&plugin.id).map(|installed| &installed.name),
                "keys": plugin.keys,
            })).collect::<Vec<_>>(),
            "new_theme": plan.new_theme.as_ref().map(|theme| &theme.id),
            "theme": plan.theme.as_ref().map(|theme| json!({
                "id": theme.id,
                "label": theme.label,
                "new": plan.new_theme.is_some(),
                "clears_edited_colors": theme.clears_edited_colors,
            })),
            "not_applied": [],
            "restart_required": restart_required(&self.settings, &plan.settings),
        })
    }
}

/// 결과에 섹션마다 쓸 값을 더한다. [`differing`]이 견준다.
fn comparable(mut report: Value, plan: &ImportPlan) -> Value {
    for (at, section) in plan.sections.iter().enumerate() {
        report["sections"][at]["written"] = json!(section.written);
    }
    report["new_theme_file"] = json!(plan.new_theme.as_ref().map(|theme| &theme.toml));
    report
}

/// `chosen` 가운데 가져오면 일어날 일이 두 미리보기에서 다른 섹션의 이름.
fn differing(shown: &Value, now: &Value, chosen: &[SectionKind]) -> Vec<&'static str> {
    chosen
        .iter()
        .filter(|kind| decided(shown, **kind) != decided(now, **kind))
        .map(|kind| kind.name())
        .collect()
}

/// 섹션 하나를 가져오면 일어날 일: 목록에 보이는 줄과 쓸 값. 문서가 달라져도 이것이 같으면 같은 가져오기다.
fn decided(report: &Value, kind: SectionKind) -> Value {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let Some(section) = list(&report["sections"])
        .into_iter()
        .find(|section| section["name"] == kind.name())
    else {
        return Value::Null;
    };
    let changed = list(&section["changed"]);
    let restarts = list(&report["restart_required"])
        .iter()
        .any(|path| changed.contains(path));
    let of = |owner: SectionKind, key: &str| (kind == owner).then(|| &report[key]);
    json!({
        "changes": section["changes"],
        "reset": section["reset"],
        "default_taken": section["default_taken"],
        "written": section["written"],
        "plugins_not_installed": section["plugins_not_installed"],
        "unusable": section["unusable"],
        "restarts": restarts,
        "theme": of(SectionKind::Theme, "theme"),
        "new_theme_file": of(SectionKind::Theme, "new_theme_file"),
        "plugins_adjusted": of(SectionKind::PluginSettings, "plugins_adjusted"),
    })
}

fn not_installed(plugins: &[NotInstalledPlugin]) -> Vec<Value> {
    plugins
        .iter()
        .map(|plugin| json!({ "id": plugin.id, "values": plugin.values }))
        .collect()
}

/// 섹션을 읽을 수 없는 이유의 분류.
fn problem(error: &SectionError) -> &'static str {
    match error.problem {
        Problem::UnknownSection => "unknown_section",
        Problem::UnsupportedSchema { found } if found > 0 => "newer_schema",
        _ => "invalid_value",
    }
}

fn drop_reason(cause: DropCause) -> String {
    match cause {
        DropCause::Document(reason) => reason.to_string(),
        DropCause::NotPlaced => "not placed in a bar".to_owned(),
        DropCause::PluginNotInstalled => "the plugin is not installed".to_owned(),
    }
}

/// 적용한 뒤에도 다시 시작해야 바뀌는 값의 경로. 번역은 기동 때 한 번 정한다. 문서에 담기는 다른 값은 적용할 때
/// 또는 새 터미널을 열 때 쓰인다.
fn restart_required(before: &Settings, after: &Settings) -> Vec<&'static str> {
    (before.general.language != after.general.language)
        .then_some("general.language")
        .into_iter()
        .collect()
}

/// 문서의 섹션 목록과 이 기기가 가져올 수 있는 섹션.
struct Listed {
    sections: Vec<Value>,
    available: Vec<SectionKind>,
}

impl Listed {
    fn read(document: &Document, plugins: &Installed, policy: Policy) -> Self {
        let mut out = Self {
            sections: Vec::new(),
            available: Vec::new(),
        };
        for entry in document.list(&desktop_target(current_platform())) {
            let unreadable =
                |error: &SectionError| ("unreadable", Some((problem(error), error.to_string())));
            let (state, error) = match &entry.state {
                SectionState::Available(read) => {
                    match check_plugin_rules(&read.section, plugins, policy) {
                        Ok(()) => {
                            out.available.push(read.section.kind());
                            ("available", None)
                        }
                        Err(error) => unreadable(&error),
                    }
                }
                SectionState::NotOnThisPlatform => ("not_on_this_platform", None),
                SectionState::Unreadable(error) => unreadable(error),
            };
            let (problem, error) = error.unzip();
            out.sections.push(json!({
                "name": entry.name,
                "platform": entry.provenance.platform.as_str(),
                "app_version": entry.provenance.app_version,
                "saved_at": entry.provenance.saved_at.as_str(),
                "state": state,
                "problem": problem,
                "error": error,
            }));
        }
        out
    }
}

/// 상한보다 큰 파일은 상한을 넘는 만큼만 읽고 거절한다. 파이프나 장치는 끝나지 않을 수 있어 열지 않는다.
pub(super) fn read_document(path: &Path) -> Result<Vec<u8>, ImportFailure> {
    let unreadable = |error: std::io::Error| ImportFailure::new("file_unreadable", error);
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(ImportFailure::new(
            "file_unreadable",
            format!("{} is not a file", path.display()),
        ));
    }
    let file = std::fs::File::open(path).map_err(unreadable)?;
    read_limited(file)
}

pub(super) fn read_limited(reader: impl std::io::Read) -> Result<Vec<u8>, ImportFailure> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_DOCUMENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ImportFailure::new("file_unreadable", error))?;
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(ImportFailure::new(
            "too_large",
            format!("the file is larger than {MAX_DOCUMENT_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

/// 테마 폴더에 있는 파일의 id. 읽지 못하는 파일도 이름을 차지한다.
fn theme_files(dir: &Path) -> std::io::Result<BTreeSet<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(error),
    };
    let mut out = BTreeSet::new();
    for entry in entries {
        let path = dir.join_local(entry?.file_name());
        if path
            .extension()
            .is_some_and(|extension| extension == "toml")
            && let Some(stem) = path.file_stem()
        {
            out.insert(stem.to_string_lossy().into_owned());
        }
    }
    Ok(out)
}
