//! 종료 확인 창을 열고 닫아도 실행 중인 화면 색이 그대로인지 잰다. 창과 GPU를 실제로 만들어 제품 경로
//! (`open_quit_modal`)를 부른다. 전역 테마와 프로세스에 하나뿐인 winit `EventLoop`를 쓰므로 시험마다 새
//! 프로세스에서 혼자 돈다.

use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::app::App;
use crate::settings::Settings;
use crate::theme::theme;
use tasty_type_appearance::color::HexColor;

/// 파일의 crust. 창의 엔진은 [`running`]을 쓴다.
fn in_file() -> HexColor {
    Settings::default().appearance.theme_base.green
}

fn running() -> HexColor {
    Settings::default().appearance.theme_base.red
}

fn with_crust(crust: HexColor) -> Settings {
    let mut settings = Settings::default();
    settings.appearance.theme_overrides.crust = Some(crust);
    settings
}

/// 파일에는 [`in_file`], 엔진과 화면에는 [`running`]이 있는 메인 창 하나로 `body`를 부른다.
fn with_window(body: impl FnOnce(&mut App, WindowId, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    with_crust(in_file()).save().expect("save the settings");
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    let (state, mut session) = crate::state::tests::test_state();
    // 시험용 엔진은 살아 있는 동안 제 홈을 따로 세운다. 엔진이 있을 때와 없을 때 모두 같은 파일을 읽게 한다.
    with_crust(in_file()).save().expect("save the settings");
    session.runtime.settings = with_crust(running());
    app.engines.park_for_test(state, session);
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else {
            return;
        };
        let id = crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        let settings = with_crust(running());
        tasty_themes::install_global_with_runtime(&settings.appearance, settings.theme_runtime());
        body(&mut app, id, active);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

/// 종료 확인 창을 열었다 닫고 열려 있을 때와 닫은 뒤의 crust를 돌려준다.
fn open_and_cancel(app: &mut App, active: &ActiveEventLoop) -> (HexColor, HexColor) {
    let saved = Settings::load().appearance.theme_overrides.crust;
    assert_eq!(
        saved,
        Some(in_file()),
        "the file must differ from the screen"
    );
    app.open_quit_modal(active);
    assert_eq!(
        app.view.active_modal().map(|modal| modal.kind),
        Some(crate::view::ModalKind::Quit),
        "the quit window must be open"
    );
    let open = theme().crust;
    app.close_active_modal();
    assert!(app.view.active_modal_id().is_none());
    (open, theme().crust)
}

/// 설정 파일이 실행 중인 값과 달라도 종료 확인 창은 이미 설치된 화면의 색을 그대로 쓴다.
#[test]
fn the_quit_window_keeps_the_running_colors() {
    if crate::test_support::rerun_alone(module_path!(), "the_quit_window_keeps_the_running_colors")
    {
        return;
    }
    with_window(|app, id, active| {
        app.view.focused_view_id = Some(id);
        assert_eq!(open_and_cancel(app, active), (running(), running()));
    });
}

/// 포커스 창이 없거나 창이 모두 최소화돼 엔진만 남아도 이미 설치된 화면의 색을 그대로 쓴다.
#[test]
fn the_quit_window_keeps_the_running_colors_without_a_focused_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_quit_window_keeps_the_running_colors_without_a_focused_window",
    ) {
        return;
    }
    with_window(|app, _, active| {
        app.view.focused_view_id = None;
        assert_eq!(open_and_cancel(app, active), (running(), running()));
        app.park_all_windows();
        assert_eq!(app.engines().parked_count(), 1);
        assert_eq!(open_and_cancel(app, active), (running(), running()));
    });
}

/// 고를 엔진의 테마가 화면과 다르다. 테마 파일이 없어져 새 창이 다른 테마로 대체하면 앞서 연 창의 엔진은 이전 색을
/// 그대로 들고, 그 엔진의 설정이 다시 저장되면 마지막으로 제출한 설정도 이전 색이 된다.
fn with_an_outdated_engine(body: impl FnOnce(&mut App, WindowId, &ActiveEventLoop)) {
    with_window(|app, _, active| {
        let (state, mut session) = crate::state::tests::test_state();
        with_crust(in_file()).save().expect("save the settings");
        session.runtime.settings = with_crust(running());
        app.engines.park_for_test(state, session);
        crate::app::attach::auto_attach::test_rig::restore_hidden_window(app, active);
        // 종료 창이 고르는 차례의 첫 엔진이 이전 값을 든다.
        let (first, _) = app.engines().windows().next().expect("two windows");
        let engine = app.engines.of_window(first).expect("its engine");
        let mut outdated = with_crust(Settings::default().appearance.theme_base.blue);
        outdated.appearance.ui_scale = "large".to_string();
        app.engines
            .session_mut(engine)
            .expect("session")
            .runtime
            .settings = outdated.clone();
        app.services.submit_settings_save(outdated, None, None);
        with_crust(in_file()).save().expect("save the settings");
        let on_screen = with_crust(running());
        tasty_themes::install_global_with_runtime(&on_screen.appearance, on_screen.theme_runtime());
        assert_eq!(theme().ui_zoom, 1.0);
        body(app, first, active);
        assert_eq!(theme().ui_zoom, 1.0, "the UI scale must stay");
    });
}

#[test]
fn the_quit_window_keeps_the_screen_when_the_focused_engine_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_quit_window_keeps_the_screen_when_the_focused_engine_is_outdated",
    ) {
        return;
    }
    with_an_outdated_engine(|app, outdated, active| {
        app.view.focused_view_id = Some(outdated);
        assert_eq!(open_and_cancel(app, active), (running(), running()));
    });
}

#[test]
fn the_quit_window_keeps_the_screen_when_an_unfocused_engine_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_quit_window_keeps_the_screen_when_an_unfocused_engine_is_outdated",
    ) {
        return;
    }
    with_an_outdated_engine(|app, _, active| {
        app.view.focused_view_id = None;
        assert_eq!(open_and_cancel(app, active), (running(), running()));
        app.park_all_windows();
        assert_eq!(app.engines().parked_count(), 2);
        assert_eq!(open_and_cancel(app, active), (running(), running()));
    });
}

/// 엔진이 하나도 없으면 설정 파일의 값을 쓴다.
#[test]
fn the_quit_window_reads_the_file_without_an_engine() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_quit_window_reads_the_file_without_an_engine",
    ) {
        return;
    }
    with_window(|app, _, active| {
        app.park_all_windows();
        app.engines = Default::default();
        assert!(app.engines().all().next().is_none());
        assert_eq!(open_and_cancel(app, active), (in_file(), in_file()));
    });
}

/// 저널이 중단되면 종료 확인 창은 입력을 받지 못하고 최소화 요청은 처리되지 않는다. 마지막 창을 닫을 때와 같이
/// 첫 종료 요청에 확인 없이 종료한다.
fn assert_the_first_halted_request_quits(behavior: &str) {
    use winit::application::ApplicationHandler;
    with_window(|app, id, active| {
        let engine = app.engines.of_window(id).expect("its engine");
        let session = app.engines.session_mut(engine).expect("session");
        session.runtime.settings.general.close_behavior = behavior.to_string();
        app.journal.halt_for_test("injected publication failure");
        app.user_event(active, crate::AppEvent::QuitRequested);
        assert!(
            app.view.active_modal_id().is_none(),
            "no confirmation opens"
        );
        assert!(app.state.shutdown.is_some(), "the first request quits");
    });
}

#[test]
fn a_halted_quit_request_does_not_ask() {
    if crate::test_support::rerun_alone(module_path!(), "a_halted_quit_request_does_not_ask") {
        return;
    }
    assert_the_first_halted_request_quits("ask");
}

#[test]
fn a_halted_quit_request_is_not_lost_as_a_minimize() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_halted_quit_request_is_not_lost_as_a_minimize",
    ) {
        return;
    }
    assert_the_first_halted_request_quits("minimize");
}

/// 설정·Plugins·계정·Preset 창도 고른 엔진의 이전 테마를 화면에 설치하지 않는다.
fn assert_opening_keeps_the_screen(open: fn(&mut App, &ActiveEventLoop)) {
    with_an_outdated_engine(|app, outdated, active| {
        app.view.focused_view_id = Some(outdated);
        let before = app.view.views.len();
        open(app, active);
        assert_eq!(app.view.views.len(), before + 1, "the window must be open");
        assert_eq!(theme().crust, running());
    });
}

#[test]
fn the_plugins_window_keeps_the_screen_when_the_focused_engine_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_plugins_window_keeps_the_screen_when_the_focused_engine_is_outdated",
    ) {
        return;
    }
    assert_opening_keeps_the_screen(|app, active| app.open_plugins_modal(active));
}

#[test]
fn the_accounts_window_keeps_the_screen_when_the_focused_engine_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_accounts_window_keeps_the_screen_when_the_focused_engine_is_outdated",
    ) {
        return;
    }
    assert_opening_keeps_the_screen(|app, active| app.open_accounts_modal(active));
}

#[test]
fn the_preset_window_keeps_the_screen_when_the_focused_engine_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_preset_window_keeps_the_screen_when_the_focused_engine_is_outdated",
    ) {
        return;
    }
    assert_opening_keeps_the_screen(|app, active| app.open_preset_window(active));
}

#[test]
fn the_settings_window_keeps_the_screen_when_the_submitted_theme_is_outdated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_settings_window_keeps_the_screen_when_the_submitted_theme_is_outdated",
    ) {
        return;
    }
    assert_opening_keeps_the_screen(|app, active| app.open_settings_modal(active));
}
