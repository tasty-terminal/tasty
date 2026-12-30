//! 부팅 전 화면에서 온 종료 요청이 확인 창을 열지 않고 창 닫기와 같이 끝나는지 본다. 프로세스에 하나뿐인 winit
//! `EventLoop`를 쓰므로 시험마다 새 프로세스에서 혼자 돈다.

use tasty_ui_widgets::SetupAction;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::AppEvent;
use crate::app::App;
use crate::app::event::{IpcCompletion, WindowRequestOrigin};
use crate::app::startup::first_run::Screen;
use crate::app::startup::setup_window::SetupWizardWindow;
use crate::settings::Settings;

/// 이 스레드의 홈만 격리하고 [`run_app`]을 부른다. 부팅을 시작하는 시험에는 쓰지 않는다.
fn before_boot(body: impl FnOnce(&mut App, &ActiveEventLoop)) {
    let _home = crate::test_support::IsolatedHome::new();
    run_app(body);
}

/// 엔진도 메인 창도 없는 App으로 `body`를 부른다.
fn run_app(body: impl FnOnce(&mut App, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if matches!(event, winit::event::Event::Resumed)
            && let Some(body) = body.take()
        {
            body(&mut app, active);
        }
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

/// 그리지 않은 마법사 창. GPU 없이 상태만 본다.
fn setup_window(active: &ActiveEventLoop) -> SetupWizardWindow {
    let window = active
        .create_window(winit::window::WindowAttributes::default().with_visible(false))
        .expect("isolated X11 window");
    SetupWizardWindow::new(std::sync::Arc::new(window), &Settings::default())
}

fn assert_no_quit_window(app: &App) {
    assert!(
        app.view.active_modal_id().is_none(),
        "a screen before boot takes every window event, so a quit window would be dead"
    );
}

#[test]
fn quitting_on_the_shell_path_screen_ends_the_run_without_a_quit_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "quitting_on_the_shell_path_screen_ends_the_run_without_a_quit_window",
    ) {
        return;
    }
    before_boot(|app, active| {
        app.state.shell_setup_mode = true;
        app.handle_quit_requested(active);
        assert_no_quit_window(app);
        assert!(active.exiting());
    });
}

/// 마법사가 설정을 저장하는 동안에는 창 닫기처럼 무시한다.
#[test]
fn quitting_the_first_run_wizard_waits_for_its_work_like_closing_the_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "quitting_the_first_run_wizard_waits_for_its_work_like_closing_the_window",
    ) {
        return;
    }
    before_boot(|app, active| {
        let mut setup = setup_window(active);
        setup.screen.finish_for_test(None);
        assert!(setup.screen.drive(&mut app.services).is_none());
        assert!(setup.screen.busy(), "the wizard must be saving");
        let id = setup.window.id();
        app.setup_window = Some(setup);
        app.handle_quit_requested(active);
        app.window_event(active, id, WindowEvent::CloseRequested);
        assert_no_quit_window(app);
        assert!(!active.exiting());
    });
}

/// 마법사가 `lock`으로 만든 상태인 동안 창 닫기와 Quit을 무시하고, 그 상태가 끝나면 창을 닫을 수 있는지 본다.
/// `lock`이 돌려준 함수가 그 상태를 끝낸다.
fn close_waits_for(lock: impl FnOnce(&mut Screen) -> Box<dyn FnOnce(&mut Screen)>) {
    before_boot(|app, active| {
        let mut setup = setup_window(active);
        let id = setup.window.id();
        let unlock = lock(&mut setup.screen);
        assert!(!setup.screen.busy(), "no save or install must be running");
        app.setup_window = Some(setup);
        app.handle_quit_requested(active);
        app.window_event(active, id, WindowEvent::CloseRequested);
        assert_no_quit_window(app);
        assert!(!active.exiting());

        let setup = app.setup_window.as_mut().expect("the wizard stays open");
        unlock(&mut setup.screen);
        assert!(setup.screen.drive(&mut app.services).is_none());
        app.window_event(active, id, WindowEvent::CloseRequested);
        assert_no_quit_window(app);
        assert!(active.exiting());
    });
}

#[test]
fn the_first_run_wizard_stays_open_while_it_warns_about_plugin_versions() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_first_run_wizard_stays_open_while_it_warns_about_plugin_versions",
    ) {
        return;
    }
    close_waits_for(|screen| {
        screen.warn_for_test();
        Box::new(|screen| screen.action = SetupAction::WarningCancel)
    });
}

#[test]
fn the_first_run_wizard_stays_open_while_it_downloads_plugins() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_first_run_wizard_stays_open_while_it_downloads_plugins",
    ) {
        return;
    }
    close_waits_for(|screen| {
        let finish = screen.fetch_for_test();
        Box::new(move |_| finish())
    });
}

/// 저장하기 전에 끝내면 설정 파일이 남지 않아 다음 시작 때 마법사가 다시 열린다.
#[test]
fn quitting_the_first_run_wizard_before_it_saves_leaves_no_settings_file() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "quitting_the_first_run_wizard_before_it_saves_leaves_no_settings_file",
    ) {
        return;
    }
    before_boot(|app, active| {
        app.setup_window = Some(setup_window(active));
        app.handle_quit_requested(active);
        assert_no_quit_window(app);
        assert!(active.exiting());
        let config = Settings::config_path().expect("a config path");
        assert!(
            !config.exists(),
            "the next start must open the wizard again"
        );
    });
}

/// 마법사 창을 닫으면 저장하지 않고 끝난다. 다른 창 id로 온 사건은 마법사의 것이 아니다.
#[test]
fn only_the_wizards_own_window_closes_it() {
    if crate::test_support::rerun_alone(module_path!(), "only_the_wizards_own_window_closes_it") {
        return;
    }
    before_boot(|app, active| {
        let setup = setup_window(active);
        let id = setup.window.id();
        app.setup_window = Some(setup);
        app.window_event(active, WindowId::dummy(), WindowEvent::CloseRequested);
        assert!(!active.exiting());
        app.window_event(active, id, WindowEvent::CloseRequested);
        assert_no_quit_window(app);
        assert!(active.exiting());
    });
}

/// 부팅 오류 화면은 프로세스를 바로 끝내므로 자식으로 돌려 종료 코드를 본다. 시험 실패는 101, 통과는 0이다.
#[test]
fn quitting_on_the_boot_error_screen_exits_with_its_failure_code() {
    exits_from_boot_error(
        "quitting_on_the_boot_error_screen_exits_with_its_failure_code",
        |app, active| app.handle_quit_requested(active),
    );
}

/// 트레이의 Quit은 `Shutdown` 사건으로 온다.
#[test]
fn a_shutdown_event_on_the_boot_error_screen_exits_with_its_failure_code() {
    exits_from_boot_error(
        "a_shutdown_event_on_the_boot_error_screen_exits_with_its_failure_code",
        |app, active| app.user_event(active, AppEvent::Shutdown),
    );
}

/// 자식은 정리 코드를 돌리지 않고 끝나므로 홈은 부모가 만들고 지운다.
fn exits_from_boot_error(test: &str, request: impl FnOnce(&mut App, &ActiveEventLoop)) {
    const CHILD: &str = "TASTY_TEST_BOOT_ERROR_QUIT";
    if std::env::var_os(CHILD).is_some() {
        run_app(|app, active| {
            app.state.boot_error_mode = true;
            request(app, active);
        });
        return;
    }
    let home = tempfile::tempdir().expect("a home for the child");
    let module = module_path!().split_once("::").expect("a crate path").1;
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args(["--exact", &format!("{module}::{test}"), "--test-threads=1"])
        .env(CHILD, "1")
        .env("TASTY_HOME", home.path())
        .output()
        .expect("run the child");
    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    home.close().expect("the child must leave nothing in use");
}

/// 새 창 요청을 보내고 답을 돌려준다.
fn request_window(
    app: &mut App,
    active: &ActiveEventLoop,
) -> crate::ipc::protocol::JsonRpcResponse {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let completion = IpcCompletion::new(tx, 7.into());
    app.user_event(
        active,
        AppEvent::CreateWindow(WindowRequestOrigin::Agent, Some(completion)),
    );
    app.user_event(
        active,
        AppEvent::CreateWindow(WindowRequestOrigin::User, None),
    );
    assert!(
        app.pending_window.is_none() && app.view.views.is_empty(),
        "a screen before boot takes every window event, so a new window would be dead"
    );
    assert!(app.engines.pending_id().is_none() && app.engines().all().next().is_none());
    rx.try_recv().expect("a waiting caller must be answered")
}

#[test]
fn a_new_window_request_before_boot_is_refused() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_new_window_request_before_boot_is_refused",
    ) {
        return;
    }
    before_boot(|app, active| {
        app.setup_window = Some(setup_window(active));
        assert!(request_window(app, active).error.is_some());
        app.setup_window = None;
        app.state.shell_setup_mode = true;
        assert!(request_window(app, active).error.is_some());
        app.state.shell_setup_mode = false;
        app.state.boot_error_mode = true;
        assert!(request_window(app, active).error.is_some());
        // 부팅 전 화면이 아니면 같은 요청이 창을 만들기 시작한다.
        app.state.boot_error_mode = false;
        let created = app.create_new_window(active, WindowRequestOrigin::User);
        assert!(created.is_ok(), "{created:?}");
        assert!(app.pending_window.is_some());
    });
}

/// 로딩 화면을 띄우고 `request`를 처리한 뒤 종료 절차가 끝까지 가는지 본다. 부팅 스레드도 홈에 파일을 쓰므로
/// `rerun_alone_in_temp_home`의 자식에서 부른다.
fn ends_while_loading(request: impl FnOnce(&mut App, &ActiveEventLoop)) {
    let home = tasty_utils::path::tasty_home();
    let boot_thread_home = std::thread::spawn(tasty_utils::path::tasty_home).join();
    assert_eq!(
        boot_thread_home.expect("read the home"),
        home,
        "the threads the boot starts must use the home of this test"
    );
    run_app(|app, active| {
        let window = active
            .create_window(App::boot_window_attributes())
            .expect("isolated X11 window");
        let settings = Settings::default();
        app.begin_boot(
            std::sync::Arc::new(window),
            None,
            settings,
            std::time::Instant::now(),
            true,
            false,
        );
        assert!(app.boot.is_some(), "the loading screen must be up");
        request(app, active);
        assert_no_quit_window(app);
        assert!(app.state.shutdown.is_some(), "the shutdown must have begun");
        assert!(tasty_utils::test_wait::holds_by(
            std::time::Instant::now() + std::time::Duration::from_secs(30),
            || {
                app.drive_shutdown_frame(active);
                active.exiting()
            }
        ));
    });
}

#[test]
fn quitting_while_loading_shuts_down_without_a_quit_window() {
    if crate::test_support::rerun_alone_in_temp_home(
        module_path!(),
        "quitting_while_loading_shuts_down_without_a_quit_window",
    ) {
        return;
    }
    ends_while_loading(|app, active| app.handle_quit_requested(active));
}

/// 위 시험의 기준이 되는 로딩 창 닫기.
#[test]
fn closing_the_loading_window_shuts_down() {
    if crate::test_support::rerun_alone_in_temp_home(
        module_path!(),
        "closing_the_loading_window_shuts_down",
    ) {
        return;
    }
    ends_while_loading(|app, active| {
        app.handle_boot_window_event(active, winit::event::WindowEvent::CloseRequested);
    });
}
