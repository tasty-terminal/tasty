//! Plugins 창의 켜기 입구로 실제 프로세스를 띄운 뒤 일반 루프의 pump 자리가 그 기동의 기록을 꺼내 맞추는지 잰다.
//! Plugins 창(모달)은 GPU 가 있어야 만들어지므로 창이 넘긴 켜기 동작을 처리하는 `handle_set_enabled` 부터 부른다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use tasty_settings::PluginSettingValue;

use crate::app::plugins::plugin_settings_conform::test_support::gui::{
    self, pending_value, submitted_value,
};
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};

/// Given 꺼진 채 설치된 시험 플러그인과 범위 밖 `15.5` 를 든 보류 세션, When Plugins 창의 켜기 동작과 일반 루프,
/// Then 플러그인이 뜨고 보류 세션과 저장에 넣은 설정이 맞춘 `10` 이다.
#[test]
fn a_plugins_window_enable_start_is_conformed_by_the_next_pump() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugins_window_enable_start_is_conformed_by_the_next_pump",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let dir = plugin::install_in_home(&home, 10, false);
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let mut manager = gui::manager(&app);
    manager.refresh_packages();
    app.plugin_manager = Some(manager);
    app.install_pending_engine(gui::engine_with(PluginSettingValue::Number(15.5)));
    assert!(plugin::started_pids(&dir).is_empty());

    app.handle_set_enabled(ID.into(), true);
    gui::tick_until(
        &mut app,
        "켜기 동작으로 띄운 기동이 맞춰지지 않았다",
        |app| pending_value(app) == Some(PluginSettingValue::Integer(10)),
    );
    assert_eq!(plugin::wait_started_pids(&dir, 1).len(), 1);
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
    gui::shut_down(&mut app);
}
