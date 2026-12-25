//! 설정 창에서 쓰고 있는 테마를 업데이트한 뒤 새 창을 열고 설정 창을 취소하거나 저장할 때의 화면 색을 잰다. 창과 GPU를
//! 실제로 만들고 제품 함수(`open_settings_modal`, `create_new_window`, `close_active_modal`)를 부른다. 시험이 대신하는
//! 것은 두 가지다. 파일을 바꾸고 설치 완료를 넣는 것이 Hub 다운로드를 대신하고, 푸터 단추의 결과를 넣는 것이 클릭을
//! 대신한다. 새 창은 보관된 엔진을 꺼내 바로 등록되므로 저널에서 엔진을 새로 만드는 경로는 지나지 않는다.
//! 전역 테마와 프로세스에 하나뿐인 winit `EventLoop`를 쓰므로 시험마다 새 프로세스에서 혼자 돈다.

use std::path::PathBuf;

use winit::event_loop::ActiveEventLoop;

use super::boot_apply_theme;
use crate::app::App;
use crate::app::event::WindowRequestOrigin;
use crate::settings::Settings;
use crate::test_support::{IsolatedHome, rerun_alone};
use crate::theme::{PartialSurfaceTheme, theme};
use tasty_utils::local_path::LocalPathExt as _;

/// 플러그인이 기본색을 선언한 surface 종류.
const KIND: &str = "chart";
const OLD: &str = "[palette]\nbase = \"#101010\"\n[surfaces.chart]\nfocused_bg = \"#111111\"\n";
const NEW: &str = "[palette]\nbase = \"#303030\"\n[surfaces.chart]\nfocused_bg = \"#333333\"\n";
/// 팔레트는 그대로이고 surface 색만 빠졌다.
const WITHOUT_SURFACE: &str = "[palette]\nbase = \"#101010\"\n";

fn write_theme(id: &str, text: &str) {
    let file: PathBuf = tasty_themes::themes_dir()
        .expect("home")
        .join_local(format!("{id}.toml"));
    std::fs::create_dir_all(file.parent().expect("dir")).expect("themes dir");
    std::fs::write(&file, text).expect("theme file");
}

/// 화면의 바탕색과 [`KIND`]의 바탕색. 사용자가 고친 crust는 어느 때나 화면에 있어야 한다.
fn on_screen() -> (String, String) {
    let theme = theme();
    assert_eq!(theme.crust, own());
    (theme.base.to_hex(), theme.surface(KIND).focused_bg.to_hex())
}

fn colors(base: &str, surface: &str) -> (String, String) {
    (base.to_string(), surface.to_string())
}

/// 사용자가 고친 색.
fn own() -> tasty_type_appearance::color::HexColor {
    Settings::default().appearance.theme_base.red
}

/// 플러그인이 [`KIND`]에 선언한 색.
fn declared() -> tasty_type_appearance::color::HexColor {
    Settings::default().appearance.theme_base.green
}

/// 출처 표가 없는 설정. 표를 저장하기 전의 설정 파일이 이 모습이다.
fn without_sources(mut settings: Settings) -> Settings {
    settings.appearance.theme_base = tasty_themes::mocha_fallback_colors();
    settings
}

fn using_ocean() -> Settings {
    let mut settings = Settings::default();
    settings.appearance.theme = "ocean".to_string();
    settings.appearance.theme_overrides.crust = Some(own());
    settings
}

/// 엔진 셋을 보관한 App으로 `body`를 부른다. `prepare`는 엔진을 만든 뒤에 부른다. 시험용 엔진이 이 스레드의 홈을
/// 바꾸기 때문이다.
fn with_app(prepare: impl FnOnce(&mut App), body: impl FnOnce(&mut App, &ActiveEventLoop)) {
    with_engines(
        |app| {
            for _ in 0..3 {
                let (state, session) = crate::state::tests::test_state();
                app.engines.park_for_test(state, session);
            }
            prepare(app);
        },
        body,
    );
}

/// `prepare`가 엔진을 보관한 App으로 `body`를 부른다.
fn with_engines(prepare: impl FnOnce(&mut App), body: impl FnOnce(&mut App, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = IsolatedHome::new();
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    prepare(&mut app);
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(std::time::Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        if let Some(body) = body.take() {
            body(&mut app, active);
        }
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

fn open_window(app: &mut App, active: &ActiveEventLoop) {
    let before = app.workspace_window_count();
    app.create_new_window(active, WindowRequestOrigin::Agent)
        .expect("a new window");
    assert_eq!(app.workspace_window_count(), before + 1);
}

/// 앱이 [`OLD`] 테마를 쓰는 `settings`로 시작했고 플러그인이 [`KIND`]의 색을 선언했다.
fn start_with(app: &mut App, mut settings: Settings) {
    write_theme("ocean", OLD);
    assert_eq!(boot_apply_theme(&mut settings), None);
    for session in app.engines.all_sessions_mut() {
        session.runtime.settings = settings.clone();
    }
    app.services.submit_settings_save(settings, None, None);
    tasty_themes::add_plugin_surface_default(
        KIND,
        PartialSurfaceTheme {
            focused_bg: Some(declared()),
            ..Default::default()
        },
    );
}

/// 설정 창을 열고 파일을 `updated`로 업데이트한다.
fn open_settings_and_update(app: &mut App, active: &ActiveEventLoop, updated: &str) {
    app.open_settings_modal(active);
    write_theme("ocean", updated);
    settings_view(app).end_theme_update_for_test("ocean");
}

fn close_settings(app: &mut App, save: bool) {
    settings_view(app).press_footer_for_test(save);
    app.close_active_modal();
    assert!(app.view.active_modal_id().is_none());
}

/// `settings`로 [`OLD`] 테마를 쓰는 앱에서 파일을 `updated`로 업데이트하고 새 창을 연 뒤 설정 창을 닫는다.
/// 업데이트와 새 창 뒤의 색은 그대로여야 한다. 닫고 나서 창을 하나 더 연 뒤의 색을 돌려준다.
fn update_open_and_close(settings: Settings, updated: &str, save: bool) -> (String, String) {
    let mut seen = None;
    with_app(
        |app| start_with(app, settings),
        |app, active| {
            let running = colors("#101010", "#111111");
            open_window(app, active);
            assert_eq!(on_screen(), running, "the first window");

            open_settings_and_update(app, active, updated);
            assert_eq!(on_screen(), running, "updated and not saved");

            open_window(app, active);
            assert_eq!(on_screen(), running, "a new window before the save");

            // 설정 창은 고른 UI 배율을 저장하기 전에 적용한다. 초안의 테마 색은 함께 적용되지 않는다.
            let mut scaled = app.services.latest_settings().expect("submitted").clone();
            scaled.appearance.ui_scale = "large".to_string();
            app.cascade_settings_updated(scaled, &crate::intent::IntentOrigin::System, None);
            assert_eq!(theme().ui_zoom, 1.2);
            assert_eq!(on_screen(), running, "a UI scale applied before the save");

            close_settings(app, save);
            let closed = on_screen();
            open_window(app, active);
            assert_eq!(on_screen(), closed, "a new window after the close");
            seen = Some(closed);
        },
    );
    seen.expect("the body ran")
}

fn settings_view(app: &mut App) -> &mut crate::view::SettingsView {
    let id = app.view.active_modal_id().expect("the settings window");
    app.view
        .views
        .get_mut(&id)
        .and_then(|view| view.as_any_mut().downcast_mut())
        .expect("a SettingsView")
}

#[test]
fn cancelling_an_updated_theme_after_a_new_window_keeps_the_running_colors() {
    if rerun_alone(
        module_path!(),
        "cancelling_an_updated_theme_after_a_new_window_keeps_the_running_colors",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(using_ocean(), NEW, false),
        colors("#101010", "#111111")
    );
}

#[test]
fn saving_an_updated_theme_after_a_new_window_uses_the_new_colors() {
    if rerun_alone(
        module_path!(),
        "saving_an_updated_theme_after_a_new_window_uses_the_new_colors",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(using_ocean(), NEW, true),
        colors("#303030", "#333333")
    );
}

#[test]
fn cancelling_without_a_source_table_keeps_the_running_surface_colors() {
    if rerun_alone(
        module_path!(),
        "cancelling_without_a_source_table_keeps_the_running_surface_colors",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(without_sources(using_ocean()), NEW, false),
        colors("#101010", "#111111")
    );
}

#[test]
fn saving_without_a_source_table_uses_the_new_surface_colors() {
    if rerun_alone(
        module_path!(),
        "saving_without_a_source_table_uses_the_new_surface_colors",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(without_sources(using_ocean()), NEW, true),
        colors("#303030", "#333333")
    );
}

/// 업데이트가 surface 색을 빼기만 하면 병합한 기본색은 이전과 같다.
#[test]
fn cancelling_an_update_that_drops_a_surface_color_keeps_it() {
    if rerun_alone(
        module_path!(),
        "cancelling_an_update_that_drops_a_surface_color_keeps_it",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(without_sources(using_ocean()), WITHOUT_SURFACE, false),
        colors("#101010", "#111111")
    );
}

#[test]
fn saving_an_update_that_drops_a_surface_color_uses_the_declared_one() {
    if rerun_alone(
        module_path!(),
        "saving_an_update_that_drops_a_surface_color_uses_the_declared_one",
    ) {
        return;
    }
    assert_eq!(
        update_open_and_close(without_sources(using_ocean()), WITHOUT_SURFACE, true),
        colors("#101010", &declared().to_hex())
    );
}

/// 제출한 설정이 없어 파일을 읽는 새 창은 앱을 시작할 때처럼 테마 id를 정규화한 뒤 그 테마의 색을 쓴다.
#[test]
fn a_window_reading_the_file_normalizes_the_theme_id_before_its_colors() {
    if rerun_alone(
        module_path!(),
        "a_window_reading_the_file_normalizes_the_theme_id_before_its_colors",
    ) {
        return;
    }
    with_app(
        |app| {
            write_theme("catppuccin-latte", "[palette]\nbase = \"#202020\"\n");
            write_theme("latte", tasty_themes::LATTE_TOML_TEXT);
            let listed = tasty_themes::rescan().expect("theme catalog");
            for id in ["catppuccin-latte", "latte"] {
                assert!(listed.iter().any(|entry| entry.id == id), "{id}");
            }
            let mut settings = Settings::default();
            settings.appearance.theme = "catppuccin-latte".to_string();
            settings.save().expect("save the settings");
            assert!(app.services.latest_settings().is_none());
        },
        |app, active| {
            open_window(app, active);
            let mut started = Settings::load();
            started.normalize();
            assert_eq!(started.appearance.theme, "latte");
            tasty_themes::apply_theme(&mut started.appearance, "latte");
            let expected = started.appearance.theme_base.base.to_hex();
            assert_ne!(expected, "#202020");
            assert_eq!(theme().base.to_hex(), expected, "every window's color");
            let saved = app.services.latest_settings().expect("the new id is saved");
            assert_eq!(saved.appearance.theme, "latte");
            assert_eq!(saved.appearance.theme_base.base.to_hex(), expected);
        },
    );
}

/// 앱을 최소화하면 설정 창은 닫기를 거치지 않고 사라진다. 그 초안의 surface 색이 다음 저장에 들어가지 않는다.
#[test]
fn a_draft_lost_by_minimizing_is_not_part_of_the_next_save() {
    if rerun_alone(
        module_path!(),
        "a_draft_lost_by_minimizing_is_not_part_of_the_next_save",
    ) {
        return;
    }
    with_app(
        |app| start_with(app, without_sources(using_ocean())),
        |app, active| {
            let running = colors("#101010", "#111111");
            open_window(app, active);
            open_settings_and_update(app, active, WITHOUT_SURFACE);
            app.park_all_windows();
            assert!(app.view.active_modal_id().is_none());

            open_window(app, active);
            assert_eq!(on_screen(), running, "the restored window");
            app.open_settings_modal(active);
            close_settings(app, true);
            assert_eq!(on_screen(), running, "a save without an update");
        },
    );
}

/// 카테고리를 끄는 저장은 저널이 끝난 뒤에 적용된다.
enum WhileWaiting {
    ReopenSettings,
    UpdateAgain,
    CancelSettings,
    OpenQuit,
}

/// surface 색을 뺀 업데이트와 카테고리 끄기를 함께 저장하고, 적용을 기다리는 동안 `then`을 한다. 적용된 뒤에는 저장한
/// 업데이트대로 플러그인이 선언한 색이 보여야 한다.
fn save_and_wait(then: WhileWaiting) {
    with_engines(
        |app| {
            park_journal_engine(app);
            let mut settings = without_sources(using_ocean());
            settings.general.workspace_categories_enabled = true;
            start_with(app, settings);
        },
        |app, active| {
            let running = colors("#101010", "#111111");
            open_window(app, active);
            open_settings_and_update(app, active, WITHOUT_SURFACE);
            settings_view(app)
                .draft_for_test()
                .general
                .workspace_categories_enabled = false;
            close_settings(app, true);
            assert!(categories_enabled(app), "the save must wait");
            assert_eq!(on_screen(), running, "the save waits");

            match then {
                WhileWaiting::ReopenSettings => app.open_settings_modal(active),
                WhileWaiting::UpdateAgain => {
                    let other = OLD.replace("#111111", "#222222");
                    open_settings_and_update(app, active, &other);
                }
                WhileWaiting::CancelSettings => {
                    app.open_settings_modal(active);
                    close_settings(app, false);
                }
                WhileWaiting::OpenQuit => app.open_quit_modal(active),
            }
            assert!(categories_enabled(app), "the save must still wait");

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            assert!(
                tasty_utils::test_wait::holds_by_every(
                    deadline,
                    std::time::Duration::from_millis(1),
                    |last| {
                        if !last {
                            app.poll_journal_application();
                        }
                        !categories_enabled(app)
                    }
                ),
                "the save was never applied"
            );
            assert_eq!(
                on_screen(),
                colors("#101010", &declared().to_hex()),
                "the applied save"
            );
        },
    );
}

fn categories_enabled(app: &App) -> bool {
    let engine = app.engines().windowed_and_parked().next().expect("engine");
    engine.runtime.settings.general.workspace_categories_enabled
}

/// 저널에 등록한 엔진 하나를 보관한다.
fn park_journal_engine(app: &mut App) {
    use crate::runtime::engine::engine_session::{EngineSession, EngineSessionSpec};
    use std::sync::{Arc, Mutex};
    let mut settings = Settings::default();
    crate::app::journal::test_shell::use_quiet_shell(&mut settings);
    let mut session = EngineSession::new_with_ids_and_settings(
        EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: Arc::new(|| {}),
            shared_ids: None,
            layout_slot: Some(1),
            memory: tasty_memory::writer::MemoryAccess::inline(Arc::new(Mutex::new(
                tasty_memory::testing::InMemoryStorage::new(),
            ))),
            runner_registry: Arc::new(tasty_task_runtime::RunnerRegistry::new()),
        },
        settings,
    )
    .expect("engine");
    let selection = crate::runtime::journaling::journal_product::EngineSelection::Slot {
        slot: 1,
        resume: false,
    };
    app.journal
        .begin_engine(&session, selection)
        .expect("begin engine");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            deadline,
            std::time::Duration::from_millis(1),
            |last| {
                if !last {
                    app.journal
                        .poll_bootstrap(&mut [&mut session], None)
                        .expect("bootstrap");
                }
                app.journal.is_ready(session.id)
            }
        ),
        "the journal never took the engine"
    );
    let state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    app.engines.park_for_test(state, session);
}

#[test]
fn a_waiting_save_keeps_its_colors_while_settings_are_open_again() {
    if rerun_alone(
        module_path!(),
        "a_waiting_save_keeps_its_colors_while_settings_are_open_again",
    ) {
        return;
    }
    save_and_wait(WhileWaiting::ReopenSettings);
}

#[test]
fn a_waiting_save_keeps_its_colors_after_another_update() {
    if rerun_alone(
        module_path!(),
        "a_waiting_save_keeps_its_colors_after_another_update",
    ) {
        return;
    }
    save_and_wait(WhileWaiting::UpdateAgain);
}

#[test]
fn a_waiting_save_keeps_its_colors_after_settings_are_cancelled() {
    if rerun_alone(
        module_path!(),
        "a_waiting_save_keeps_its_colors_after_settings_are_cancelled",
    ) {
        return;
    }
    save_and_wait(WhileWaiting::CancelSettings);
}

#[test]
fn a_waiting_save_keeps_its_colors_under_the_quit_window() {
    if rerun_alone(
        module_path!(),
        "a_waiting_save_keeps_its_colors_under_the_quit_window",
    ) {
        return;
    }
    save_and_wait(WhileWaiting::OpenQuit);
}

/// surface 색만 빠진 업데이트를 저장하고, 이어서 아무것도 바꾸지 않고 저장한다. 저장마다 테마 이벤트를 구독한
/// 플러그인이 받은 수와 WebView를 다시 알리게 됐는지를 돌려준다.
fn announced(settings: Settings) -> [(usize, bool); 2] {
    const PLUGIN: &str = "com.example.theme";
    const SHOWN: u32 = 7;
    let mut seen = Vec::new();
    with_app(
        |app| start_with(app, settings),
        |app, active| {
            open_window(app, active);
            let mut manager =
                crate::app::plugins::plugin_settings_conform::test_support::gui::manager(app);
            let stub = manager.attach_caller_stub_for_test(PLUGIN);
            manager.subscribe_stub_for_test(PLUGIN, "theme.*");
            app.plugin_manager = Some(manager);
            for update in [true, false] {
                if update {
                    open_settings_and_update(app, active, WITHOUT_SURFACE);
                } else {
                    app.open_settings_modal(active);
                }
                for main in app.main_windows_iter_mut() {
                    main.webview_announced.insert(SHOWN);
                }
                stub.drain_requests();
                close_settings(app, true);
                let events = stub
                    .drain_requests()
                    .iter()
                    .filter(|(_, params)| params.to_string().contains("theme."))
                    .count();
                let again = app
                    .main_windows_iter_mut()
                    .all(|main| !main.webview_announced.contains(&SHOWN));
                seen.push((events, again));
            }
        },
    );
    seen.try_into().expect("two saves")
}

#[test]
fn saving_only_a_surface_color_change_is_announced_once() {
    if rerun_alone(
        module_path!(),
        "saving_only_a_surface_color_change_is_announced_once",
    ) {
        return;
    }
    assert_eq!(
        announced(without_sources(using_ocean())),
        [(1, true), (0, false)]
    );
}

/// 출처 표가 있으면 빠진 색도 기본색에 남으므로 화면이 그대로다.
#[test]
fn saving_an_update_that_changes_nothing_on_screen_is_not_announced() {
    if rerun_alone(
        module_path!(),
        "saving_an_update_that_changes_nothing_on_screen_is_not_announced",
    ) {
        return;
    }
    assert_eq!(announced(using_ocean()), [(0, false), (0, false)]);
}

/// 새 창이 없어진 테마를 대체하면 앞서 연 창의 설정도 대체한 테마를 갖는다. 그 설정으로 다시 저장하거나 적용해도 화면의
/// 색이 돌아가지 않는다.
#[test]
fn a_replaced_theme_reaches_the_settings_of_every_open_window() {
    if rerun_alone(
        module_path!(),
        "a_replaced_theme_reaches_the_settings_of_every_open_window",
    ) {
        return;
    }
    with_app(
        |app| start_with(app, using_ocean()),
        |app, active| {
            open_window(app, active);
            let file = tasty_themes::themes_dir()
                .expect("home")
                .join_local("ocean.toml");
            std::fs::remove_file(file).expect("remove the theme");
            tasty_themes::rescan().expect("theme catalog");
            open_window(app, active);
            let replaced = app.services.latest_settings().expect("submitted").clone();
            assert_ne!(replaced.appearance.theme, "ocean");
            let base = theme().base;
            for session in app.engines.all_sessions() {
                let appearance = &session.runtime.settings.appearance;
                assert_eq!(appearance.theme, replaced.appearance.theme);
                assert_eq!(appearance.theme_base, replaced.appearance.theme_base);
                assert_eq!(appearance.theme_base.base, base);
            }
        },
    );
}
