//! 워크스페이스 카테고리를 끄는 설정 작업이 journal 에서 기다리는 동안 플러그인 기동의 맞춤이 끼어들 때, 그 작업이
//! 끝난 뒤의 설정을 잰다. 사용자가 바꾸지 않은 키는 맞춘 값과 카테고리 끄기가 둘 다 남고, 사용자가 같은 키를
//! 유효한 값으로 저장했으면 사용자 값이 남는다. 기다리는 동안 UI 배율을 고르는 경우도 잰다. `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는
//! 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use std::sync::Arc;
use std::time::Instant;

use tasty_settings::PluginSettingValue;

use super::stall_budget::StallBudget;
use crate::app::App;
use crate::app::plugins::plugin_settings_conform::test_support::gui;
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};
use crate::runtime::engine::engine_session::{EngineSession, EngineSessionSpec};

/// 카테고리가 켜져 있고 `n` 이 범위 밖 `15.5` 인 journal 엔진 하나를 parked 로 둔 App.
pub(crate) fn parked_app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> App {
    parked_app_with(event_loop, PluginSettingValue::Number(15.5))
}

/// 카테고리가 켜져 있고 `n` 이 `stored` 인 journal 엔진 하나를 parked 로 둔 App.
fn parked_app_with(
    event_loop: &winit::event_loop::EventLoop<crate::AppEvent>,
    stored: PluginSettingValue,
) -> App {
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let mut app = gui::app(event_loop, &home);
    let mut settings = plugin::settings_with(stored);
    settings.general.workspace_categories_enabled = true;
    super::test_shell::use_quiet_shell(&mut settings);
    let mut session = EngineSession::new_with_ids_and_settings(
        EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: Arc::new(|| {}),
            shared_ids: None,
            layout_slot: Some(1),
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(std::sync::Mutex::new(
                tasty_memory::testing::InMemoryStorage::new(),
            ))),
            runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
        },
        settings,
    )
    .expect("engine");
    app.journal
        .begin_engine(
            &session,
            crate::runtime::journaling::journal_product::EngineSelection::Slot {
                slot: 1,
                resume: false,
            },
        )
        .expect("begin engine");
    let mut stall = StallBudget::new(&app.journal);
    while !app.journal.is_ready(session.id) {
        app.journal
            .poll_bootstrap(&mut [&mut session], None)
            .expect("bootstrap");
        stall.nap("bootstrap");
    }
    let state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    app.engines.park_for_test(state, session);
    app
}

pub(crate) fn parked_settings(app: &App) -> crate::settings::Settings {
    let (_, _, engine) = app.engines.parked_sessions().next().expect("parked engine");
    engine.runtime.settings.clone()
}

/// 기동 기록을 쌓은 시험 플러그인(`n` 0~10)과 그 기록을 꺼내는 일반 루프의 pump 자리.
fn start_and_pump(app: &mut App) {
    start_and_pump_with_max(app, 10);
}

/// 기동 기록을 쌓은 시험 플러그인(`n` 0~`max`)과 그 기록을 꺼내는 일반 루프의 pump 자리.
fn start_and_pump_with_max(app: &mut App, max: i64) {
    let dir = tempfile::tempdir().expect("plugin dir");
    let package = plugin::write_plugin(dir.path(), max);
    let mut manager = gui::manager(app);
    let _stub = manager.start_caller_stub_for_test(&package);
    app.plugin_manager = Some(manager);
    drop(app.pump_plugin_manager(Instant::now()));
}

/// 기다리던 카테고리 끄기가 끝나 parked 엔진의 카테고리가 꺼질 때까지 journal 을 돌린다.
fn finish_category_off(app: &mut App) {
    let mut stall = StallBudget::new(&app.journal);
    while parked_settings(app).general.workspace_categories_enabled {
        app.poll_journal_application();
        stall.nap("category off");
    }
}

fn origin() -> crate::intent::IntentOrigin {
    crate::intent::IntentOrigin::System
}

/// Given 카테고리를 끄는 설정 작업이 기다리는 중(그 사본의 `n` 은 사용자가 건드리지 않은 `15.5`), When 기동 맞춤이
/// `n` 을 `10` 으로 맞춘 뒤 작업이 끝남, Then 엔진과 저장에 넣은 설정에 카테고리 끄기와 맞춘 `n` 이 둘 다 남는다.
#[test]
fn a_pending_category_off_keeps_the_conformed_key_it_did_not_change() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_pending_category_off_keeps_the_conformed_key_it_did_not_change",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app(&event_loop);
    let mut next = parked_settings(&app);
    next.general.workspace_categories_enabled = false;
    app.cascade_settings_updated(next, &origin(), None);
    assert!(
        parked_settings(&app).general.workspace_categories_enabled,
        "카테고리 끄기가 기다리지 않고 바로 적용됐다"
    );

    start_and_pump(&mut app);
    assert_eq!(
        parked_settings(&app).plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(10))
    );
    finish_category_off(&mut app);

    let after = parked_settings(&app);
    assert_eq!(
        after.plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(10)),
        "끝난 작업이 맞춘 값을 되돌렸다"
    );
    let submitted = app.services.latest_settings().expect("submitted settings");
    assert!(!submitted.general.workspace_categories_enabled);
    assert_eq!(
        submitted.plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(10))
    );
}

/// Given 사용자가 `n` 을 유효한 `7` 로 저장하며 카테고리를 끄는 작업이 기다리는 중, When 기동 맞춤이 엔진의 `15.5`
/// 를 `10` 으로 맞춘 뒤 작업이 끝남, Then 사용자 값 `7` 이 남는다.
#[test]
fn a_pending_category_off_keeps_the_users_value_of_the_same_key() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_pending_category_off_keeps_the_users_value_of_the_same_key",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app(&event_loop);
    let mut next = parked_settings(&app);
    next.general.workspace_categories_enabled = false;
    next.plugin_settings
        .entry(ID.into())
        .or_default()
        .insert("n".into(), PluginSettingValue::Integer(7));
    app.cascade_settings_updated(next, &origin(), None);

    start_and_pump(&mut app);
    assert_eq!(
        parked_settings(&app).plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(10))
    );
    finish_category_off(&mut app);

    let after = parked_settings(&app);
    assert!(!after.general.workspace_categories_enabled);
    assert_eq!(
        after.plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(7)),
        "사용자가 저장한 값을 맞춘 값이 밀어냈다"
    );
}

/// Given 저장값 `80`(옛 선언 `max=100` 에 맞음)에서 사용자가 `n` 을 `50` 으로 저장하며 카테고리를 끄는 작업이 기다리는
/// 중, When 그 작업이 끝나기 전에 `max=50` 기동(엔진 `80 → 50`, 사용자 값과 같아짐)과 `max=40` 기동(엔진 `50 → 40`)의
/// 맞춤이 차례로 옴, Then 끝난 뒤 사용자 값 `50` 이 남는다. 계획 2.4: "사용자가 같은 키를 바꿨으면 2.7과 같이 사용자
/// 값이 이기고 변경분을 잇지 않는다". `max=40` 에 어긋나는 `50` 은 다음 기동의 맞춤이 맡는다.
#[test]
fn a_pending_category_off_keeps_the_users_value_through_later_starts() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_pending_category_off_keeps_the_users_value_through_later_starts",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app_with(&event_loop, PluginSettingValue::Integer(80));
    let mut next = parked_settings(&app);
    next.general.workspace_categories_enabled = false;
    next.plugin_settings
        .entry(ID.into())
        .or_default()
        .insert("n".into(), PluginSettingValue::Integer(50));
    app.cascade_settings_updated(next, &origin(), None);

    for (max, engine) in [(50, 50), (40, 40)] {
        start_and_pump_with_max(&mut app, max);
        assert!(
            parked_settings(&app).general.workspace_categories_enabled,
            "카테고리 끄기가 맞춤 전에 끝났다(max={max})"
        );
        assert_eq!(
            parked_settings(&app).plugin_setting(ID, "n"),
            Some(&PluginSettingValue::Integer(engine)),
            "max={max}"
        );
    }
    finish_category_off(&mut app);

    let after = parked_settings(&app);
    assert!(!after.general.workspace_categories_enabled);
    assert_eq!(
        after.plugin_setting(ID, "n"),
        Some(&PluginSettingValue::Integer(50)),
        "뒤의 기동 맞춤이 사용자가 저장한 값을 밀어냈다"
    );
}

/// `home` 의 `config.toml` 에 저장된 설정. 시험 빌드의 엔진이 이 스레드에 제 홈을 세우므로 홈을 짚어 읽는다.
pub(super) fn saved_settings(home: &std::path::Path) -> crate::settings::Settings {
    tasty_utils::path::push_home_override(home.to_path_buf());
    let settings = crate::settings::Settings::load();
    tasty_utils::path::pop_home_override();
    settings
}

/// 설정 저장을 모두 거둔다. 요청에 답하는 것도 이때다.
fn settle_saves(app: &mut App) {
    let settled = tasty_utils::test_wait::holds_by_every(
        Instant::now() + std::time::Duration::from_secs(10),
        std::time::Duration::from_millis(1),
        |_| {
            app.services.poll_file_writer();
            app.settle_settings_saves();
            app.services.settings_save_status().pending == 0
        },
    );
    assert!(settled, "설정 저장이 끝나지 않았다");
}

/// Given 시작 명령을 함께 바꾼 카테고리 끄기 Save 가 구조 변경을 기다리는 중, When 배율을 고름, Then 배율은 바로
/// 적용·저장되고, 구조 변경이 끝나면 함께 Save 한 값과 고른 배율이 모두 적용·저장되며 Save 는 성공으로 끝난다.
/// 구조 변경의 결과가 나왔지만 설정을 아직 적용하지 않은 때(`finished`)에 골라도 같다.
fn a_scale_pick_keeps_the_waiting_save(finished: bool) {
    let _home = crate::test_support::IsolatedHome::new();
    let home = tasty_utils::path::tasty_home().expect("isolated home");
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = parked_app(&event_loop);
    let opened = parked_settings(&app);
    assert_ne!(opened.appearance.ui_scale, "large");
    let mut next = opened.clone();
    next.general.workspace_categories_enabled = false;
    next.general.startup_command = "saved-with-the-category".into();
    let (done, mut wait) = crate::app::settings::settings_change::pair(Arc::new(|| {}));
    app.cascade_settings_updated(next, &origin(), Some(done));
    if finished {
        let mut stall = StallBudget::new(&app.journal);
        while app.journal.commands.pending_count() > 0 {
            let mut sessions: Vec<_> = app.engines.all_sessions_mut().collect();
            app.journal
                .poll_bootstrap(&mut sessions, None)
                .expect("poll");
            stall.nap("category reset result");
        }
    }

    assert_eq!(app.apply_ui_scale("large".into(), &opened), "large");
    let now = parked_settings(&app);
    assert_eq!(now.appearance.ui_scale, "large");
    assert!(
        now.general.workspace_categories_enabled,
        "배율 선택이 기다리는 Save 를 먼저 적용했다"
    );
    settle_saves(&mut app);
    assert_eq!(saved_settings(&home).appearance.ui_scale, "large");

    let mut stall = StallBudget::new(&app.journal);
    loop {
        app.poll_journal_application();
        if app.journal.commands.pending_count() == 0 {
            break;
        }
        stall.nap("category off");
    }
    settle_saves(&mut app);
    for (place, settings) in [
        ("적용", parked_settings(&app)),
        ("저장", saved_settings(&home)),
    ] {
        assert!(
            !settings.general.workspace_categories_enabled,
            "{place}: 카테고리 끄기가 사라졌다"
        );
        assert_eq!(
            settings.general.startup_command, "saved-with-the-category",
            "{place}"
        );
        assert_eq!(settings.appearance.ui_scale, "large", "{place}");
    }
    match wait.poll() {
        crate::app::settings::settings_change::SettingsPoll::Ready(
            crate::app::settings::settings_change::SettingsOutcome::Applied {
                saved: Ok(()),
                settings,
                ..
            },
        ) => assert_eq!(settings.appearance.ui_scale, "large"),
        crate::app::settings::settings_change::SettingsPoll::Ready(other) => {
            panic!("기다리던 Save 가 성공으로 끝나지 않았다: {other:?}")
        }
        _ => panic!("기다리던 Save 에 답하지 않았다"),
    }
}

#[test]
fn a_scale_picked_while_a_category_off_waits_keeps_both() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_scale_picked_while_a_category_off_waits_keeps_both",
    ) {
        return;
    }
    a_scale_pick_keeps_the_waiting_save(false);
}

#[test]
fn a_scale_picked_before_a_finished_category_off_is_applied_keeps_both() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_scale_picked_before_a_finished_category_off_is_applied_keeps_both",
    ) {
        return;
    }
    a_scale_pick_keeps_the_waiting_save(true);
}
