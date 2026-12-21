//! 새 창의 기동 입구와 시작 설정을 잰다. 매니저 없이 여는 새 창이 띄운 플러그인의 기록은 보류 루프의 pump 자리가
//! 그 플러그인의 hello 를 등록하기 전에 꺼내 맞추고, 새 창은 마지막으로 제출한 설정(맞춘 값)으로 엔진을 시작한다.
//! 창과 GPU 는 시험에서 만들 수 없으므로 그 뒤의 엔진·매니저 준비(`ensure_engine_and_plugins`)부터 부른다. `App` 을
//! 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use std::time::{Duration, Instant};

use tasty_settings::PluginSettingValue;

use super::{normalize_window_settings, settings_for_new_engine};
use crate::app::plugins::plugin_settings_conform::test_support::gui::{
    self, pending_value, submitted_value,
};
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};

fn pages_registered(app: &crate::app::App) -> bool {
    app.plugin_manager.as_ref().is_some_and(|manager| {
        manager
            .settings_pages
            .iter()
            .any(|entry| entry.plugin_id == ID)
    })
}

/// Given 매니저가 없는 App 과 범위 밖 `15.5` 를 든 새 창 보류 세션, When 새 창 준비가 매니저를 만들어 켜진 시험
/// 플러그인을 띄우고 보류 루프가 돎, Then 보류 루프의 pump 자리가 그 hello 를 등록할 때 보류 세션과 저장에 넣은 설정이
/// 맞춘 `10` 이다.
#[test]
fn a_new_window_without_a_manager_starts_plugins_its_pending_pump_conforms() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_new_window_without_a_manager_starts_plugins_its_pending_pump_conforms",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let engine = gui::engine_with(PluginSettingValue::Number(15.5));
    let mut app = gui::app(&event_loop, &plugin::current_home());
    // 시험 빌드의 엔진은 이 스레드에 제 홈을 세운다. 매니저는 그 홈에서 플러그인을 찾는다.
    let home = plugin::current_home();
    let dir = plugin::install_in_home(&home, 10, true);
    let settings = plugin::settings_with(PluginSettingValue::Number(15.5));
    app.install_pending_engine(engine);

    app.ensure_engine_and_plugins((80, 24), &settings, None)
        .expect("engine and plugins");
    assert_eq!(
        plugin::wait_started_pids(&dir, 1).len(),
        1,
        "새 창 준비가 플러그인을 띄우지 않았다"
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    // 기한 뒤 마지막 확인은 pump 없이 등록 여부만 읽는다.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last && !pages_registered(&app) {
                app.boot_pump_step_plugins_registered(&[]);
                assert_eq!(
                    pending_value(&app),
                    Some(PluginSettingValue::Integer(10)),
                    "보류 루프의 pump 가 맞추지 않았다"
                );
            }
            pages_registered(&app)
        }),
        "시험 플러그인의 hello 가 등록되지 않았다"
    );
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
    gui::shut_down(&mut app);
}

/// Given 창 없는 엔진의 범위 밖 `15.5` 를 기동 맞춤이 `10` 으로 맞춰 제출함, When 새 창이 시작 설정을 정하고 그
/// 설정으로 엔진을 준비함, Then 파일을 읽지 않고 제출 사본을 써 새 엔진이 `10` 으로 시작한다.
#[test]
fn a_new_window_starts_from_the_conformed_submitted_settings() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_new_window_starts_from_the_conformed_submitted_settings",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let (state, mut session) = crate::state::tests::two_pane_fixture();
    session.runtime.settings = plugin::settings_with(PluginSettingValue::Number(15.5));
    app.engines.park_for_test(state, session);
    let dir = tempfile::tempdir().expect("plugin dir");
    let package = plugin::write_plugin(dir.path(), 10);
    let mut manager = gui::manager(&app);
    let _stub = manager.start_caller_stub_for_test(&package);
    app.plugin_manager = Some(manager);
    drop(app.pump_plugin_manager(Instant::now()));
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));

    let settings = settings_for_new_engine(app.services.latest_settings(), || {
        panic!("제출한 설정이 있는데 파일을 읽었다")
    });
    let (settings, _, _) = normalize_window_settings(settings, true);
    app.ensure_engine_and_plugins((80, 24), &settings, None)
        .expect("new window engine");
    assert_eq!(
        pending_value(&app),
        Some(PluginSettingValue::Integer(10)),
        "새 창 엔진이 맞춘 값으로 시작하지 않았다"
    );
}
