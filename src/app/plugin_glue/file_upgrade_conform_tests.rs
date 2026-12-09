//! 앱 번들 업그레이드가 설치본을 새 판으로 바꿔 플러그인을 다시 띄우면, 일반 루프의 pump 자리가 새 판의 선언으로
//! 맞추는지 잰다. 옛 선언(`max=100`)에서 맞던 저장값 `80` 이 새 선언(`max=50`)에서는 `50` 이 된다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.
use super::*;
use std::time::Instant;
use tasty_settings::PluginSettingValue;

use crate::app::plugin_settings_conform::test_support::gui::{
    self, pending_value, submitted_value,
};
use crate::app::plugin_settings_conform::test_support::{self as plugin, ID};

/// Given 옛 판으로 떠 있고 옛 선언에 맞는 `80`, When 업그레이드가 새 판 패키지로 교체를 마쳐 다시 띄우고 일반 루프가
/// pump 함, Then 보류 세션과 저장에 넣은 설정이 새 선언에 맞춘 `50` 이다.
#[test]
fn an_upgraded_bundle_is_conformed_to_its_new_declaration() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_upgraded_bundle_is_conformed_to_its_new_declaration",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let dir = tempfile::tempdir().expect("plugin dir");
    let old = plugin::write_plugin(dir.path(), 100);
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let mut manager = gui::manager(&app);
    manager.install_packages_for_test(vec![old]);
    assert!(manager.start_one_enabled(ID), "옛 판이 뜨지 않았다");
    app.plugin_manager = Some(manager);
    app.install_pending_engine(gui::engine_with(PluginSettingValue::Integer(80)));
    drop(app.pump_plugin_manager(Instant::now()));
    assert_eq!(
        pending_value(&app),
        Some(PluginSettingValue::Integer(80)),
        "옛 선언에 맞는 값을 바꿨다"
    );

    let mgr = app.plugin_manager.as_mut().expect("manager");
    let swap = mgr.begin_file_swap(ID, true);
    assert!(swap.swapping, "떠 있는 옛 판을 멈추지 않았다");
    // 제품의 교체처럼 옛 프로세스의 회수가 끝난 뒤 새 파일을 쓴다.
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || mgr.poll_file_retirement(ID)),
        "옛 판의 회수가 끝나지 않았다"
    );
    let new = plugin::write_plugin(dir.path(), 50);
    let written = Written {
        item: BuiltinUpgradeItem {
            id: ID.into(),
            action: BuiltinUpgradeAction::Upgraded {
                from: "1.0.0".into(),
                to: "1.0.0".into(),
                was_restarted: false,
                restart_error: None,
            },
        },
        package: Some(new),
        config: mgr.config.clone(),
        changed: true,
        uncertain: false,
    };
    let item = app.apply_builtin_written(written, swap.swapping, swap.restart, swap.retry);
    assert!(
        matches!(
            item.action,
            BuiltinUpgradeAction::Upgraded {
                was_restarted: true,
                ..
            }
        ),
        "{:?}",
        item.action
    );
    drop(app.pump_plugin_manager(Instant::now()));
    assert_eq!(pending_value(&app), Some(PluginSettingValue::Integer(50)));
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(50)));
    assert_eq!(plugin::wait_started_pids(dir.path(), 2).len(), 2);
    gui::shut_down(&mut app);
}
