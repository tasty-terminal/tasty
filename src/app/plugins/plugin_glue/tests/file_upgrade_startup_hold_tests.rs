//! 시작할 때의 업데이트를 기다리던 플러그인이 검토의 결과마다 한 번 뜨는지 확인한다. OS 인증은 대역으로 바꾼다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 와 대역이 프로세스에 하나뿐이라, 각 시험은
//! `crate::test_support::rerun_alone` 으로 새 프로세스에서 혼자 돈다.
use super::os_approval::test_os;
use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty_host_plugin::install_approval::AuthResult;
use tasty_utils::local_path::LocalPathExt as _;
use winit::platform::pump_events::EventLoopExtPumpEvents;

use crate::app::plugins::plugin_settings_conform::test_support::gui;

/// 번들 업데이트가 다루는 내장 플러그인.
const ID: &str = "com.tasty.html";

fn write_package(dir: &Path, version: &str) -> tasty_host_plugin::PluginPackage {
    let manifest = format!(
        "manifest_version = 1\nid = \"{ID}\"\nname = \"Held\"\nversion = \"{version}\"\n\
         api_version = \"1\"\n[entry]\ntype = \"process\"\ncommand = \"entry.sh\"\n"
    );
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join_local("tasty-plugin.toml"), &manifest).unwrap();
    // 연결하지 않고 기다리기만 한다.
    tasty_test_support::write_executable(&dir.join_local("entry.sh"), "#!/bin/sh\nexec sleep 30\n")
        .unwrap();
    tasty_host_plugin::PluginPackage {
        dir: dir.to_path_buf(),
        manifest: toml::from_str(&manifest).unwrap(),
    }
}

/// 설치본 1.0.0 의 기동을 미룬 App.
fn held_app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>, home: &Path) -> App {
    let package = write_package(&home.join_local("plugins").join_local(ID), "1.0.0");
    let mut app = gui::app(event_loop, home);
    let mut manager = gui::manager(&app);
    manager.install_packages_for_test(vec![package]);
    manager.hold_for_startup_update([ID.to_string()]);
    app.plugin_manager = Some(manager);
    app
}

fn mgr(app: &mut App) -> &mut crate::plugin::PluginManager {
    app.plugin_manager.as_mut().unwrap()
}

fn generation(app: &mut App) -> Option<u64> {
    mgr(app).start_status(ID).map(|status| status.generation)
}

fn assert_held(app: &mut App) {
    assert!(!mgr(app).start_one_enabled(ID), "검토 결과 전에 띄웠다");
    assert_eq!(generation(app), None, "검토 결과 전에 기동을 시작했다");
}

/// 미룬 플러그인이 한 번 떴고, 결과가 한 번 더 와도 다시 띄우지 않는다.
fn assert_started_once(app: &mut App) {
    assert!(mgr(app).is_running(ID), "검토가 끝났는데 뜨지 않았다");
    assert!(!mgr(app).awaits_startup_update(ID));
    let first = generation(app);
    assert!(first.is_some());
    app.finish_startup_plugin_updates(Ok(BuiltinUpgradeReport { items: Vec::new() }));
    assert_eq!(generation(app), first, "두 번 띄웠다");
}

fn alone(
    test: &str,
    body: impl FnOnce(&mut winit::event_loop::EventLoop<crate::AppEvent>, PathBuf),
) {
    if crate::test_support::rerun_alone(module_path!(), test) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let mut event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    body(&mut event_loop, home);
}

/// 나중에·닫기·시간 초과는 모두 취소 오류로 온다.
#[test]
fn every_review_result_starts_a_held_plugin_once() {
    alone(
        "every_review_result_starts_a_held_plugin_once",
        |event_loop, home| {
            let mut unknown = Failure::before("injected");
            unknown.saved = None;
            for result in [
                Ok(BuiltinUpgradeReport { items: Vec::new() }),
                Err(Failure::before(t("plugin_auth.canceled"))),
                Err(Failure::before("injected")),
                Err(unknown),
            ] {
                let mut app = held_app(event_loop, &home);
                assert_held(&mut app);
                app.finish_startup_plugin_updates(result);
                assert_started_once(&mut app);
                gui::shut_down(&mut app);
            }
        },
    );
}

/// 연 플러그인 목록 창의 스냅샷에서 `ID` 의 실행 중 표시.
fn listed_running(app: &mut App) -> bool {
    let id = app.view.active_modal_id().expect("the plugins window");
    let view = app.view.views.get_mut(&id).expect("the window");
    let view: &mut crate::view::PluginsView = view.as_any_mut().downcast_mut().unwrap();
    let mut listed = view.snapshot.plugins.iter();
    listed.find(|plugin| plugin.id == ID).unwrap().running
}

/// 취소와 오류는 파일 작업의 갱신을 거치지 않고 끝나므로 기동을 푸는 자리가 목록을 갱신해야 한다.
#[test]
fn an_open_plugins_window_shows_a_released_plugin_as_running() {
    alone(
        "an_open_plugins_window_shows_a_released_plugin_as_running",
        |event_loop, home| {
            crate::i18n::init("en");
            let mut app = held_app(event_loop, &home);
            let (state, session) = crate::state::tests::test_state();
            app.engines.park_for_test(state, session);
            let mut opened = false;
            #[allow(deprecated)] // reason: Resumed 한 번의 ActiveEventLoop면 충분하다
            event_loop.pump_events(Some(Duration::ZERO), |event, active| {
                if opened || !matches!(event, winit::event::Event::Resumed) {
                    return;
                }
                opened = true;
                crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
                app.open_plugins_modal(active);
                assert!(!listed_running(&mut app));
                app.finish_startup_plugin_updates(Err(Failure::before(t("plugin_auth.canceled"))));
                assert!(mgr(&mut app).is_running(ID));
                assert!(listed_running(&mut app), "목록이 옛 상태로 남았다");
            });
            assert!(opened, "the event loop never resumed");
            gui::shut_down(&mut app);
            app.view.views.clear();
        },
    );
}

/// 검토 요청을 받는 순간의 답. 답하지 않고 버리면 **나중에**와 같다.
struct ReviewPrompt {
    accept: bool,
    asked: usize,
}

impl winit::application::ApplicationHandler<crate::AppEvent> for ReviewPrompt {
    fn resumed(&mut self, _: &winit::event_loop::ActiveEventLoop) {}
    fn window_event(
        &mut self,
        _: &winit::event_loop::ActiveEventLoop,
        _: winit::window::WindowId,
        _: winit::event::WindowEvent,
    ) {
    }
    fn user_event(&mut self, _: &winit::event_loop::ActiveEventLoop, event: crate::AppEvent) {
        if let crate::AppEvent::ReviewPluginUpgrade { reply, .. } = event {
            self.asked += 1;
            if self.accept {
                reply.send(()).expect("the update waits for the review");
            }
        }
    }
}

/// 시작할 때의 검토 전체를 돌린다. 파일 작업이 남아 있는 동안에는 미룬 플러그인이 뜨지 않아야 한다.
fn review(test: &str, accept: bool, answer: AuthResult, version: &str) {
    alone(test, |event_loop, home| {
        let bundle = home.join_local("bundle");
        write_package(&bundle.join_local(ID), "1.1.0");
        let _bundle = tasty_test_support::EnvVarGuard::set("TASTY_BUILTIN_PLUGINS_DIR", &bundle);
        test_os::install(move |_| answer.clone());
        let mut app = held_app(event_loop, &home);
        let mut prompt = ReviewPrompt { accept, asked: 0 };
        app.check_startup_plugin_updates();
        assert_held(&mut app);
        let deadline = Instant::now() + Duration::from_secs(30);
        assert!(
            tasty_utils::test_wait::holds_by(deadline, || {
                event_loop.pump_app_events(Some(Duration::ZERO), &mut prompt);
                gui::tick(&mut app);
                let pending = app.plugin_files_pending() != 0;
                if pending {
                    assert_held(&mut app);
                }
                !pending
            }),
            "검토가 끝나지 않았다"
        );
        assert_eq!(prompt.asked, 1);
        assert_started_once(&mut app);
        let running = mgr(&mut app)
            .packages()
            .iter()
            .find(|package| package.manifest.id == ID)
            .expect("installed package")
            .manifest
            .version
            .to_string();
        assert_eq!(running, version);
        gui::shut_down(&mut app);
    });
}

#[test]
fn an_accepted_startup_update_starts_the_new_version() {
    review(
        "an_accepted_startup_update_starts_the_new_version",
        true,
        AuthResult::Approved,
        "1.1.0",
    );
}

#[test]
fn a_deferred_startup_update_starts_the_installed_version() {
    review(
        "a_deferred_startup_update_starts_the_installed_version",
        false,
        AuthResult::Approved,
        "1.0.0",
    );
}

#[test]
fn a_refused_approval_starts_the_installed_version() {
    review(
        "a_refused_approval_starts_the_installed_version",
        true,
        AuthResult::Cancelled,
        "1.0.0",
    );
}
