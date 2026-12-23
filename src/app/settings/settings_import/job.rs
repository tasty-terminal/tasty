//! 가져오기 한 번의 작업. 문서를 읽고 계획을 만들어 파일을 바꾼다. file writer 스레드가 실행한다.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_plugin_manifest::{
    SettingsPageContribute, conform_pages, judge_relations, reset_broken_relations,
};
use tasty_settings::Settings;
use tasty_settings_share::doc::{
    Document, DocumentError, ImportError, MAX_DOCUMENT_BYTES, SectionKind, SectionState,
};
use tasty_settings_share::{
    DropCause, ImportPlan, ImportRequest, InstalledPlugins, PlanError, PluginValues, Policy,
    Source, check_plugin_rules, current_platform, desktop_target,
};
use tasty_utils::local_path::LocalPathExt as _;

use super::commit::{Commit, CommitError, Committed};
use super::recovery::{Announce, themes_dir};
use crate::plugin_bridge::setting_value::{plugin_values, stored_setting_value};

/// 접수 때 설치된 플러그인과 그 설정 선언.
#[derive(Debug, Clone, Default)]
pub(crate) struct Installed(pub(crate) BTreeMap<String, InstalledPlugin>);

#[derive(Debug, Clone)]
pub(crate) struct InstalledPlugin {
    /// 매니페스트의 이름.
    pub(crate) name: String,
    pub(crate) pages: Vec<SettingsPageContribute>,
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
}

/// 작업의 입력. 메인 스레드가 만든 값만 담는다.
pub(crate) struct ImportJob {
    pub(crate) path: PathBuf,
    /// 고른 섹션. `None`이면 이 기기가 가져올 수 있는 섹션 전부다.
    pub(crate) sections: Option<Vec<SectionKind>>,
    /// 계획만 만들고 아무것도 바꾸지 않는다.
    pub(crate) dry_run: bool,
    pub(crate) home: PathBuf,
    pub(crate) settings: Settings,
    pub(crate) shortcuts: ShortcutOverrides,
    pub(crate) plugins: Installed,
    pub(crate) policy: Policy,
    /// 앞선 가져오기의 기록을 처리했거나 이번 것을 되돌리지 못했으면 알릴 곳.
    pub(crate) announce: Option<Announce>,
}

/// 끝난 작업.
#[derive(Debug)]
pub(crate) struct ImportOutput {
    /// 요청에 돌려줄 내용.
    pub(crate) report: Value,
    /// 바꾼 파일의 내용. 계획만 만들었으면 `None`이다.
    pub(crate) applied: Option<Applied>,
}

#[derive(Debug)]
pub(crate) struct Applied {
    pub(crate) settings: Settings,
    pub(crate) committed: Committed,
}

/// 가져오지 못한 이유. `reason`은 호출자가 구별하는 값이고 바뀌지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportFailure {
    pub(crate) reason: &'static str,
    pub(crate) message: String,
    /// 문서를 읽었으면 그 섹션의 목록. 어느 섹션을 왜 쓸 수 없는지 담는다.
    pub(crate) document_sections: Option<Vec<Value>>,
}

/// 파일을 되돌리지 못해 결과를 알 수 없다.
pub(crate) const OUTCOME_UNKNOWN: &str = "outcome_unknown";

impl ImportFailure {
    fn new(reason: &'static str, message: impl ToString) -> Self {
        Self {
            reason,
            message: message.to_string(),
            document_sections: None,
        }
    }

    fn document(error: &DocumentError) -> Self {
        let reason = match error {
            DocumentError::TooLarge { .. } => "too_large",
            DocumentError::NewerVersion { .. } => "newer_version",
            _ => "not_a_settings_document",
        };
        Self::new(reason, error)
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
        let reason = match error {
            CommitError::Unchanged(_) => "not_saved",
            CommitError::Unknown(_) => OUTCOME_UNKNOWN,
        };
        Self::new(reason, error.message())
    }
}

impl ImportJob {
    pub(crate) fn run(self) -> Result<ImportOutput, ImportFailure> {
        let bytes = read_document(&self.path)?;
        let document = Document::parse(&bytes).map_err(|e| ImportFailure::document(&e))?;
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
        let chosen = self.sections.clone().unwrap_or(listed.available);
        if chosen.is_empty() {
            return Err(ImportFailure::new(
                "nothing_to_import",
                "the document has no section this app can import",
            ));
        }
        let themes = tasty_themes::rescan()
            .map_err(|error| ImportFailure::new("themes_unreadable", error))?;
        let theme_files = theme_files(&themes_dir(&self.home))
            .map_err(|error| ImportFailure::new("themes_unreadable", error))?;
        let plan = tasty_settings_share::import(&ImportRequest {
            document,
            chosen: &chosen,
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
        .map_err(|error| ImportFailure::plan(&error))?;
        plan.settings
            .validate_runtime()
            .map_err(|error| ImportFailure::new("invalid_settings", error))?;
        let report = self.report(&plan, listed.sections);
        let applied = if self.dry_run {
            None
        } else {
            Some(self.commit(plan)?)
        };
        Ok(ImportOutput { report, applied })
    }

    fn commit(self, plan: ImportPlan) -> Result<Applied, ImportFailure> {
        let new_theme = plan.new_theme.is_some();
        let commit = Commit {
            home: self.home,
            settings: plan.settings,
            shortcuts: (plan.shortcuts != self.shortcuts)
                .then_some((self.shortcuts, plan.shortcuts)),
            theme: plan.new_theme,
            announce: self.announce,
        };
        let committed = commit
            .execute()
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
            "path": self.path.display().to_string(),
            "dry_run": self.dry_run,
            "document_sections": document_sections,
            "sections": plan.sections.iter().map(|section| json!({
                "name": section.kind.name(),
                "changed": section.changed,
                "defaulted": section.defaulted,
            })).collect::<Vec<_>>(),
            "dropped": plan.dropped.iter().map(|value| json!({
                "path": value.path,
                "reason": drop_reason(value.cause),
            })).collect::<Vec<_>>(),
            "plugins_not_installed": plan.not_installed.iter().map(|plugin| json!({
                "id": plugin.id,
                "values": plugin.values,
            })).collect::<Vec<_>>(),
            "plugins_adjusted": plan.adjusted.iter().map(|plugin| json!({
                "id": plugin.id,
                "name": self.plugins.0.get(&plugin.id).map(|installed| &installed.name),
                "keys": plugin.keys,
            })).collect::<Vec<_>>(),
            "new_theme": plan.new_theme.as_ref().map(|theme| &theme.id),
            "not_applied": [],
            "restart_required": restart_required(&self.settings, &plan.settings),
        })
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
            let (state, error) = match &entry.state {
                SectionState::Available(read) => {
                    match check_plugin_rules(&read.section, plugins, policy) {
                        Ok(()) => {
                            out.available.push(read.section.kind());
                            ("available", None)
                        }
                        Err(error) => ("unreadable", Some(error.to_string())),
                    }
                }
                SectionState::NotOnThisPlatform => ("not_on_this_platform", None),
                SectionState::Unreadable(error) => ("unreadable", Some(error.to_string())),
            };
            out.sections.push(json!({
                "name": entry.name,
                "platform": entry.provenance.platform.as_str(),
                "app_version": entry.provenance.app_version,
                "state": state,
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
