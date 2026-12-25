//! 설정 문서 가져오기. 파일은 file writer 스레드가 한 번에 바꾸고, 성공하면 메인 스레드가 새 값을 적용한다.
//!
//! 접수부터 적용까지 새 설정 저장은 큐에 넣지 않고 쥐고 있는다([`SettingsSaves::hold`]). 플러그인 단축키 저장은
//! 같은 순서 있는 작업 줄에 서므로 가져오기가 끝난 뒤의 값 위에 적용된다. 계약은
//! docs/design/systems/storage-contract.md의 "설정 문서 가져오기" 절에 있다.
//!
//! 결과의 플러그인 단축키는 작업이 끝난 콜백에서 바로 옮긴다. 그 뒤에 시작하는 단축키 저장이 새 값을 기준으로 삼는다.
//!
//! [`SettingsSaves::hold`]: crate::app::files::file_writer::SettingsSaves::hold

pub(crate) mod commit;
pub(crate) mod job;
pub(crate) mod recovery;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use tasty_host_plugin::PluginsConfig;
use tasty_host_plugin::command_registry::declared_shortcut;
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_host_plugin::registry_state::shortcut_override_display;
use tasty_settings::Settings;
use tasty_settings::merge::merge_settings_edit;
use tasty_settings_share::Policy;
use tasty_settings_share::doc::{Document, SectionKind};

use crate::app::App;
use crate::app::files::file_writer::command::{CommandDisposition, CommandOutcome, value_bytes};
use crate::app::plugins::plugin_file_lifecycle::{Failure, Reply};
use crate::app::services::AppServices;
use crate::plugin::PluginManager;
use commit::FailedFile;
use job::{Applied, ImportFailure, ImportJob, ImportOutput, Installed, InstalledPlugin};
use recovery::{Announce, Recovery};

pub(crate) use job::OUTCOME_UNKNOWN;
#[cfg(feature = "gui")]
pub(crate) use job::PREVIEW_CHANGED;

/// 가져올 문서가 있는 곳.
#[derive(Clone)]
pub(crate) enum ImportSource {
    File(PathBuf),
    /// 이미 받아 해석한 문서.
    // reason: 저장 칸에서 받는 화면이 GUI에만 있다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    Document(Arc<Document>),
}

impl ImportSource {
    /// 작업이 기다리는 동안 들고 있는 문서의 크기. 파일은 작업이 시작한 뒤에 읽는다.
    fn held_bytes(&self) -> usize {
        match self {
            Self::File(_) => 0,
            Self::Document(document) => document.as_str().len(),
        }
    }
}

/// 가져오기 요청.
pub(crate) struct ImportOptions {
    pub(crate) source: ImportSource,
    /// `None`이면 이 기기가 가져올 수 있는 섹션 전부다.
    pub(crate) sections: Option<Vec<SectionKind>>,
    /// 바뀔 것만 알리고 아무것도 바꾸지 않는다.
    pub(crate) dry_run: bool,
    pub(crate) preview: PreviewUse,
}

/// 가져오기 전에 보인 미리보기와의 관계.
#[derive(Default)]
pub(crate) enum PreviewUse {
    /// 견주지 않는다.
    #[default]
    None,
    /// 결과에 [`Self::Matches`]가 견줄 값을 더한다.
    // reason: 미리보기를 보인 뒤에 가져오는 화면이 GUI에만 있다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    Comparable,
    /// [`Self::Comparable`]로 만든 미리보기. 고른 섹션의 결과가 그때와 다르면 아무것도 바꾸지 않고
    /// [`PREVIEW_CHANGED`]와 새 미리보기로 답한다.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    Matches(Value),
}

/// 진행 중인 가져오기. 한 번에 하나만 받는다.
#[derive(Default)]
pub(crate) struct Imports {
    /// 접수 때 설정. 있으면 진행 중이다.
    base: Option<Box<Settings>>,
    finished: Option<Finished>,
    /// 다른 값은 모두 적용했고 카테고리 초기화의 결과만 기다리는 가져오기.
    #[cfg(feature = "gui")]
    resetting: Option<gui::Resetting>,
    /// 중단된 가져오기를 처리한 결과를 앱 이벤트로 보낸다.
    announce: Option<Announce>,
    /// 받은 이벤트 가운데 마지막 결과.
    recovery: Option<Recovery>,
}

struct Finished {
    result: Result<ImportOutput, Failure>,
    reply: Reply,
}

/// 메모리에 적용할 가져오기 결과.
pub(crate) struct Adopted {
    /// 접수 때 설정.
    #[cfg(feature = "gui")]
    pub(crate) base: Settings,
    /// 가져온 값에 진행 중 들어온 변경을 더한 설정.
    pub(crate) settings: Settings,
    report: Value,
    reply: Reply,
}

impl Adopted {
    /// 메모리에 적용한 뒤 원 요청에 답한다.
    pub(crate) fn finish(self) {
        self.reply.finish(Ok(self.report));
    }
}

/// 진행 중인 가져오기가 있어 받지 않았다.
pub(crate) const BUSY: &str = "busy";
/// 파일 작업 줄이나 저장 큐가 받지 않았다. 가득 찼거나 종료 중이다.
pub(crate) const NOT_ACCEPTED: &str = "not_accepted";
/// 기동이 끝나지 않아 필요한 상태가 없다.
pub(crate) const NOT_READY: &str = "not_ready";

impl App {
    /// 가져오기를 접수한다. `settings`는 지금 적용 중인 설정이다. 결과는 파일을 바꾸고 메모리에 적용한 뒤에 나온다.
    pub(crate) fn start_settings_document_import(
        &mut self,
        settings: &Settings,
        options: ImportOptions,
    ) -> Reply {
        let reply = Reply::default();
        if !options.dry_run && self.settings_import.is_running() {
            reply.finish(Err(failure(
                BUSY,
                "another settings import has not finished".to_owned(),
            )));
            return reply;
        }
        let bytes = value_bytes(settings).saturating_add(options.source.held_bytes());
        let dry_run = options.dry_run;
        if !dry_run {
            self.services.settings_saves_mut().hold();
            self.settings_import.base = Some(Box::new(settings.clone()));
        }
        let (settings, done) = (settings.clone(), reply.clone());
        let queued = self.plugin_files.enqueue_sized(bytes, move |app| {
            app.run_settings_import(settings, options, bytes, done);
        });
        match queued {
            Ok(_) => (self.services.reply_wake())(),
            Err(error) if dry_run => reply.finish(Err(with_reason(error))),
            Err(error) => self
                .settings_import
                .finish(Err(with_reason(error)), reply.clone()),
        }
        reply
    }

    fn run_settings_import(
        &mut self,
        settings: Settings,
        options: ImportOptions,
        bytes: usize,
        reply: Reply,
    ) {
        let dry_run = options.dry_run;
        let finish = move |app: &mut App, result: Result<ImportOutput, Failure>| {
            let mut result = result.map_err(with_reason);
            if dry_run {
                reply.finish(result.map(|output| output.report));
                return;
            }
            let written = result
                .as_mut()
                .ok()
                .and_then(|output| output.applied.as_mut());
            if let Some(config) = written.and_then(|applied| applied.committed.plugins.take())
                && let Some(manager) = app.plugin_manager.as_mut()
            {
                adopt_plugin_config(manager, config);
                #[cfg(feature = "gui")]
                app.plugin_files.forget_every_failed_shortcut();
            }
            app.settings_import.finish(result, reply);
        };
        let job = match self.import_job(settings, options) {
            Ok(job) => job,
            Err(error) => return finish(self, Err(error)),
        };
        self.run_plugin_file(
            (bytes, 0),
            move || job.run(),
            weigh,
            classify,
            move |app, result| {
                let result = result.and_then(|output| output.map_err(import_failure));
                finish(app, result);
            },
        );
    }

    /// 앞선 플러그인 파일 작업이 끝난 뒤의 단축키로 작업을 만든다.
    fn import_job(&self, settings: Settings, options: ImportOptions) -> Result<ImportJob, Failure> {
        let manager = self
            .plugin_manager
            .as_ref()
            .ok_or_else(|| failure(NOT_READY, "plugin manager not initialized".to_owned()))?;
        let home = tasty_utils::path::tasty_home()
            .ok_or_else(|| failure(NOT_READY, "the Tasty home folder is unknown".to_owned()))?;
        Ok(ImportJob {
            source: options.source,
            sections: options.sections,
            dry_run: options.dry_run,
            preview: options.preview,
            home,
            settings,
            shortcuts: manager.config.shortcut_overrides().clone(),
            saved_shortcuts: manager.config.saved_shortcut_overrides(),
            plugins: Installed(
                manager
                    .packages()
                    .iter()
                    .map(|package| {
                        let manifest = &package.manifest;
                        let plugin = InstalledPlugin {
                            name: manifest.name.clone(),
                            pages: manifest.contributes.settings_pages.clone(),
                            commands: (manifest.contributes.commands.iter())
                                .map(|decl| (decl.id.clone(), declared_shortcut(decl)))
                                .collect(),
                        };
                        (manifest.id.clone(), plugin)
                    })
                    .collect(),
            ),
            policy: Policy::APP,
            announce: self.settings_import.announce.clone(),
        })
    }

    /// 끝난 가져오기가 있으면 디스크의 새 값을 관측값·플러그인 설정·저장 기록에 옮기고, 메모리에 적용할 설정을
    /// 돌려준다. 실패했으면 쥐고 있던 저장을 넣고 원 요청에 답한다. `current`는 지금 적용 중인 설정이다.
    pub(crate) fn take_finished_import(
        &mut self,
        current: impl FnOnce(&App) -> Option<Settings>,
    ) -> Option<Adopted> {
        let Finished { result, reply } = self.settings_import.finished.take()?;
        let base = *self
            .settings_import
            .base
            .take()
            .expect("a finished import kept its admission settings");
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                self.services.settings_saves_mut().release();
                reply.finish(Err(error));
                return None;
            }
        };
        let applied = output.applied.expect("only a dry run changes nothing");
        let current = current(self).unwrap_or_else(|| base.clone());
        let settings = adopt(&mut self.services, &base, &current, applied);
        Some(Adopted {
            #[cfg(feature = "gui")]
            base,
            settings,
            report: output.report,
            reply,
        })
    }
}

impl Imports {
    /// `announce`로 이벤트를 보내는 상태. 기동 때 처리한 기록이 있으면 바로 보낸다.
    pub(crate) fn announcing(announce: Announce) -> Self {
        Self::announcing_from(announce, recovery::at_startup())
    }

    pub(crate) fn announcing_from(announce: Announce, at_startup: Option<&Recovery>) -> Self {
        if let Some(recovery) = at_startup {
            announce(recovery.clone());
        }
        Self {
            announce: Some(announce),
            ..Self::default()
        }
    }

    /// 앱 이벤트로 받은 결과를 남긴다.
    pub(crate) fn note_recovery(&mut self, recovery: Recovery) {
        self.recovery = Some(recovery);
    }

    /// 중단된 가져오기를 마지막으로 처리한 결과. 아직 이벤트를 받기 전이면 기동 때의 결과다.
    pub(crate) fn recovery(&self) -> Option<&Recovery> {
        self.recovery.as_ref().or_else(|| recovery::at_startup())
    }

    pub(crate) fn is_running(&self) -> bool {
        #[cfg(feature = "gui")]
        if self.resetting.is_some() {
            return true;
        }
        self.base.is_some()
    }

    fn finish(&mut self, result: Result<ImportOutput, Failure>, reply: Reply) {
        self.finished = Some(Finished { result, reply });
    }
}

/// 이유 없이 온 실패에 이유를 붙인다. 작업에 들어가기 전에 거절됐거나 결과를 잃은 것이다.
fn with_reason(mut error: Failure) -> Failure {
    if error.details["reason"].is_null() {
        let unknown = error.outcome_unknown();
        if !error.details.is_object() {
            error.details = json!({});
        }
        error.details["reason"] = json!(if unknown {
            OUTCOME_UNKNOWN
        } else {
            NOT_ACCEPTED
        });
    }
    error
}

fn import_failure(error: ImportFailure) -> Failure {
    let mut out = failure(error.reason, error.message);
    if let Some(mut preview) = error.preview {
        preview["reason"] = json!(error.reason);
        out.details = preview;
    }
    if let Some(sections) = error.document_sections {
        out.details["document_sections"] = Value::Array(sections);
    }
    if error.not_toml {
        out.details["not_toml"] = json!(true);
    }
    match error.file {
        Some(FailedFile::Replaced(name)) => out.details["file"] = json!(name),
        Some(FailedFile::NotOpened(path)) => {
            out.details["not_opened"] = json!(path.display().to_string());
        }
        None => {}
    }
    out
}

fn failure(reason: &'static str, message: String) -> Failure {
    let mut failure = Failure::before(message);
    failure.details = json!({ "reason": reason });
    if reason == OUTCOME_UNKNOWN {
        failure.saved = None;
    }
    failure
}

fn weigh(result: &Result<ImportOutput, ImportFailure>) -> usize {
    match result {
        Ok(output) => value_bytes(&output.report).saturating_add(
            output
                .applied
                .as_ref()
                .map_or(0, |applied| value_bytes(&applied.settings)),
        ),
        Err(error) => error
            .message
            .len()
            .saturating_add(value_bytes(&error.document_sections))
            .saturating_add(value_bytes(&error.preview)),
    }
}

fn classify(result: &Result<ImportOutput, ImportFailure>) -> CommandDisposition {
    CommandDisposition {
        outcome: match result {
            Ok(_) => CommandOutcome::KnownSuccess,
            Err(error) if error.reason == OUTCOME_UNKNOWN => CommandOutcome::Unknown,
            Err(_) => CommandOutcome::KnownFailure,
        },
        partial: false,
    }
}

fn adopt(
    services: &mut AppServices,
    base: &Settings,
    current: &Settings,
    applied: Applied,
) -> Settings {
    let Applied {
        settings: imported,
        committed,
    } = applied;
    if let Some(path) = Settings::config_path()
        && let Err(error) = imported.observe_replacement(&path, &committed.settings)
    {
        tracing::error!(%error, "the imported settings file could not be observed; later saves will be refused");
    }
    let saves = services.settings_saves_mut();
    saves.seed_plugin_baseline(&current.plugin_settings);
    // 진행 중 들어온 변경은 메모리에 이미 적용됐고 저장만 기다린다. 그 변경만 새 값 위에 다시 올린다.
    let settings = if saves.is_holding_saves() {
        merge_settings_edit(base, current, &imported).settings
    } else {
        imported.clone()
    };
    saves.adopt_written(imported, &settings);
    settings
}

fn adopt_plugin_config(manager: &mut PluginManager, config: PluginsConfig) {
    let before = manager.config.shortcut_overrides().clone();
    manager.config = config;
    let changes = shortcut_changes(&before, manager.config.shortcut_overrides());
    emit_shortcut_changes(manager, changes);
}

/// 플러그인 명령 단축키 하나의 변경: 플러그인, 명령, 새 표시, 이전 표시.
pub(crate) type ShortcutChange = (String, String, Option<String>, Option<String>);

/// 저장한 상태가 달라진 명령마다의 변경. 바꾸지 않은 것과 쓰지 않게 한 것은 표시가 같아도 다른 상태다.
fn shortcut_changes(before: &ShortcutOverrides, after: &ShortcutOverrides) -> Vec<ShortcutChange> {
    let keys: std::collections::BTreeSet<(&String, &String)> = [before, after]
        .into_iter()
        .flat_map(|side| {
            side.iter()
                .flat_map(|(id, commands)| commands.keys().map(move |command| (id, command)))
        })
        .collect();
    keys.into_iter()
        .filter_map(|(id, command)| {
            let [before, after] =
                [before, after].map(|side| side.get(id).and_then(|commands| commands.get(command)));
            (before != after).then(|| {
                (
                    id.clone(),
                    command.clone(),
                    shortcut_override_display(after),
                    shortcut_override_display(before),
                )
            })
        })
        .collect()
}

/// 저장한 단축키 변경마다 `command.shortcut_changed`를 한 번 보낸다.
pub(crate) fn emit_shortcut_changes(manager: &mut PluginManager, changes: Vec<ShortcutChange>) {
    use tasty_plugin_protocol::EventScope;
    use tasty_plugin_protocol::events::payloads::CommandShortcutChanged;
    for (plugin_id, command_id, shortcut, prev_shortcut) in changes {
        let payload = CommandShortcutChanged {
            plugin_id,
            command_id,
            shortcut,
            prev_shortcut,
        };
        manager.emit_host_event("command.shortcut_changed", &payload, EventScope::System);
    }
}

#[cfg(feature = "gui")]
mod gui;

#[cfg(test)]
mod tests;
