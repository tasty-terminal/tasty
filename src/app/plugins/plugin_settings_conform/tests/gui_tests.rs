//! GUI 의 pump 자리(새 창 보류 루프, 일반 루프의 pump)가 기동 기록을 꺼내 레지스트리의 세션과 저장에 넣는 설정에
//! 맞춘 값을 합치는지 잰다. `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라
//! 새 프로세스에서 혼자 돈다.

use std::collections::BTreeMap;
use std::sync::Arc;

use tasty_settings::PluginSettingValue;

const PLUGIN: &str = "com.example.gui-conform";

fn package() -> tasty_plugin_manifest::PluginPackage {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Conform"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"

[[contributes.settings_pages]]
id = "p"
title_key = "x.p"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 3
max = 10
integer = true
"#
    );
    tasty_plugin_manifest::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/gui-conform"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

/// 플러그인 설정 `n` 을 `value` 로 둔 엔진.
fn engine_with(value: PluginSettingValue) -> crate::runtime::engine::engine_session::EngineSession {
    let mut session =
        crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
            .expect("engine");
    session
        .runtime
        .settings
        .plugin_settings
        .insert(PLUGIN.into(), BTreeMap::from([("n".to_string(), value)]));
    session
}

fn app(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
) -> (crate::app::App, tasty_host_plugin::manager::CallerStub) {
    // 설정 저장이 격리 홈의 파일에 쓰이게 한다(저장은 홈 override 가 없는 worker 스레드에서 돈다).
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let mut app = super::test_support::gui::app(event_loop, &home);
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let stub = manager.start_caller_stub_for_test(&package());
    app.plugin_manager = Some(manager);
    (app, stub)
}

fn pending_value(app: &crate::app::App) -> Option<PluginSettingValue> {
    app.engines
        .pending()
        .and_then(|e| e.runtime.settings.plugin_setting(PLUGIN, "n").cloned())
}

fn submitted_value(app: &crate::app::App) -> Option<PluginSettingValue> {
    app.services
        .latest_settings()
        .and_then(|s| s.plugin_setting(PLUGIN, "n").cloned())
}

/// Given 새 창 보류 세션이 있고 그 뒤 기동 기록이 생김, When 보류 루프의 pump, Then 보류 세션과 저장에 넣은 설정이
/// 맞춘 값이다. 다시 pump 해도 저장을 더 넣지 않는다.
#[test]
fn the_pending_window_pump_conforms_the_pending_session_and_the_save() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_pending_window_pump_conforms_the_pending_session_and_the_save",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (mut app, _stub) = app(&event_loop);
    app.install_pending_engine(engine_with(PluginSettingValue::Number(12.5)));

    app.boot_pump_step_plugins_registered(&[]);
    assert_eq!(pending_value(&app), Some(PluginSettingValue::Integer(10)));
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
    let revision = app.services.settings_save_status().visible;
    app.boot_pump_step_plugins_registered(&[]);
    assert_eq!(
        app.services.settings_save_status().visible,
        revision,
        "맞춘 뒤의 pump 가 저장을 다시 넣었다"
    );
}

/// Given 기동 기록, When 일반 루프의 pump 자리, Then pump 가 돌려준 hello 를 마무리하기 전에 세션 값이 맞춰져 있다.
#[test]
fn the_main_loop_pump_conforms_before_it_returns_the_hellos() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_main_loop_pump_conforms_before_it_returns_the_hellos",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (mut app, _stub) = app(&event_loop);
    app.install_pending_engine(engine_with(PluginSettingValue::Text("x".into())));

    let hello = app.pump_plugin_manager(std::time::Instant::now());
    assert!(hello.is_empty());
    assert_eq!(pending_value(&app), Some(PluginSettingValue::Integer(3)));
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(3)));
    assert!(
        app.services.plugin_settings_notices.has_pending(),
        "창이 아직 없다: 변환 경고는 옮길 창을 기다린다"
    );
}

fn parked_value(app: &crate::app::App) -> Option<PluginSettingValue> {
    app.engines
        .parked_sessions()
        .next()
        .and_then(|(_, _, e)| e.runtime.settings.plugin_setting(PLUGIN, "n").cloned())
}

/// parked 세션 하나와 새 창 보류 세션 하나(둘 다 `n` 이 범위 밖 `12.5`)를 둔 뒤에 기동 기록이 생긴 App.
fn parked_and_pending_then_started(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
) -> (crate::app::App, tasty_host_plugin::manager::CallerStub) {
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let mut app = super::test_support::gui::app(event_loop, &home);
    let parked = engine_with(PluginSettingValue::Number(12.5));
    let state = crate::state::RequestContext::new(
        &parked.as_ref().read(),
        app.services.preset_store.clone(),
    );
    app.engines.park_for_test(state, parked);
    app.install_pending_engine(engine_with(PluginSettingValue::Number(12.5)));
    let mut manager = super::test_support::gui::manager(&app);
    let stub = manager.start_caller_stub_for_test(&package());
    app.plugin_manager = Some(manager);
    (app, stub)
}

/// Given parked 세션과 보류 세션이 생긴 뒤의 기동 기록, When 보류 루프의 pump 자리, Then parked·보류 세션과 저장에
/// 넣은 설정이 모두 맞춘 값이다(보류 루프가 자기 보류 세션만 바꾸지 않는다).
#[test]
fn the_pending_window_pump_conforms_every_session() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_pending_window_pump_conforms_every_session",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (mut app, _stub) = parked_and_pending_then_started(&event_loop);

    app.boot_pump_step_plugins_registered(&[]);
    assert_eq!(pending_value(&app), Some(PluginSettingValue::Integer(10)));
    assert_eq!(
        parked_value(&app),
        Some(PluginSettingValue::Integer(10)),
        "보류 루프의 pump 가 parked 세션을 맞추지 않았다"
    );
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
}

/// Given parked 세션과 보류 세션이 생긴 뒤의 기동 기록, When 일반 루프의 pump 자리, Then parked·보류 세션과 저장에
/// 넣은 설정이 모두 맞춘 값이다.
#[test]
fn the_main_loop_pump_conforms_every_session() {
    if crate::test_support::rerun_alone(module_path!(), "the_main_loop_pump_conforms_every_session")
    {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let (mut app, _stub) = parked_and_pending_then_started(&event_loop);

    drop(app.pump_plugin_manager(std::time::Instant::now()));
    assert_eq!(
        pending_value(&app),
        Some(PluginSettingValue::Integer(10)),
        "일반 루프의 pump 가 보류 세션을 맞추지 않았다"
    );
    assert_eq!(
        parked_value(&app),
        Some(PluginSettingValue::Integer(10)),
        "일반 루프의 pump 가 parked 세션을 맞추지 않았다"
    );
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
}
