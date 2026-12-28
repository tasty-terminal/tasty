//! 앱 번들 업그레이드가 설치본을 새 판으로 바꿔 플러그인을 다시 띄우면, 일반 루프의 pump 자리가 새 판의 선언으로
//! 맞추는지 잰다. 옛 선언(`max=100`)에서 맞던 저장값 `80` 이 새 선언(`max=50`)에서는 `50` 이 된다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.
use super::*;
use std::time::Instant;
use tasty_settings::PluginSettingValue;
use tasty_utils::local_path::LocalPathExt as _;

use crate::app::plugins::plugin_settings_conform::test_support::gui::{
    self, pending_value, submitted_value,
};
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};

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
    // 프로세스는 뜬 뒤 스스로 PID 를 적는다. 적기 전에 교체가 끝내면 아래에서 셀 옛 PID 가 남지 않는다.
    assert_eq!(plugin::wait_started_pids(dir.path(), 1).len(), 1);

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

/// Given 옛 판으로 떠 있고 옛 선언에 맞는 `80`(옛 판에는 언어 파일이 없다), When 업그레이드가 항목 키를 바꾸고 그 키의
/// 번역을 새 언어 파일에 둔 새 판으로 교체를 마쳐 다시 띄우고 일반 루프가 pump 함, Then 새 선언에 맞춘 값을 알리는
/// 경고의 항목 이름이 원시 키가 아니라 새 판의 번역이다.
#[test]
fn an_upgraded_bundle_warns_with_its_new_translation() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_upgraded_bundle_warns_with_its_new_translation",
    ) {
        return;
    }
    crate::i18n::init("en");
    // 언어 카탈로그는 프로세스 전체가 같이 쓰고 플러그인 id 로 나뉜다. 다른 시험과 겹치지 않는 id 와 키를 쓴다.
    const OWN: &str = "com.example.upgrade-conform-i18n";
    const NEW_KEY: &str = "x.upgrade_conform_i18n_label";
    const LABEL: &str = "Upgrade conform limit";
    let own = |dir: &std::path::Path, max: i64, label_key: &str| {
        let mut package = plugin::write_plugin(dir, max);
        let manifest = plugin::manifest(max)
            .replace(&format!("id = \"{ID}\""), &format!("id = \"{OWN}\""))
            .replace(
                "label_key = \"x.n\"",
                &format!("label_key = \"{label_key}\""),
            );
        std::fs::write(dir.join_local("tasty-plugin.toml"), &manifest).expect("manifest");
        package.manifest = toml::from_str(&manifest).expect("fixture manifest");
        package
    };
    let value = |app: &App| {
        app.engines
            .pending()
            .and_then(|e| e.runtime.settings.plugin_setting(OWN, "n").cloned())
    };
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let dir = tempfile::tempdir().expect("plugin dir");
    let old = own(dir.path(), 100, "x.n");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let mut manager = gui::manager(&app);
    // 제품의 GUI 부팅처럼 매니저가 플러그인 번역을 등록하게 한다.
    manager.set_i18n_registrar(std::sync::Arc::new(crate::i18n::BinI18nRegistrar));
    manager.install_packages_for_test(vec![old]);
    assert!(manager.start_one_enabled(OWN), "옛 판이 뜨지 않았다");
    app.plugin_manager = Some(manager);
    let mut engine = gui::engine_with(PluginSettingValue::Integer(3));
    engine
        .runtime
        .settings
        .set_plugin_setting(OWN, "n", PluginSettingValue::Integer(80));
    app.install_pending_engine(engine);
    drop(app.pump_plugin_manager(Instant::now()));
    assert_eq!(
        value(&app),
        Some(PluginSettingValue::Integer(80)),
        "옛 선언에 맞는 값을 바꿨다"
    );

    let mgr = app.plugin_manager.as_mut().expect("manager");
    let swap = mgr.begin_file_swap(OWN, true);
    assert!(swap.swapping, "떠 있는 옛 판을 멈추지 않았다");
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || mgr.poll_file_retirement(OWN)),
        "옛 판의 회수가 끝나지 않았다"
    );
    let new = own(dir.path(), 50, NEW_KEY);
    std::fs::create_dir_all(dir.path().join_local("lang")).expect("lang dir");
    std::fs::write(
        dir.path().join_local("lang").join_local("en.toml"),
        format!("[x]\nupgrade_conform_i18n_label = \"{LABEL}\"\n"),
    )
    .expect("en.toml");
    let written = Written {
        item: BuiltinUpgradeItem {
            id: OWN.into(),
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
    assert_eq!(value(&app), Some(PluginSettingValue::Integer(50)));

    // 경고는 workspace 가 있는 엔진에 옮겨 본문을 읽는다.
    let mut session = crate::state::tests::test_state().1;
    let mut target = session.borrow_mut();
    app.services.plugin_settings_notices.deliver(&mut target);
    let bodies: Vec<String> = target
        .live
        .notifications
        .all()
        .map(|n| n.body.clone())
        .collect();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains(LABEL) && !bodies[0].contains(NEW_KEY),
        "the warning names the item with the new bundle's translation: {}",
        bodies[0]
    );
    gui::shut_down(&mut app);
}

#[test]
fn a_new_bundle_starts_without_a_swap_only_when_enabled() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_new_bundle_starts_without_a_swap_only_when_enabled",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    for enabled in [false, true] {
        let dir = tempfile::tempdir().expect("plugin dir");
        let mut app = gui::app(&event_loop, &home);
        let manager = gui::manager(&app);
        let mut config = manager.config.clone();
        if !enabled {
            config.disable(ID);
        }
        app.plugin_manager = Some(manager);
        let written = Written {
            item: BuiltinUpgradeItem {
                id: ID.into(),
                action: BuiltinUpgradeAction::Reinstalled {
                    version: "1.0.0".into(),
                    was_restarted: false,
                    restart_error: None,
                },
            },
            package: Some(plugin::write_plugin(dir.path(), 50)),
            config,
            changed: true,
            uncertain: false,
        };
        let item = app.apply_builtin_written(written, false, false, None);
        assert!(matches!(item.action, BuiltinUpgradeAction::Reinstalled {
            was_restarted, restart_error: None, ..
        } if was_restarted == enabled));
        assert_eq!(app.plugin_manager.as_ref().unwrap().is_running(ID), enabled);
        gui::shut_down(&mut app);
    }
}
