//! 접수부터 메모리 적용과 응답까지. 같은 사례를 GUI와 headless App에서 잰다.

mod cases;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_settings::Settings;
use tasty_settings_share::doc::{MAX_DOCUMENT_BYTES, SectionKind};
use tasty_utils::local_path::LocalPathExt as _;

use super::{ImportOptions, shortcuts};
use crate::app::App;
use crate::app::plugins::plugin_file_lifecycle::{Failure, Reply};
use crate::app::settings::settings_export::{ExportFailure, ExportJob, all_sections};
use crate::test_support::IsolatedHome;
use tasty_settings::import_record::IMPORT_RECORD_FILE;

const SHORTCUT_EVENT: &str = "command.shortcut_changed";

/// 앱에 설치된 플러그인. 설정 페이지는 `job_tests::rules_page`다.
const PLUGIN: &str = r#"
manifest_version = 1
id = "com.example.a"
name = "A"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "a"
"#;

struct Rig {
    app: App,
    #[cfg(not(feature = "gui"))]
    session: crate::runtime::engine::engine_session::EngineSession,
}

impl Rig {
    /// 홈에 저장된 설정으로 기동한 앱.
    fn new(make: impl FnOnce() -> App) -> Self {
        // `test_state`가 이 스레드의 홈을 새로 세운다. 앱의 저장과 가져오기가 같은 홈을 보게 먼저 만든다.
        let (state, mut session) = crate::state::tests::test_state();
        let settings = Settings::load();
        settings.save().expect("save");
        let mut app = make();
        app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
            Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            Arc::new(crate::file::format::FileFormatRegistry::new()),
            Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        ));
        let mut manifest: tasty_plugin_manifest::Manifest =
            toml::from_str(PLUGIN).expect("manifest");
        manifest.contributes.settings_pages = vec![super::job_tests::rules_page()];
        let package = tasty_plugin_manifest::PluginPackage {
            dir: home_dir().join_local("plugins"),
            manifest,
        };
        let manager = app.plugin_manager.as_mut().expect("manager");
        manager.install_packages_for_test(vec![package]);
        session.runtime.settings = settings;
        #[cfg(feature = "gui")]
        {
            let window = winit::window::WindowId::from(u64::MAX - 2);
            let id = app
                .engines
                .insert_pending(session)
                .unwrap_or_else(|_| panic!("a pending engine is left"));
            app.engines.attach_window(
                window,
                id,
                crate::state::focusing::focus_node::WindowFocus::new(),
            );
            app.engines.park(window, state).expect("parked");
            Self { app }
        }
        #[cfg(not(feature = "gui"))]
        {
            drop(state);
            Self { app, session }
        }
    }

    #[cfg(feature = "gui")]
    fn settings(&self) -> Settings {
        self.app.current_settings().expect("an engine")
    }

    #[cfg(not(feature = "gui"))]
    fn settings(&self) -> Settings {
        self.session.runtime.settings.clone()
    }

    /// 사용자가 설정 하나를 바꾼 것과 같은 일반 변경.
    fn change(&mut self, edit: impl FnOnce(&mut Settings)) {
        let mut next = self.settings();
        edit(&mut next);
        #[cfg(feature = "gui")]
        self.app
            .cascade_settings_updated(next, &crate::intent::IntentOrigin::System, None);
        #[cfg(not(feature = "gui"))]
        {
            let mut state = crate::state::CommandContext::new(
                &self.session.as_ref().read(),
                self.app.services.preset_store.clone(),
            );
            crate::intent::headless::apply_one_for_test(
                &mut self.app.services,
                &mut state,
                &mut self.session.borrow_mut(),
                crate::app::command::DomainIntent::UpdateSettings(next).from_agent_ipc(),
            );
        }
    }

    fn poll(&mut self) {
        self.app.collect_plugin_file_shutdown();
        #[cfg(not(feature = "gui"))]
        crate::intent::headless::settle_settings_import(
            &mut self.app,
            &mut self.session.borrow_mut(),
        );
    }

    fn start(&mut self, path: &Path, dry_run: bool) -> Reply {
        self.start_with(ImportOptions {
            path: path.to_owned(),
            sections: None,
            dry_run,
        })
    }

    fn start_with(&mut self, options: ImportOptions) -> Reply {
        let settings = self.settings();
        self.app.start_settings_document_import(&settings, options)
    }

    /// 지금 적용 중인 값을 내보낸 문서. 저장 시각은 뺀다.
    fn exported(&self, path: &Path) -> String {
        let manager = self.app.plugin_manager.as_ref().expect("manager");
        let shortcuts = manager.config.shortcut_overrides().clone();
        export(path, self.settings(), shortcuts).expect("export");
        without_times(path)
    }

    fn wait(&mut self, reply: &Reply) -> Result<Value, Failure> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.poll();
            if let Some(result) = reply.poll() {
                return result;
            }
            assert!(Instant::now() < end, "the import did not finish");
            std::thread::yield_now();
        }
    }

    fn import(&mut self, path: &Path) -> Result<Value, Failure> {
        let reply = self.start(path, false);
        self.wait(&reply)
    }

    /// 접수한 일반 저장이 모두 끝날 때까지 기다린다.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.app.services.settings_saves_mut().pending() > 0 {
            self.poll();
            assert!(Instant::now() < end, "a save did not finish");
            std::thread::yield_now();
        }
    }

    fn shortcut_events(&self) -> usize {
        let manager = self.app.plugin_manager.as_ref().expect("manager");
        manager
            .event_bus
            .fetch(0, 100, Some(SHORTCUT_EVENT))
            .events
            .len()
    }
}

/// 언어, 원격 연결 시간, 플러그인 단축키를 바꾼 다른 기기의 문서.
fn document(dir: &Path) -> PathBuf {
    let path = dir.join_local("document.toml");
    let mut settings = Settings::load();
    settings.general.language = "ko".to_owned();
    settings.overlay.toast_duration_ms = 4_000;
    export(&path, settings, shortcuts("f6")).expect("export");
    path
}

fn export(
    path: &Path,
    settings: Settings,
    shortcuts: ShortcutOverrides,
) -> Result<Value, ExportFailure> {
    ExportJob {
        path: path.to_owned(),
        overwrite: false,
        sections: all_sections(),
        device_name: None,
        settings,
        shortcuts,
    }
    .run()
}

fn without_times(path: &Path) -> String {
    let text = std::fs::read_to_string(path).expect("document");
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("created_at = ") && !line.starts_with("saved_at = "))
        .collect();
    assert!(kept.len() < text.lines().count(), "no time was removed");
    kept.join("\n")
}

/// 이 스레드의 시험 전용 홈.
fn home_dir() -> PathBuf {
    tasty_utils::path::tasty_home().expect("home")
}

fn saved(home: &Path) -> Settings {
    toml::from_str(&std::fs::read_to_string(home.join_local("config.toml")).expect("config"))
        .expect("settings")
}

fn an_import_reaches_memory_and_later_saves_are_accepted(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let report = rig.import(&path).expect("import");
    assert_eq!(
        report["restart_required"],
        serde_json::json!(["general.language"])
    );
    assert_eq!(rig.settings().general.language, "ko");
    assert_eq!(rig.settings().overlay.toast_duration_ms, 4_000);
    let manager = rig.app.plugin_manager.as_ref().expect("manager");
    assert_eq!(manager.config.shortcut_overrides(), &shortcuts("f6"));
    assert_eq!(rig.shortcut_events(), 1);
    assert!(!home_dir().join_local(IMPORT_RECORD_FILE).exists());

    let again = home_dir().join_local("again.toml");
    assert_eq!(rig.exported(&again), without_times(&path));

    rig.change(|settings| settings.remote_transfer.max_mb = 77);
    rig.settle();
    assert_eq!(saved(home_dir().as_path()).remote_transfer.max_mb, 77);
    assert_eq!(saved(home_dir().as_path()).general.language, "ko");

    // 같은 문서를 다시 가져오면 바뀌는 것도, 알릴 것도 없다.
    rig.import(&path).expect("import again");
    assert_eq!(rig.shortcut_events(), 1);
}

fn a_change_during_the_import_stays_on_top(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let reply = rig.start(&path, false);
    rig.change(|settings| settings.remote_transfer.max_mb = 78);
    rig.change(|settings| settings.overlay.toast_duration_ms = 9_000);
    assert_eq!(
        saved(home_dir().as_path()).remote_transfer.max_mb,
        Settings::default().remote_transfer.max_mb,
        "a save overtook the import"
    );
    rig.wait(&reply).expect("import");
    rig.settle();
    for settings in [rig.settings(), saved(home_dir().as_path())] {
        assert_eq!(settings.general.language, "ko");
        assert_eq!(settings.remote_transfer.max_mb, 78);
        assert_eq!(settings.overlay.toast_duration_ms, 9_000);
    }
}

fn a_refused_commit_changes_nothing_in_memory(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let config = home_dir().join_local("config.toml");
    let edited = format!(
        "# edited\n{}",
        std::fs::read_to_string(&config).expect("config")
    );
    std::fs::write(&config, &edited).expect("edit");
    let before = rig.settings();
    let error = rig.import(&path).expect_err("the file changed outside");
    let data = error.response_data();
    assert_eq!(data["reason"], "not_saved");
    assert_eq!(data["saved"], false);
    assert_eq!(
        serde_json::to_value(rig.settings()).unwrap(),
        serde_json::to_value(before).unwrap()
    );
    let manager = rig.app.plugin_manager.as_ref().expect("manager");
    assert_eq!(
        manager.config.shortcut_overrides(),
        &ShortcutOverrides::new()
    );
    assert_eq!(rig.shortcut_events(), 0);
    assert_eq!(std::fs::read_to_string(&config).expect("config"), edited);
}

fn a_refused_import_returns_the_held_saves(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = home_dir().join_local("document.toml");
    std::fs::write(&path, "not = \"a settings document\"\n").expect("write");
    let reply = rig.start(&path, false);
    rig.change(|settings| settings.remote_transfer.max_mb = 79);
    let busy = rig.start(&path, false).poll().expect("answered at once");
    assert_eq!(busy.expect_err("busy").details["reason"], "busy");
    let error = rig.wait(&reply).expect_err("not a document");
    assert_eq!(error.details["reason"], "not_a_settings_document");
    rig.settle();
    assert_eq!(saved(home_dir().as_path()).remote_transfer.max_mb, 79);
}

/// 이유마다 다른 `reason`으로 답하고 아무것도 바꾸지 않는다.
fn each_failure_has_its_own_reason(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let text = std::fs::read_to_string(&path).expect("document");
    let config = std::fs::read_to_string(home_dir().join_local("config.toml")).expect("config");
    let write = |name: &str, text: &str| {
        let path = home_dir().join_local(name);
        std::fs::write(&path, text).expect("write");
        path
    };
    let newer = write(
        "newer.toml",
        &text.replacen("version = 1", "version = 99", 1),
    );
    let broken = write("broken.toml", &text.replace("schema = 1", "schema = 99"));
    let large = write("large.toml", &"#".repeat(MAX_DOCUMENT_BYTES + 1));
    let one = home_dir().join_local("one.toml");
    ExportJob {
        path: one.clone(),
        overwrite: false,
        sections: vec![SectionKind::Language],
        device_name: None,
        settings: rig.settings(),
        shortcuts: ShortcutOverrides::new(),
    }
    .run()
    .expect("export");
    let theme = Some(vec![SectionKind::Theme]);
    for (path, sections, reason) in [
        (home_dir().join_local("none.toml"), None, "file_unreadable"),
        (large, None, "too_large"),
        (newer, None, "newer_version"),
        (broken.clone(), None, "nothing_to_import"),
        (broken, theme.clone(), "section_unreadable"),
        (one, theme, "section_not_in_document"),
    ] {
        let reply = rig.start_with(ImportOptions {
            path,
            sections,
            dry_run: false,
        });
        let error = rig.wait(&reply).expect_err(reason);
        assert_eq!(error.response_data()["reason"], reason);
        assert_eq!(error.response_data()["saved"], false);
    }
    assert_eq!(
        std::fs::read_to_string(home_dir().join_local("config.toml")).expect("config"),
        config
    );
    let exists = export(&path, rig.settings(), ShortcutOverrides::new()).expect_err("exists");
    assert_eq!(exists.reason, "file_exists");
}

fn a_dry_run_reports_and_changes_nothing(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let config = home_dir().join_local("config.toml");
    let before = std::fs::read_to_string(&config).expect("config");
    let reply = rig.start(&path, true);
    let report = rig.wait(&reply).expect("dry run");
    assert_eq!(report["dry_run"], true);
    assert_ne!(rig.settings().general.language, "ko");
    assert_eq!(std::fs::read_to_string(&config).expect("config"), before);
    rig.import(&path)
        .expect("a dry run does not block an import");
}

fn an_import_admitted_before_shutdown_is_answered(make: impl FnOnce() -> App) {
    let _home = IsolatedHome::new();
    let mut rig = Rig::new(make);
    let path = document(home_dir().as_path());
    let reply = rig.start(&path, false);
    rig.change(|settings| settings.remote_transfer.max_mb = 80);
    rig.app.stop_plugin_file_producers();
    rig.wait(&reply).expect("import");
    rig.settle();
    assert_eq!(saved(home_dir().as_path()).general.language, "ko");
    assert_eq!(saved(home_dir().as_path()).remote_transfer.max_mb, 80);
    let late = rig.start(&path, false);
    let error = rig.wait(&late).expect_err("producers have stopped");
    assert_eq!(error.response_data()["reason"], "not_accepted");
}

fn every_case(make: impl Fn() -> App) {
    an_import_reaches_memory_and_later_saves_are_accepted(&make);
    a_change_during_the_import_stays_on_top(&make);
    a_refused_commit_changes_nothing_in_memory(&make);
    a_refused_import_returns_the_held_saves(&make);
    each_failure_has_its_own_reason(&make);
    a_dry_run_reports_and_changes_nothing(&make);
    an_import_admitted_before_shutdown_is_answered(&make);
    cases::a_shortcut_edit_behind_the_import_keeps_both(&make);
    cases::a_change_during_the_import_cannot_make_it_invalid(&make);
    cases::plugin_values_that_do_not_fit_this_device_are_reported(&make);
    cases::a_recovery_event_is_kept_for_queries(&make);
    cases::a_request_before_the_app_is_ready_says_so(&make);
    #[cfg(feature = "gui")]
    cases::a_refused_category_reset_is_reported(&make);
}

#[cfg(not(feature = "gui"))]
#[test]
fn a_headless_app_applies_an_import() {
    every_case(crate::app::preset_shutdown_tests::make_headless);
}

/// winit `EventLoop`는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.
#[cfg(all(feature = "gui", target_os = "linux"))]
#[test]
fn a_gui_app_applies_an_import() {
    if crate::test_support::rerun_alone(module_path!(), "a_gui_app_applies_an_import") {
        return;
    }
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    every_case(|| crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy()));
}

struct Counted(usize);
impl std::io::Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        buffer.fill(b'#');
        self.0 += buffer.len();
        Ok(buffer.len())
    }
}

/// 끝나지 않는 입력도 상한을 넘는 만큼만 읽는다.
#[test]
fn a_document_over_the_limit_is_not_read_to_the_end() {
    use crate::app::settings::settings_import::job;
    let mut source = Counted(0);
    let error = job::read_limited(&mut source).expect_err("too large");
    assert_eq!(error.reason, "too_large");
    assert_eq!(source.0, MAX_DOCUMENT_BYTES + 1);
    let folder = tempfile::tempdir().expect("tempdir");
    let error = job::read_document(folder.path()).expect_err("a folder");
    assert_eq!(error.reason, "file_unreadable");
}
