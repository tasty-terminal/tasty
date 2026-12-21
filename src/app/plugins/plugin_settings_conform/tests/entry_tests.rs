//! GUI 의 기동 입구(설치 완료의 `enable_committed`, 개발용 자동 reload)로 실제 프로세스를 띄운 뒤 일반 루프의 pump
//! 자리가 그 기록을 꺼내 맞추는지, 그리고 pump 밖에서 띄운 플러그인의 hello 를 일반 루프가 마무리하기 전에 값이 맞춰져
//! 있는지 잰다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use std::time::{Duration, Instant};

use tasty_settings::PluginSettingValue;

use super::test_support::gui::{self, pending_value, submitted_value};
use super::test_support::{self as plugin, ID};

/// Given 켜진 채로 설치할 시험 플러그인과 범위 밖 `15.5` 를 든 보류 세션, When 설치 완료가 `enable_committed` 로
/// 띄우고 일반 루프가 돎, Then 설치가 성공하고 보류 세션과 저장에 넣은 설정이 `10` 이다.
#[test]
fn an_install_start_is_conformed_by_the_next_pump() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_install_start_is_conformed_by_the_next_pump",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let dir = plugin::install_in_home(&home, 10, true);
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    app.plugin_manager = Some(gui::manager(&app));
    app.install_pending_engine(gui::engine_with(PluginSettingValue::Number(15.5)));

    let done = crate::app::plugins::plugin_file_lifecycle::Reply::default();
    let completion = done.clone();
    app.enqueue_plugin_install(
        dir.clone(),
        crate::app::plugins::plugin_glue::install_trust::InstallChoice::AllowUnverified,
        None,
        false,
        move |_, result| completion.finish(result),
    )
    .expect("install accepted");
    let mut reply = None;
    gui::tick_until(
        &mut app,
        "설치로 띄운 기동이 맞춰지지 않았다",
        |app| {
            if reply.is_none() {
                reply = done.poll();
            }
            reply.is_some() && pending_value(app) == Some(PluginSettingValue::Integer(10))
        },
    );
    assert_eq!(reply.expect("reply").expect("install")["installed"], ID);
    // 설치본의 폴더(설치가 옮겼으면 옮긴 곳)에서 뜬 프로세스를 센다.
    let installed = app
        .plugin_manager
        .as_ref()
        .and_then(|manager| {
            manager
                .packages()
                .iter()
                .find(|package| package.manifest.id == ID)
                .map(|package| package.dir.clone())
        })
        .expect("installed package");
    assert_eq!(plugin::wait_started_pids(&installed, 1).len(), 1);
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
    gui::shut_down(&mut app);
}

/// Given pump 밖에서 띄운 시험 플러그인과 범위 밖 `15.5` 를 든 보류 세션, When 일반 루프의 pump 자리가 그 플러그인의
/// hello 를 거둠, Then 그 hello 를 마무리하기 전에 보류 세션과 저장에 넣은 설정이 `10` 이고, 마무리 뒤 설정 페이지가
/// 등록된다.
#[test]
fn the_main_loop_conforms_before_it_finalizes_the_started_plugins_hello() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_main_loop_conforms_before_it_finalizes_the_started_plugins_hello",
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
    app.plugin_manager = Some(manager);
    app.install_pending_engine(gui::engine_with(PluginSettingValue::Number(15.5)));

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = false;
    // 기한 뒤 마지막 확인은 pump 없이 본 적이 있는지만 읽는다.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last && !seen {
                let hello = app.pump_plugin_manager(Instant::now());
                if hello.iter().any(|(id, _)| id == ID) {
                    assert_eq!(
                        pending_value(&app),
                        Some(PluginSettingValue::Integer(10)),
                        "hello 를 마무리하기 전에 맞추지 않았다"
                    );
                    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(10)));
                    app.finalize_plugin_hello(hello);
                    seen = true;
                }
            }
            seen
        }),
        "시험 플러그인의 hello 가 오지 않았다"
    );
    assert!(
        app.plugin_manager
            .as_ref()
            .expect("manager")
            .settings_pages
            .iter()
            .any(|entry| entry.plugin_id == ID),
        "hello 마무리가 설정 페이지를 등록하지 않았다"
    );
    gui::shut_down(&mut app);
}

/// Given 개발용 자동 reload 를 켠 매니저에서 옛 판(`max=100`)으로 떠 있고 옛 선언에 맞는 `80`, When 개발자가 판을 다시
/// 만든 것처럼 플러그인 폴더의 실행 파일과 매니페스트(`max=50`)를 새로 쓰고 매니저가 패키지 사본을 새로 읽은 뒤 일반
/// 루프가 돎, Then 자동 reload 가 바뀐 실행 파일을 보고 새 프로세스를 띄우고, 보류 세션과 저장에 넣은 설정이 새 선언에
/// 맞춘 `50` 이다.
#[test]
fn an_auto_reload_start_is_conformed_to_the_refreshed_declaration() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_auto_reload_start_is_conformed_to_the_refreshed_declaration",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = gui::app(&event_loop, &home);
    app.install_pending_engine(gui::engine_with(PluginSettingValue::Integer(80)));
    // 시험 빌드의 엔진은 만들 때 제 홈을 세우므로, 매니저가 패키지를 읽을 그 뒤의 홈에 플러그인을 둔다.
    let dir = plugin::install_in_home(&plugin::current_home(), 100, true);
    let mut manager = gui::manager(&app);
    manager.enable_auto_reload_for_test();
    manager.refresh_packages();
    assert!(manager.start_one_enabled(ID), "옛 판이 뜨지 않았다");
    app.plugin_manager = Some(manager);
    assert_eq!(plugin::wait_started_pids(&dir, 1).len(), 1);
    gui::tick(&mut app);
    assert_eq!(
        pending_value(&app),
        Some(PluginSettingValue::Integer(80)),
        "옛 선언에 맞는 값을 바꿨다"
    );

    plugin::write_plugin(&dir, 50);
    app.plugin_manager
        .as_mut()
        .expect("manager")
        .refresh_packages();
    gui::tick_until(
        &mut app,
        "자동 reload 로 다시 띄운 새 판의 선언으로 맞추지 않았다",
        |app| pending_value(app) == Some(PluginSettingValue::Integer(50)),
    );
    // 새 프로세스는 뜬 뒤 스스로 PID 를 적으므로 기다려 센다.
    assert_eq!(
        plugin::wait_started_pids(&dir, 2).len(),
        2,
        "자동 reload 가 새 프로세스를 띄우지 않았다"
    );
    assert_eq!(submitted_value(&app), Some(PluginSettingValue::Integer(50)));
    gui::shut_down(&mut app);
}
