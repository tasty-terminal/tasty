//! 설정 창을 닫지 않는 저장과 그 뒤의 내보내기·가져오기를 실제 창, 파일 writer, journal로 잰다. 파일의 참여 잠금을
//! 쥐어 저장을 늦추고, 파일의 자리에 폴더를 두어 저장을 실패시킨다. 창을 만드는 데 X11 디스플레이가 필요하고 winit
//! `EventLoop`는 프로세스에 하나뿐이라 시험마다 새 프로세스에서 혼자 돈다.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tasty_ui_widgets::{ShareExportCause, ShareFileError, ShareNotice};
use tasty_utils::local_path::LocalPathExt as _;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use super::*;
use crate::app::hub_account::SlotMake;
use crate::app::journal::settings_conform_pending_tests::{parked_app, parked_settings};
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID, gui};
use crate::app::settings::settings_slot_save::SlotMaking;
use crate::plugin::registry_state::ShortcutOverride;
use crate::runtime::engine::registries::file_rules::FileRules;
use crate::settings::Settings;
use crate::settings_ui::ShareNext;
use crate::test_support::rerun_alone;

pub(crate) struct Rig<'a> {
    pub(crate) app: &'a mut App,
    pub(crate) home: PathBuf,
    active: &'a ActiveEventLoop,
}

/// 카테고리가 켜진 journal 엔진 하나와 설정 창이 있는 앱으로 `body`를 부른다.
pub(crate) fn with_window(body: impl FnOnce(&mut Rig<'_>)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let mut event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app(&event_loop);
    // 엔진이 이 스레드에 세운 홈 대신 설정을 저장하는 홈을 본다.
    tasty_utils::path::push_home_override(home.clone());
    let mut manager = gui::manager(&app);
    // 가져오기는 설치된 플러그인의 단축키만 바꾼다.
    manager.install_packages_for_test(vec![tasty_plugin_manifest::PluginPackage {
        dir: home.join_local("plugins"),
        manifest: probe_manifest(),
    }]);
    manager.command_registry.register_plugin(&probe_manifest());
    app.plugin_manager = Some(manager);
    let registries = &mut app.services.registries;
    let rules = FileRules::load(
        &home.join_local("file-handlers.toml"),
        &registries.file_format,
        &registries.file_handler,
    );
    registries.file_rules = Some(std::sync::Arc::new(rules));
    let sink = app.services.file_snapshot_sink().expect("file writer");
    let rules = app.services.registries.file_rules.as_ref();
    rules.expect("rules").install_sink(sink);
    // 저장된 설정에서 시작한다. 첫 저장이 파일을 만들고 관측값을 세운다.
    let settings = parked_settings(&app);
    app.cascade_settings_updated(settings, &crate::intent::IntentOrigin::System, None);
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else {
            return;
        };
        let mut rig = Rig {
            app: &mut app,
            home: home.clone(),
            active,
        };
        rig.until("the first save", |app| {
            app.services.settings_saves_mut().pending() == 0
        });
        rig.open();
        body(&mut rig);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
    tasty_utils::path::pop_home_override();
}

/// 단축키를 고칠 수 있는 명령 `probe` 하나를 선언한 플러그인.
fn probe_manifest() -> tasty_plugin_manifest::Manifest {
    let text = format!(
        r#"
            manifest_version = 1
            id = "{ID}"
            name = "Probe"
            version = "0.1.0"
            api_version = "1"
            [entry]
            type = "process"
            command = "probe"
            [[contributes.commands]]
            id = "probe"
            title_i18n_key = "probe.title"
        "#
    );
    toml::from_str(&text).expect("manifest")
}

impl Rig<'_> {
    pub(crate) fn open(&mut self) {
        self.app.open_settings_modal(self.active);
        self.view().draw_for_test();
    }

    pub(crate) fn window(&self) -> WindowId {
        self.app
            .view
            .active_modal_id()
            .expect("the settings window")
    }

    pub(crate) fn view(&mut self) -> &mut SettingsView {
        let id = self.window();
        self.app.settings_view_mut(id).expect("a SettingsView")
    }

    /// 창이 이 프레임에 누른 것을 이어 가고, 낸 부탁을 앱이 받는다.
    fn frame(&mut self) {
        self.view().share_frame_for_test();
        let id = self.window();
        self.app.process_settings_share_requests(id);
    }

    /// 저장하지 않은 편집을 저장하고 `next`를 하겠다고 답한다.
    pub(crate) fn save_then(&mut self, next: ShareNext) {
        self.view().answer_save_for_test(next);
        self.frame();
    }

    /// 저장하지 않은 편집이 없을 때 `next`를 한다.
    pub(crate) fn share(&mut self, next: ShareNext) {
        self.view().press_share_for_test(next);
        self.frame();
    }

    pub(crate) fn turn(app: &mut App) {
        app.poll_journal_application();
        app.collect_plugin_file_shutdown();
    }

    pub(crate) fn until(&mut self, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self.app) {
            assert!(Instant::now() < end, "{what} did not finish");
            Self::turn(self.app);
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
    }

    fn settle(&mut self) {
        self.until("a request", |app| {
            app.state.window_saves.is_empty() && app.state.settings_share.is_empty()
        });
        self.frame();
    }

    /// 끝나지 않아야 하는 동안 메인 루프를 여러 번 돈다.
    pub(crate) fn hold_on(&mut self) {
        for _ in 0..30 {
            Self::turn(self.app);
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
        self.frame();
    }

    pub(crate) fn edit_language(&mut self, language: &str) {
        self.view().draft_for_test().general.language = language.to_owned();
    }

    /// 질문이 저장하지 못했다고 말하는 동안, 일부만 저장했을 때의 남은 편집의 이름.
    fn left(&mut self) -> Option<Vec<String>> {
        let share = self.view().share_for_test();
        share.left_for_test().map(<[String]>::to_vec)
    }

    pub(crate) fn edit_shortcut(&mut self, key: &str) {
        let command = (ID.to_owned(), "probe".to_owned());
        let drafts = &mut self.view().edits_for_test().plugin_shortcuts_draft;
        drafts.insert(command, Some(shortcut(key)));
    }

    fn edit_extension(&mut self, extension: &str) {
        let order = vec![crate::file::format::DetectorId::new("markdown")];
        let draft = [(extension.to_owned(), order)].into_iter().collect();
        self.view().edits_for_test().extension_priority_draft = Some(draft);
    }

    pub(crate) fn saved_language(&self) -> String {
        let text = std::fs::read_to_string(self.home.join_local("config.toml")).expect("config");
        let saved: Settings = toml::from_str(&text).expect("settings");
        saved.general.language
    }

    pub(crate) fn saved_shortcut(&self) -> Option<ShortcutOverride> {
        let path = self.home.join_local("plugins.toml");
        let config = tasty_host_plugin::PluginsConfig::load_from(path);
        config.shortcut_override(ID, "probe").cloned()
    }

    /// 지금 쓰는 단축키.
    pub(crate) fn live_shortcut(&self) -> Option<ShortcutOverride> {
        let manager = self.app.plugin_manager.as_ref().expect("manager");
        manager.config.shortcut_override(ID, "probe").cloned()
    }

    /// 단축키를 창 아래의 저장으로 저장하고 창을 다시 연다.
    pub(crate) fn save_shortcut(&mut self, key: &str) {
        self.edit_shortcut(key);
        self.view().press_footer_for_test(true);
        self.app.close_active_modal();
        self.until("the shortcut save", |app| app.plugin_files_pending() == 0);
        self.open();
    }

    /// 저장에 실패해 이번 실행에만 적용된 단축키를 만든다.
    pub(crate) fn apply_shortcut_unsaved(&mut self, key: &str) {
        let before = self.saved_shortcut();
        let blocked = Blocked::new(self.home.join_local("plugins.toml"));
        self.save_shortcut(key);
        drop(blocked);
        Self::turn(self.app);
        assert_eq!(self.live_shortcut(), Some(shortcut(key)));
        assert_eq!(self.saved_shortcut(), before);
    }

    /// 지금 쓰는 단축키만 담은 문서를 만든다.
    pub(crate) fn export_shortcuts(&mut self, path: &Path) {
        let request = ShareRequest::Export {
            ticket: 1,
            target: SaveTarget {
                path: path.to_owned(),
                overwrite: false,
            },
            sections: vec![SectionKind::Keybindings],
        };
        let id = self.window();
        self.app.start_share(id, request);
        self.settle();
        assert!(path.exists());
    }

    pub(crate) fn import_shortcuts(&mut self, path: &Path) {
        let options = crate::app::settings::settings_import::ImportOptions {
            source: ImportSource::File(path.to_owned()),
            sections: Some(vec![SectionKind::Keybindings]),
            dry_run: false,
            preview: Default::default(),
        };
        let settings = parked_settings(self.app);
        let reply = self.app.start_settings_document_import(&settings, options);
        let mut result = None;
        self.until("the import", |_| {
            result = reply.poll();
            result.is_some()
        });
        result.expect("a result").expect("imported");
    }

    pub(crate) fn close(&mut self) {
        self.view().press_footer_for_test(false);
        self.app.close_active_modal();
    }

    /// 창이 저장된 값으로 아는 단축키.
    fn window_shortcut(&mut self) -> Option<ShortcutOverride> {
        let rows = &self.view().edits_for_test().plugin_shortcuts.rows;
        let own = rows
            .iter()
            .find(|row| row.plugin_id == ID && row.command_id == "probe");
        own.expect("the registered command")
            .current_override
            .clone()
    }

    /// 앞선 설정 변경을 기다리는 가져오기를 둔다.
    pub(crate) fn hold_import(&mut self, ticket: u64, preview: Value) {
        let request = ShareRequest::Import {
            ticket,
            from: ImportFrom::File(self.home.join_local("document.toml")),
            sections: vec![SectionKind::Overlay],
            preview,
        };
        let job = ShareJob {
            window: self.window(),
            ticket,
            work: request.work(),
            pending: Pending::Held(request),
        };
        self.app.state.settings_share.push(job);
    }

    pub(crate) fn export_to(&self, name: &str) -> (PathBuf, ShareNext) {
        let path = self.home.join_local(name);
        let target = SaveTarget {
            path: path.clone(),
            overwrite: false,
        };
        (path, ShareNext::Write(target))
    }
}

pub(crate) fn shortcut(key: &str) -> ShortcutOverride {
    ShortcutOverride::Key {
        value: vec![key.to_owned()],
    }
}

/// 파일의 자리에 폴더를 두어 저장이 실패하게 한다. 돌려준 값을 버리면 원래 파일로 되돌린다.
struct Blocked(PathBuf);

impl Blocked {
    fn new(path: PathBuf) -> Self {
        if path.exists() {
            std::fs::rename(&path, path.with_extension("kept")).expect("keep");
        }
        std::fs::create_dir(&path).expect("block");
        Self(path)
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        std::fs::remove_dir(&self.0).expect("unblock");
        let kept = self.0.with_extension("kept");
        if kept.exists() {
            std::fs::rename(kept, &self.0).expect("restore");
        }
    }
}

fn lock(path: &Path) -> tasty_utils::file_replace::WriteLock {
    tasty_utils::file_replace::lock(path).expect("lock")
}

/// 저장이 디스크에 끝나기 전에는 다음 일을 시작하지 않고 편집도 편집으로 남는다. 끝나면 창의 단축키도 저장된
/// 값이다.
#[test]
fn the_next_step_waits_until_the_edits_are_on_disk() {
    if rerun_alone(
        module_path!(),
        "the_next_step_waits_until_the_edits_are_on_disk",
    ) {
        return;
    }
    with_window(|rig| {
        for file in ["config.toml", "plugins.toml"] {
            let key = format!("ctrl+alt+{}", file.len());
            rig.edit_language(if file == "config.toml" { "ko" } else { "ja" });
            rig.edit_shortcut(&key);
            let held = lock(&rig.home.join_local(file));
            rig.save_then(ShareNext::ChooseSource);
            rig.hold_on();
            assert!(rig.view().edited_for_test(), "{file}");
            assert!(
                !rig.view().edits_for_test().chooses_a_file_for_test(),
                "{file}"
            );
            // 기다리는 동안의 누름은 받지 않는다.
            rig.view().press_share_for_test(ShareNext::ChooseSource);
            rig.frame();
            assert!(rig.view().share_for_test().asks_for_test(), "{file}");
            assert!(
                !rig.view().edits_for_test().chooses_a_file_for_test(),
                "{file}"
            );
            drop(held);
            rig.settle();
            assert!(!rig.view().edited_for_test(), "{file}");
            assert!(
                rig.view().edits_for_test().chooses_a_file_for_test(),
                "{file}"
            );
            assert_eq!(rig.saved_shortcut(), Some(shortcut(&key)));
            assert_eq!(rig.window_shortcut(), Some(shortcut(&key)));
            rig.view().edits_for_test().close_chooser_for_test();
        }
        assert_eq!(rig.saved_language(), "ja");
    });
}

/// 저장하지 못한 편집은 적용하지 않은 채 편집으로 남고 다음 일로 가지 않는다. 설정을 저장하지 못하면 모두 남고, 그 뒤의
/// 파일 하나를 저장하지 못하면 그 편집만 남는다. 까닭이 사라지면 남은 것만 다시 저장하고 이어 간다.
#[test]
fn only_what_was_not_saved_stays_an_edit() {
    if rerun_alone(module_path!(), "only_what_was_not_saved_stays_an_edit") {
        return;
    }
    with_window(|rig| {
        for (at, file) in ["config.toml", "plugins.toml", "file-handlers.toml"]
            .into_iter()
            .enumerate()
        {
            let key = format!("ctrl+alt+{at}");
            let language = ["ko", "ja", "en"][at];
            rig.edit_language(language);
            rig.edit_shortcut(&key);
            rig.edit_extension(&format!("zzz{at}"));
            rig.view()
                .edits_for_test()
                .add_setup_install_for_test("com.example.none");
            let blocked = Blocked::new(rig.home.join_local(file));
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert!(rig.view().edited_for_test(), "{file}");
            assert!(
                !rig.view().edits_for_test().chooses_a_file_for_test(),
                "{file}"
            );
            let view = rig.view();
            let opened = view.opened_settings().general.language.clone();
            let left = view.draft_for_test().general.language != opened;
            let settings_failed = file == "config.toml";
            assert_eq!(left, settings_failed, "{file}");
            assert_eq!(view.draft_for_test().general.language, language);
            let edits = view.edits_for_test();
            assert_eq!(
                edits.plugin_shortcuts_draft.is_empty(),
                !settings_failed && file != "plugins.toml",
                "{file}"
            );
            assert_eq!(
                edits.extension_priority_draft.is_none(),
                !settings_failed && file != "file-handlers.toml",
                "{file}"
            );
            assert_eq!(
                edits.setup_installs_for_test().is_empty(),
                !settings_failed,
                "{file}"
            );
            let left: &[&str] = [
                &[][..],
                &["settings.share.part_plugin_shortcuts"],
                &["settings.file_handler.sub.extension_mapping"],
            ][at];
            assert_eq!(rig.left(), Some(names(left)), "{file}");
            let applied = parked_settings(rig.app).general.language == language;
            assert_eq!(applied, !settings_failed, "{file}");
            drop(blocked);
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert!(!rig.view().edited_for_test(), "{file}");
            assert!(
                rig.view().edits_for_test().chooses_a_file_for_test(),
                "{file}"
            );
            assert_eq!(rig.saved_language(), language);
            assert_eq!(rig.saved_shortcut(), Some(shortcut(&key)));
            rig.view().edits_for_test().close_chooser_for_test();
        }
        let rules = std::fs::read_to_string(rig.home.join_local("file-handlers.toml"));
        assert!(rules.expect("rules").contains("zzz2"));
    });
}

/// 설정 탭의 하위 페이지 이름들.
fn names(keys: &[&str]) -> Vec<String> {
    keys.iter()
        .map(|key| crate::i18n::t(key).to_owned())
        .collect()
}

/// 파일 하나에 저장되는 편집도 실제로 고친 페이지의 이름만 말한다. 일부만 저장했는지는 이번에 누른 저장에서 편집이 있던
/// 것만 세어 정한다.
#[test]
fn only_edited_parts_are_named_and_counted() {
    if rerun_alone(module_path!(), "only_edited_parts_are_named_and_counted") {
        return;
    }
    const EXTENSIONS: &str = "settings.file_handler.sub.extension_mapping";
    const DETECTORS: &str = "settings.file_handler.sub.detectors";
    with_window(|rig| {
        for (at, (extension, detector, left)) in [
            (true, false, &[EXTENSIONS][..]),
            (false, true, &[DETECTORS]),
            (true, true, &[EXTENSIONS, DETECTORS]),
        ]
        .into_iter()
        .enumerate()
        {
            let blocked = Blocked::new(rig.home.join_local("file-handlers.toml"));
            if extension {
                rig.edit_extension(&format!("zzz{at}"));
            }
            if detector {
                rig.view()
                    .edits_for_test()
                    .disable_detector_for_test("markdown");
            }
            // 다른 편집이 없으면 하나도 저장하지 못한 것이다.
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert_eq!(rig.left(), Some(Vec::new()), "{at}");
            rig.edit_language(["ko", "ja", "en"][at]);
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert_eq!(rig.left(), Some(names(left)), "{at}");
            // 앞에서 저장한 설정은 이번에 저장한 것이 아니다.
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert_eq!(rig.left(), Some(Vec::new()), "{at}");
            drop(blocked);
            rig.save_then(ShareNext::ChooseSource);
            rig.settle();
            assert_eq!(rig.left(), None, "{at}");
            assert!(!rig.view().edited_for_test(), "{at}");
            rig.view().edits_for_test().close_chooser_for_test();
        }
    });
}

/// 질문의 원문 줄은 한 줄로 잘린다. 어느 파일을 저장하지 못했든 파일 경로 없이 까닭만 보인다.
#[cfg(unix)]
#[test]
fn the_question_shows_the_cause_without_the_path() {
    if rerun_alone(
        module_path!(),
        "the_question_shows_the_cause_without_the_path",
    ) {
        return;
    }
    let is_a_directory = std::io::Error::from_raw_os_error(libc::EISDIR).to_string();
    let dangling = "the file is a link to a file that does not exist";
    with_window(|rig| {
        crate::hook_handler::global()
            .install_user_config(&rig.home.join_local("hook-handlers.toml"));
        let files = [
            "config.toml",
            "plugins.toml",
            "file-handlers.toml",
            "hook-handlers.toml",
        ];
        for (at, file) in files.into_iter().enumerate() {
            let path = rig.home.join_local(file);
            for (link, cause) in [(false, is_a_directory.as_str()), (true, dangling)] {
                let now = rig.saved_language();
                rig.edit_language(if now == "ko" { "ja" } else { "ko" });
                match at {
                    0 => {}
                    1 => rig.edit_shortcut(&format!("ctrl+alt+{}", usize::from(link))),
                    2 => rig.edit_extension(&format!("zzz{link}")),
                    _ => rig
                        .view()
                        .edits_for_test()
                        .disable_hook_for_test(&format!("user/probe{link}")),
                }
                let blocked = Blocked::new(path.clone());
                if link {
                    std::fs::remove_dir(&path).expect("make room");
                    std::os::unix::fs::symlink(rig.home.join_local("gone/away"), &path)
                        .expect("link");
                }
                rig.save_then(ShareNext::ChooseSource);
                rig.settle();
                let words = rig.view().share_for_test().failure_words_for_test();
                assert_eq!(words, Some(cause), "{file} {link}");
                if link {
                    std::fs::remove_file(&path).expect("unlink");
                    std::fs::create_dir(&path).expect("block again");
                }
                drop(blocked);
                rig.save_then(ShareNext::ChooseSource);
                rig.settle();
                assert!(!rig.view().edited_for_test(), "{file} {link}");
                rig.view().edits_for_test().close_chooser_for_test();
            }
        }
    });
}

/// 저장할 내용을 만들지 못한 파일은 종료할 때도 다시 저장하지 않는다. 창이 닫힌 뒤에는 다시 시도한다고 말하지 않는다.
#[test]
fn a_file_with_nothing_to_save_again_is_not_promised_a_retry() {
    if rerun_alone(
        module_path!(),
        "a_file_with_nothing_to_save_again_is_not_promised_a_retry",
    ) {
        return;
    }
    use crate::app::settings::settings_change::test_support::capture_logs;
    with_window(|rig| {
        assert!(crate::hook_handler::global().file_status().is_none());
        for shortcut_fails in [false, true] {
            rig.view()
                .edits_for_test()
                .disable_hook_for_test("user/probe");
            let blocked = shortcut_fails.then(|| {
                rig.edit_shortcut("ctrl+alt+9");
                Blocked::new(rig.home.join_local("plugins.toml"))
            });
            let log = capture_logs(|| {
                rig.save_then(ShareNext::ChooseSource);
                rig.close();
                rig.until("the save", |app| app.state.window_saves.is_empty());
                Rig::turn(rig.app);
            });
            assert_eq!(
                not_saved_notices(&log),
                usize::from(shortcut_fails),
                "{log}"
            );
            assert_eq!(
                log.matches("file snapshot was not saved").count(),
                1,
                "{log}"
            );
            drop(blocked);
            rig.open();
        }
    });
}

/// 저장하고 이어지는 내보내기는 방금 저장한 설정과 단축키를 담는다. 기다리는 동안 다시 고친 것은 편집으로 남고, 그
/// 편집을 묻기 전에는 이어 가지 않는다.
#[test]
fn an_export_after_the_save_holds_the_saved_values() {
    if rerun_alone(
        module_path!(),
        "an_export_after_the_save_holds_the_saved_values",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+7");
        rig.view().share_for_test().select_every_section_for_test();
        let (path, write) = rig.export_to("out.toml");
        let held = lock(&rig.home.join_local("plugins.toml"));
        rig.save_then(write);
        rig.hold_on();
        assert!(!path.exists());
        drop(held);
        rig.settle();
        rig.settle();
        let text = std::fs::read_to_string(&path).expect("the export");
        assert!(text.contains("ctrl+alt+7"), "{text}");
        assert!(text.contains("\"ko\""), "{text}");

        rig.edit_language("ja");
        let (path, write) = rig.export_to("later.toml");
        let held = lock(&rig.home.join_local("config.toml"));
        rig.save_then(write);
        rig.hold_on();
        rig.view().draft_for_test().appearance.ligatures ^= true;
        drop(held);
        rig.settle();
        assert_eq!(rig.saved_language(), "ja");
        assert!(rig.view().edited_for_test() && rig.view().share_for_test().asks_for_test());
        assert_eq!(rig.view().opened_settings().general.language, "ja");
        rig.hold_on();
        assert!(!path.exists());
    });
}

/// 구조 변경과 함께 적용되기를 기다리는 설정이 있으면 내보내기도 가져오기도 저장 칸에 저장할 문서도 그 뒤의 값으로 한다.
#[test]
fn sharing_waits_for_settings_that_wait_for_the_structure() {
    if rerun_alone(
        module_path!(),
        "sharing_waits_for_settings_that_wait_for_the_structure",
    ) {
        return;
    }
    with_window(|rig| {
        let turn_off = |rig: &mut Rig<'_>, off: bool, ms: u64| {
            let mut next = parked_settings(rig.app);
            next.general.workspace_categories_enabled = !off;
            next.overlay.toast_duration_ms = ms as _;
            let origin = crate::intent::IntentOrigin::System;
            rig.app.cascade_settings_updated(next, &origin, None);
            assert_eq!(rig.app.journal.has_pending_settings(), off);
        };
        let ticket = 7;
        let sections = vec![SectionKind::Overlay];
        let id = rig.window();
        turn_off(rig, true, 4_000);
        let path = rig.home.join_local("held.toml");
        let request = ShareRequest::Export {
            ticket,
            target: SaveTarget {
                path: path.clone(),
                overwrite: false,
            },
            sections: sections.clone(),
        };
        rig.app.start_share(id, request);
        assert!(matches!(
            rig.app.state.settings_share[..],
            [ShareJob {
                pending: Pending::Held(_),
                ..
            }]
        ));
        let make = SlotMake {
            number: 1,
            document: None,
            mode: tasty_ui_widgets::HubSaveMode::New,
            sections: sections.clone(),
            device_name: None,
            slot_name: None,
        };
        rig.app.state.slot_makes.push(SlotMaking::Held(make));
        let held = |app: &App| matches!(app.state.slot_makes[..], [SlotMaking::Held(_)]);
        rig.app.poll_slot_makes();
        assert!(held(rig.app));
        rig.settle();
        rig.until("the document", |app| {
            app.poll_slot_makes();
            app.state.slot_makes.is_empty()
        });
        let text = std::fs::read_to_string(&path).expect("the export");
        assert!(text.contains("toast_duration_ms = 4000"), "{text}");

        turn_off(rig, false, 5_000);
        turn_off(rig, true, 6_000);
        rig.app.start_share(
            id,
            ShareRequest::Import {
                ticket,
                from: ImportFrom::File(path),
                sections,
                preview: Value::Null,
            },
        );
        assert!(matches!(
            rig.app.state.settings_share[..],
            [ShareJob {
                pending: Pending::Held(_),
                ..
            }]
        ));
        rig.settle();
        let now = parked_settings(rig.app);
        assert!(!now.general.workspace_categories_enabled);
        assert_eq!(now.overlay.toast_duration_ms, 6_000);
    });
}

/// 저장하지 못한 편집을 버리면 파일에도 지금 설정에도 남지 않는다.
#[test]
fn edits_discarded_after_a_failed_save_change_nothing() {
    if rerun_alone(
        module_path!(),
        "edits_discarded_after_a_failed_save_change_nothing",
    ) {
        return;
    }
    with_window(|rig| {
        let before = (rig.saved_language(), rig.saved_shortcut());
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+6");
        let blocked = Blocked::new(rig.home.join_local("config.toml"));
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        drop(blocked);
        rig.view().share_for_test().discard_for_test();
        rig.frame();
        assert!(!rig.view().edited_for_test());
        assert!(rig.view().edits_for_test().chooses_a_file_for_test());
        rig.hold_on();
        assert_eq!(parked_settings(rig.app).general.language, before.0);
        // 저장하지 못한 것이 있어 종료 전에 한 번 더 저장할 때도 버린 편집을 쓰지 않는다.
        rig.app
            .services
            .settings_saves_mut()
            .retry_latest_before_shutdown();
        rig.until("the last save", |app| {
            app.services.settings_saves_mut().pending() == 0
        });
        assert_eq!(rig.saved_language(), before.0);
        // 다른 변경의 저장도 버린 편집을 되살리지 않는다.
        let mut next = parked_settings(rig.app);
        next.overlay.toast_duration_ms += 1;
        let origin = crate::intent::IntentOrigin::System;
        rig.app.cascade_settings_updated(next, &origin, None);
        rig.until("the save", |app| {
            app.services.settings_saves_mut().pending() == 0
        });
        assert_eq!((rig.saved_language(), rig.saved_shortcut()), before);
    });
}

/// 파일 글로 바꿀 수 없는 훅이 이미 있어 훅을 저장하지 못해도, 버린 편집은 지금 쓰는 훅에도 나중의 저장에도 남지
/// 않는다. 그 훅을 창에서 지우면 저장된다.
#[test]
fn a_discarded_edit_beside_an_unwritable_hook_changes_nothing() {
    if rerun_alone(
        module_path!(),
        "a_discarded_edit_beside_an_unwritable_hook_changes_nothing",
    ) {
        return;
    }
    use crate::hook_handler::{HookHandlerId, HookSource, registry::UserHookHandlerUpsertDecl};
    const UNWRITABLE: &str = "user/big";
    const KEPT: &str = "user/kept";
    with_window(|rig| {
        let path = rig.home.join_local("hook-handlers.toml");
        let kept = "[[handler]]\nid = \"user/kept\"\nsource = \"hook\"\n\
                    action = { kind = \"shell_command\", command = \"true\" }\n";
        std::fs::write(&path, kept).expect("hooks");
        let hooks = crate::hook_handler::global();
        hooks.install_user_config(&path);
        let calls = serde_json::json!({
            "kind": "ipc_sequence",
            "calls": [{ "method": "system.info", "params": { "limit": u64::MAX } }],
        });
        let add_unwritable = || {
            let decl = UserHookHandlerUpsertDecl {
                id: UNWRITABLE.into(),
                source: Some(HookSource::Hook),
                priority: None,
                display_name_i18n_key: None,
                disabled: None,
                action: Some(serde_json::from_value(calls.clone()).expect("action")),
            };
            hooks.upsert_user_handler(decl).expect("hook");
        };
        let enabled = |id| {
            hooks
                .get(&HookHandlerId::new(id))
                .map(|hook| !hook.disabled)
        };
        let saved = || std::fs::read_to_string(&path).expect("hooks");
        assert_eq!(enabled(KEPT), Some(true));
        add_unwritable();

        rig.edit_language("ko");
        rig.view().edits_for_test().disable_hook_for_test(KEPT);
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        assert_eq!(rig.saved_language(), "ko");
        assert_eq!(rig.left().map(|left| left.len()), Some(1));
        assert_eq!(
            (enabled(KEPT), enabled(UNWRITABLE)),
            (Some(true), Some(true))
        );
        rig.view().share_for_test().discard_for_test();
        rig.frame();
        assert!(!rig.view().edited_for_test());
        rig.view().edits_for_test().close_chooser_for_test();

        // 창 밖에서 그 훅을 지운 저장은 버린 편집을 쓰지 않는다.
        hooks.remove_user_handler(&HookHandlerId::new(UNWRITABLE));
        let sink = rig.app.services.file_snapshot_sink();
        let (_, ticket) = hooks.submit_file(sink, false).expect("submitted");
        rig.until("the hook save", |_| ticket.poll().is_some());
        assert_eq!(ticket.poll(), Some(Ok(())));
        assert_eq!((enabled(KEPT), enabled(UNWRITABLE)), (Some(true), None));
        assert!(saved().contains(KEPT) && !saved().contains("disabled"));

        add_unwritable();
        rig.view().edits_for_test().remove_hook_for_test(UNWRITABLE);
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        assert_eq!(rig.left(), None);
        assert!(!rig.view().edited_for_test());
        assert_eq!((enabled(KEPT), enabled(UNWRITABLE)), (Some(true), None));
        assert!(saved().contains(KEPT) && !saved().contains(UNWRITABLE));
    });
}

/// 저장하지 못한 파일 규칙 편집을 되돌려도 감지기의 설치 순서가 그대로라, 같은 확장자를 맡는 감지기가 바뀌지 않는다.
#[test]
fn detectors_keep_their_order_when_an_edit_is_taken_back() {
    if rerun_alone(
        module_path!(),
        "detectors_keep_their_order_when_an_edit_is_taken_back",
    ) {
        return;
    }
    use crate::file::format::{DetectorId, DetectorInfo as _};
    with_window(|rig| {
        let formats = rig.app.services.registries.file_format.clone();
        for id in ["zeta", "alpha"] {
            let text = format!("id = '{id}'\nrule = [{{ kind = 'extension', values = ['zz9'] }}]");
            let decl = toml::from_str(&text).expect("detector");
            formats.upsert_user_detector(decl).expect("detector");
        }
        let order = formats.detectors_for_extension("zz9");
        assert_eq!(order, ["zeta", "alpha"].map(DetectorId::new));
        rig.view()
            .edits_for_test()
            .disable_detector_for_test("alpha");
        let blocked = Blocked::new(rig.home.join_local("file-handlers.toml"));
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        assert_eq!(rig.left(), Some(Vec::new()));
        assert_eq!(formats.detectors_for_extension("zz9"), order);
        drop(blocked);
    });
}

/// 저장하지 못했는데 창이 이미 닫혔으면 돌려줄 곳이 없다. 이번 실행에 적용하고, 파일을 쓸 수 있게 되면 저장된다.
#[test]
fn a_failed_save_behind_a_closed_window_is_applied() {
    if rerun_alone(
        module_path!(),
        "a_failed_save_behind_a_closed_window_is_applied",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+5");
        let blocked = Blocked::new(rig.home.join_local("config.toml"));
        rig.save_then(ShareNext::ChooseSource);
        rig.view().press_footer_for_test(false);
        rig.app.close_active_modal();
        rig.until("the save", |app| app.state.window_saves.is_empty());
        assert_eq!(parked_settings(rig.app).general.language, "ko");
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+5")));
        drop(blocked);
    });
}

/// `log`에서 이번 실행에만 적용했다고 알린 수. 메인 창이 없으면 토스트의 문구를 로그에 남긴다.
fn not_saved_notices(log: &str) -> usize {
    let words = crate::i18n::t("toast.settings_not_saved");
    let words = words.split("{}").next().expect("words");
    log.matches(words).count()
}

/// 설정 뒤의 파일을 저장하지 못했고 창이 이미 닫혔으면 그 편집도 이번 실행에 적용하고 한 번 알린다. 파일을 쓸 수 있게
/// 되면 다음 저장이 함께 쓴다.
#[test]
fn a_file_not_saved_behind_a_closed_window_is_in_effect() {
    if rerun_alone(
        module_path!(),
        "a_file_not_saved_behind_a_closed_window_is_in_effect",
    ) {
        return;
    }
    use crate::app::settings::settings_change::test_support::capture_logs;
    with_window(|rig| {
        for (at, file) in ["plugins.toml", "file-handlers.toml"]
            .into_iter()
            .enumerate()
        {
            let key = format!("ctrl+alt+{at}");
            let extension = format!("zzz{at}");
            rig.edit_shortcut(&key);
            rig.edit_extension(&extension);
            let blocked = Blocked::new(rig.home.join_local(file));
            let log = capture_logs(|| {
                rig.save_then(ShareNext::ChooseSource);
                rig.close();
                rig.until("the save", |app| app.state.window_saves.is_empty());
                Rig::turn(rig.app);
            });
            assert_eq!(not_saved_notices(&log), 1, "{file}: {log}");
            // 요약 기록에도 저장하지 못한 이유가 남는다.
            let cause = std::io::Error::from_raw_os_error(libc::EISDIR).to_string();
            let told = log
                .lines()
                .find(|line| line.contains("edits of a closed settings window were not saved"));
            assert!(told.is_some_and(|line| line.contains(&cause)), "{log}");
            assert_eq!(rig.live_shortcut(), Some(shortcut(&key)), "{file}");
            let formats = &rig.app.services.registries.file_format;
            assert!(formats.export_user_config().contains(&extension), "{file}");
            drop(blocked);
            if at == 0 {
                // 다른 플러그인 파일 작업이 관리자의 설정을 파일의 값으로 바꾼 뒤에도 남는다.
                let manager = rig.app.plugin_manager.as_mut().expect("manager");
                manager.config = tasty_host_plugin::PluginsConfig::load_from(
                    rig.home.join_local("plugins.toml"),
                );
                Rig::turn(rig.app);
                assert_eq!(rig.live_shortcut(), Some(shortcut(&key)));
            }
            rig.open();
            assert_eq!(rig.window_shortcut(), Some(shortcut(&key)), "{file}");
        }
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+1")));
    });
}

/// 창이 열려 있으면 저장하지 못한 단축키는 적용하지 않는다. 앞서 저장하지 못한 채 적용한 값은 그대로 쓴다.
#[test]
fn a_shortcut_given_back_to_the_window_is_not_in_effect() {
    if rerun_alone(
        module_path!(),
        "a_shortcut_given_back_to_the_window_is_not_in_effect",
    ) {
        return;
    }
    with_window(|rig| {
        let blocked = Blocked::new(rig.home.join_local("plugins.toml"));
        rig.edit_shortcut("ctrl+alt+1");
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        rig.hold_on();
        assert_eq!(rig.live_shortcut(), None);

        rig.view().press_footer_for_test(true);
        rig.app.close_active_modal();
        rig.until("the footer save", |app| app.plugin_files_pending() == 0);
        Rig::turn(rig.app);
        assert_eq!(rig.live_shortcut(), Some(shortcut("ctrl+alt+1")));
        rig.open();
        rig.edit_shortcut("ctrl+alt+2");
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        rig.hold_on();
        assert_eq!(rig.live_shortcut(), Some(shortcut("ctrl+alt+1")));
        drop(blocked);
        rig.save_then(ShareNext::ChooseSource);
        rig.settle();
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+2")));
        assert_eq!(rig.live_shortcut(), Some(shortcut("ctrl+alt+2")));
    });
}

/// 저장하지 못한 단축키와 같은 값을 가져오면 지금 쓰는 값과 같아도 파일에 쓴다.
#[test]
fn importing_the_unsaved_shortcut_writes_it() {
    if rerun_alone(module_path!(), "importing_the_unsaved_shortcut_writes_it") {
        return;
    }
    with_window(|rig| {
        rig.save_shortcut("ctrl+alt+1");
        rig.apply_shortcut_unsaved("ctrl+alt+2");
        let path = rig.home.join_local("same.toml");
        rig.export_shortcuts(&path);
        rig.import_shortcuts(&path);
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+2")));
        assert_eq!(rig.live_shortcut(), Some(shortcut("ctrl+alt+2")));
    });
}

/// 카테고리를 끄는 동안 더 새 변경이 들어오면 끄지 못한 것이다. 끄는 편집만 남고 이미 등록한 설치는 남지 않는다.
#[test]
fn turning_categories_off_is_not_done_when_a_newer_change_replaces_it() {
    if rerun_alone(
        module_path!(),
        "turning_categories_off_is_not_done_when_a_newer_change_replaces_it",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+3");
        rig.view()
            .draft_for_test()
            .general
            .workspace_categories_enabled = false;
        rig.view()
            .edits_for_test()
            .add_setup_install_for_test("com.example.none");
        rig.save_then(ShareNext::ChooseSource);
        rig.until("the reset", |app| app.journal.has_pending_settings());
        let mut newer = parked_settings(rig.app);
        assert_eq!(newer.general.language, "ko");
        newer.overlay.toast_duration_ms = 4_321;
        let origin = crate::intent::IntentOrigin::System;
        rig.app.cascade_settings_updated(newer, &origin, None);
        rig.settle();
        let now = parked_settings(rig.app);
        assert!(now.general.workspace_categories_enabled);
        assert_eq!(now.overlay.toast_duration_ms, 4_321);
        // 끄지 못해 시도하지 않은 단축키도 남은 것이다.
        let label = crate::i18n::t("settings.general.workspace_categories_label");
        let mut left = names(&["settings.share.part_plugin_shortcuts"]);
        left.insert(0, label.trim_end_matches([':', '：']).to_owned());
        assert_eq!(rig.left(), Some(left));
        let view = rig.view();
        assert!(view.edited_for_test() && view.share_for_test().asks_for_test());
        assert!(!view.edits_for_test().chooses_a_file_for_test());
        assert!(view.edits_for_test().setup_installs_for_test().is_empty());
        let mut left = view.draft_for_test().clone();
        assert!(!left.general.workspace_categories_enabled);
        left.general.workspace_categories_enabled = true;
        assert_eq!(left.overlay.toast_duration_ms, 4_321);
        assert_eq!(left.general.language, "ko");
        assert_eq!(rig.saved_language(), "ko");
    });
}

/// 창이 닫힌 뒤 끝난 일은 다음에 여는 창의 첫 화면에 알림으로 남는다. 알릴 것이 없으면 남기지 않는다.
#[test]
fn a_result_after_the_window_closed_waits_for_the_next_window() {
    if rerun_alone(
        module_path!(),
        "a_result_after_the_window_closed_waits_for_the_next_window",
    ) {
        return;
    }
    with_window(|rig| {
        let id = rig.window();
        let taken = rig.home.join_local("taken.toml");
        std::fs::write(&taken, "mine").expect("file");
        for (path, export) in [
            (taken.clone(), true),
            (rig.home.join_local("gone.toml"), false),
            (rig.home.join_local("new.toml"), true),
        ] {
            let sections = vec![SectionKind::Overlay];
            let request = if export {
                ShareRequest::Export {
                    ticket: 7,
                    target: SaveTarget {
                        path,
                        overwrite: false,
                    },
                    sections,
                }
            } else {
                ShareRequest::Import {
                    ticket: 7,
                    from: ImportFrom::File(path),
                    sections,
                    preview: Value::Null,
                }
            };
            rig.app.start_share(id, request);
        }
        rig.view().press_footer_for_test(false);
        rig.app.close_active_modal();
        rig.until("the requests", |app| app.state.settings_share.is_empty());
        rig.open();
        let shown = rig.app.state.share_notices.shown_for_test();
        assert!(
            matches!(
                &shown[..],
                [
                    ShareNotice::ExportFailed { path, cause: ShareExportCause::Exists },
                    ShareNotice::ImportFile { error: ShareFileError::Open(_), .. },
                ] if path.ends_with("taken.toml")
            ),
            "{shown:?}"
        );
    });
}

/// 중단된 가져오기를 처리한 결과 셋이 모두 화면까지 온다. 되돌렸으면 경고가 없고, 못 했거나 기록이 손상됐으면 한 번
/// 토스트로 알린다. 보일 창이 없으면 기다린다.
#[test]
fn a_recovery_reaches_the_page() {
    if rerun_alone(module_path!(), "a_recovery_reaches_the_page") {
        return;
    }
    with_window(|rig| {
        let failed = || Recovery::Failed {
            error: "the system text".to_owned(),
        };
        let unfinished = |rig: &Rig<'_>| rig.app.state.share_notices.unfinished();
        rig.app.settings_import_recovered(failed());
        let words = Some("the system text".to_owned());
        assert_eq!(unfinished(rig), Some(ShareNotice::ImportUnsure { words }));
        assert_eq!(rig.view().share_for_test().take_toasts().len(), 1);
        rig.app.settings_import_recovered(failed());
        assert!(rig.view().share_for_test().take_toasts().is_empty());
        rig.app
            .settings_import_recovered(Recovery::RolledBack(Default::default()));
        assert_eq!(unfinished(rig), None);

        rig.view().press_footer_for_test(false);
        rig.app.close_active_modal();
        rig.app.settings_import_recovered(Recovery::Damaged {
            backup: Default::default(),
        });
        assert_eq!(unfinished(rig), Some(ShareNotice::ImportDamaged));
        assert!(rig.app.state.share_unfinished_toast, "no window to show it");
        rig.open();
        Rig::turn(rig.app);
        assert!(!rig.app.state.share_unfinished_toast);
        assert_eq!(rig.view().share_for_test().take_toasts().len(), 1);
    });
}

/// 기다리는 동안 창을 닫아도 접수한 저장은 끝나고, 부탁한 다음 일은 하지 않는다.
#[test]
fn closing_the_window_keeps_the_save_and_drops_the_next_step() {
    if rerun_alone(
        module_path!(),
        "closing_the_window_keeps_the_save_and_drops_the_next_step",
    ) {
        return;
    }
    with_window(|rig| {
        rig.edit_language("ko");
        rig.edit_shortcut("ctrl+alt+8");
        let (path, write) = rig.export_to("out.toml");
        let held = lock(&rig.home.join_local("config.toml"));
        rig.save_then(write);
        rig.view().press_footer_for_test(false);
        rig.app.close_active_modal();
        assert!(rig.app.view.active_modal_id().is_none());
        drop(held);
        rig.until("the save", |app| app.state.window_saves.is_empty());
        for _ in 0..30 {
            Rig::turn(rig.app);
        }
        assert!(rig.app.state.settings_share.is_empty());
        assert_eq!(rig.saved_language(), "ko");
        assert_eq!(rig.saved_shortcut(), Some(shortcut("ctrl+alt+8")));
        assert!(!path.exists());
    });
}

/// 내용 복원을 끄고 저장하면 스크롤백 파일은 file writer가 지운다. 창의 저장은 설정이 디스크에 남은 뒤에 지운다.
#[test]
fn stored_scrollback_is_cleared_by_the_file_writer() {
    if rerun_alone(
        module_path!(),
        "stored_scrollback_is_cleared_by_the_file_writer",
    ) {
        return;
    }
    with_window(|rig| {
        let folder = rig.home.join_local("scrollback");
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join_local("0a.bin");
        let restore = |rig: &mut Rig<'_>, on: bool| {
            rig.view().draft_for_test().general.restore_surface_content = on;
        };
        for footer in [false, true] {
            restore(rig, true);
            rig.save_then(ShareNext::Import);
            rig.settle();
            // 푸터의 저장이 지우려면 창이 켜진 값으로 열려야 한다.
            rig.view().press_footer_for_test(false);
            rig.app.close_active_modal();
            rig.open();
            std::fs::write(&file, b"capture").expect("capture");
            restore(rig, false);
            if !footer {
                let blocked = Blocked::new(rig.home.join_local("config.toml"));
                rig.save_then(ShareNext::Import);
                rig.settle();
                rig.hold_on();
                assert!(file.exists(), "the settings were not saved");
                drop(blocked);
            }
            let held = lock(&rig.home.join_local("config.toml"));
            if footer {
                rig.view().press_footer_for_test(true);
                rig.app.close_active_modal();
            } else {
                rig.save_then(ShareNext::Import);
                rig.hold_on();
            }
            assert!(file.exists(), "footer {footer}: the main thread deleted it");
            drop(held);
            rig.until("the cleanup", |_| !file.exists());
            if footer {
                rig.open();
            }
        }
    });
}

/// 다시 연 첫 설정에서 설치한 플러그인은 창을 닫지 않는 저장이 끝나도 등록된다.
#[test]
fn plugins_installed_by_the_reopened_setup_are_registered() {
    if rerun_alone(
        module_path!(),
        "plugins_installed_by_the_reopened_setup_are_registered",
    ) {
        return;
    }
    with_window(|rig| {
        let dir = plugin::install_in_home(&rig.home, 10, true);
        plugin::approve_in_home(&rig.home, &dir);
        rig.edit_language("ko");
        rig.view().edits_for_test().add_setup_install_for_test(ID);
        rig.save_then(ShareNext::Import);
        rig.until("the registration", |app| {
            let manager = app.plugin_manager.as_ref().expect("manager");
            manager.packages().iter().any(|p| p.manifest.id == ID)
        });
        gui::shut_down(rig.app);
    });
}
