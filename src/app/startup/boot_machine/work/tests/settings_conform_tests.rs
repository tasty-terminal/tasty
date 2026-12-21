//! 첫 창 부팅의 기동 입구를 잰다. 부팅 워커가 만든 엔진과 매니저(켜진 플러그인을 띄움)를 받은 부팅 단계가 부팅 pump
//! 앞에서 그 기동의 기록을 꺼내 첫 세션을 맞추고, 부팅 pump 가 그 플러그인의 hello 를 등록할 때도 맞춘 값이다. 부팅
//! 워커 스레드에는 격리 홈이 이어지지 않으므로 워커가 부르는 같은 함수를 시험 스레드에서 불러 그 결과를 넘긴다.
//! 그 함수가 만드는 시험 빌드의 엔진은 새 격리 홈을 세우므로 플러그인은 그 뒤에 그 홈에 두고 다시 찾아 띄운다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use tasty_settings::PluginSettingValue;

use super::*;
use crate::app::plugins::plugin_settings_conform::test_support::gui;
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};

fn first_value(app: &mut crate::app::App) -> Option<PluginSettingValue> {
    app.engines
        .sessions
        .initial_session()
        .and_then(|session| session.runtime.settings.plugin_setting(ID, "n").cloned())
}

fn pages_registered(app: &crate::app::App) -> bool {
    app.plugin_manager.as_ref().is_some_and(|manager| {
        manager
            .settings_pages
            .iter()
            .any(|entry| entry.plugin_id == ID)
    })
}

/// Given 켜진 시험 플러그인과 범위 밖 `15.5` 로 시작하는 첫 엔진, When 부팅 단계가 워커 결과를 받아 부팅 pump 를 돎,
/// Then 첫 단계에서 첫 세션이 `10` 이고, 부팅 pump 가 hello 를 등록한 뒤에도 `10` 이며 저장에 넣은 설정도 `10` 이다.
#[test]
fn the_first_boot_start_is_conformed_before_the_boot_pump_registers_its_hello() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_first_boot_start_is_conformed_before_the_boot_pump_registers_its_hello",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let settings = plugin::settings_with(PluginSettingValue::Number(15.5));
    let spec = FirstBootEngine {
        setup_finished: false,
        cols: 80,
        rows: 24,
        factory: app.terminal_waker(),
        proxy: app.view.proxy.clone(),
        memory_access: app.services.memory_access().clone(),
        runner_registry: Arc::clone(app.services.tasks.runner_registry()),
        layout_slot: app.claim_free_layout_slot(),
        registries: app.services.registries.clone(),
        settings: settings.clone(),
        #[cfg(debug_assertions)]
        input_simulation_enabled: false,
    };
    let (engine, mut manager) = crate::app::startup::window_lifecycle::build_engine_and_plugins(
        spec.clone(),
        app.services.plugin_gauges(),
    )
    .expect("first boot engine");
    // 시험 빌드의 엔진은 만들 때 이 스레드에 제 홈을 세우고, 매니저는 그 뒤 그 홈에서 플러그인을 찾는다. 시험은 그
    // 홈을 미리 알 수 없으므로 엔진을 만든 뒤 그 홈에 플러그인을 두고, 같은 함수가 부르는 `discover_and_start` 로
    // 다시 찾아 띄운다.
    let dir = plugin::install_in_home(&plugin::current_home(), 10, true);
    manager.discover_and_start();
    assert_eq!(
        plugin::wait_started_pids(&dir, 1).len(),
        1,
        "첫 부팅의 매니저가 플러그인을 띄우지 않았다"
    );
    let (tx, rx) = mpsc::channel();
    tx.send(Ok((engine, manager))).expect("built engine");
    // 이룰 수 없는 kind 를 기다리게 해 부팅 pump 를 거듭 돌게 한다.
    let progress = BootProgress {
        setup_finished: false,
        settings,
        settings_origin: tasty_settings::SettingsOrigin::Clean,
        phase: BootPhase::WaitingPlugins {
            started: Instant::now(),
            deadline: Instant::now() + Duration::from_secs(120),
            needed: vec!["start-conform.never".into()],
        },
        boot_t0: Instant::now(),
        db_init_error: None,
        invalid_theme_name: None,
        restored_idx: None,
        journal_plugins_waited: false,
    };
    let (_done, waiting) = settings_change::pair(Arc::new(|| {}));
    let transport = app.bootstrap_transport();
    let mut work = BootWork::new(
        progress,
        spec,
        waiting,
        transport,
        crate::hub::Hub::new(None),
    );
    work.waiting = None;
    work.builder = Some(rx);
    let mut server = None;

    let mut first = true;
    let deadline = Instant::now() + Duration::from_secs(30);
    // 기한 뒤 마지막 확인은 부팅 단계를 돌리지 않고 등록 여부만 읽는다.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last && !pages_registered(&app) {
                work.advance(
                    &mut app.engines.sessions,
                    &mut app.journal,
                    &mut app.services,
                    &mut app.plugin_manager,
                    &mut server,
                );
                assert!(work.error.is_none(), "부팅 단계가 오류로 멈췄다");
                if std::mem::replace(&mut first, false) {
                    assert_eq!(
                        first_value(&mut app),
                        Some(PluginSettingValue::Integer(10)),
                        "부팅 단계가 워커의 기동을 맞추지 않았다"
                    );
                }
            }
            pages_registered(&app)
        }),
        "부팅 pump 가 시험 플러그인의 hello 를 등록하지 않았다"
    );
    assert_eq!(first_value(&mut app), Some(PluginSettingValue::Integer(10)));
    assert_eq!(
        gui::submitted_value(&app),
        Some(PluginSettingValue::Integer(10))
    );
    gui::shut_down(&mut app);
}

/// Given 부팅 단계의 pump 앞 맞춤을 거치지 않은 기동 기록(시험 플러그인)과 범위 밖 `15.5` 를 든 첫 세션, When 부팅
/// pump 단계(`SessionBoot::pump_plugins`)가 그 플러그인의 hello 를 거둠, Then 그 hello 를 돌려줄 때(hello 등록 전)
/// 이미 첫 세션과 저장에 넣은 설정이 `10` 이다. 부팅 pump 도 일반 루프처럼 pump 직후 hello 마무리 전에 맞춘다.
#[test]
fn the_boot_pump_conforms_before_it_registers_the_hello() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_boot_pump_conforms_before_it_registers_the_hello",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let dir = tempfile::tempdir().expect("plugin dir");
    let package = plugin::write_plugin(dir.path(), 10);
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    let mut manager = gui::manager(&app);
    manager.install_packages_for_test(vec![package]);
    assert!(manager.start_one_enabled(ID), "시험 플러그인이 뜨지 않았다");
    let mut session = gui::engine_with(PluginSettingValue::Number(15.5));

    let mut boot = SessionBoot {
        journal: &mut app.journal,
        session: &mut session,
        plugins: Some(&mut manager),
        services: &mut app.services,
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = false;
    // 기한 뒤 마지막 확인은 pump 없이 본 적이 있는지만 읽는다.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last && !seen {
                let hello = boot.pump_plugins();
                if hello.iter().any(|(id, _)| id == ID) {
                    assert_eq!(
                        boot.session.runtime.settings.plugin_setting(ID, "n"),
                        Some(&PluginSettingValue::Integer(10)),
                        "부팅 pump 가 hello 를 등록하기 전에 맞추지 않았다"
                    );
                    seen = true;
                }
            }
            seen
        }),
        "시험 플러그인의 hello 가 오지 않았다"
    );
    assert_eq!(
        gui::submitted_value(&app),
        Some(PluginSettingValue::Integer(10))
    );
    assert!(
        app.services.plugin_settings_notices.has_pending(),
        "부팅 중(workspace 전)의 변환 경고는 첫 창 뒤에 옮기도록 남는다"
    );
    manager.shutdown_all();
}
