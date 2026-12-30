use super::*;
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID, gui};
use crate::app::settings::settings_share::tests::with_window;
use crate::view::ui::View;
use tasty_ui_widgets::SetupAction;
use tasty_utils::local_path::LocalPathExt as _;
use winit::event::WindowEvent;

fn wizard(app: &mut App) -> &mut SetupWizardView {
    let active = app.view.active_modal().expect("modal");
    assert_eq!(active.kind, ModalKind::SetupWizard);
    app.view
        .views
        .get_mut(&active.id)
        .unwrap()
        .as_any_mut()
        .downcast_mut()
        .unwrap()
}

#[test]
fn setup_is_exclusive_and_closing_or_quitting_cancels_without_saving() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "setup_is_exclusive_and_closing_or_quitting_cancels_without_saving",
    ) {
        return;
    }
    with_window(|rig| {
        crate::i18n::init("en");
        let settings = rig.window();
        rig.app.open_setup_wizard_modal(rig.active);
        assert_eq!(rig.window(), settings);
        rig.app.close_active_modal();
        let revision = rig.app.services.settings_saves_mut().visible();
        let language = tasty_i18n::current_language();
        for quit in [false, true] {
            rig.app.open_setup_wizard_modal(rig.active);
            let id = rig.window();
            rig.app.open_settings_modal(rig.active);
            assert_eq!(rig.window(), id);
            let view = wizard(rig.app);
            view.render();
            let window = &view.base().winit;
            assert!(!window.is_resizable());
            let size = window.inner_size().to_logical::<f32>(window.scale_factor());
            assert_eq!(size, setup_window::content_size(1.0, true));
            view.screen_for_test().language_for_test("ko");
            assert_eq!(tasty_i18n::current_language(), "ko");
            if quit {
                rig.app.handle_quit_requested(rig.active);
                assert_eq!(rig.app.view.active_modal().unwrap().kind, ModalKind::Quit);
                rig.app.close_active_modal();
            } else {
                rig.app.close_active_modal();
            }
            assert_eq!(tasty_i18n::current_language(), language);
            assert_eq!(rig.app.services.settings_saves_mut().visible(), revision);
        }
    });
}

#[test]
fn parking_every_window_cancels_the_setup_wizard() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "parking_every_window_cancels_the_setup_wizard",
    ) {
        return;
    }
    with_window(|rig| {
        crate::i18n::init("en");
        rig.app.close_active_modal();
        let revision = rig.app.services.settings_saves_mut().visible();
        let language = tasty_i18n::current_language();
        rig.app.open_setup_wizard_modal(rig.active);
        wizard(rig.app).screen_for_test().language_for_test("ko");
        assert_eq!(tasty_i18n::current_language(), "ko");
        rig.app.park_all_windows();
        assert_eq!(tasty_i18n::current_language(), language);
        assert_eq!(rig.app.services.settings_saves_mut().visible(), revision);
        assert!(!rig.app.view.is_modal_active());
    });
}

#[test]
fn locked_setup_ignores_close_and_quit_but_forced_close_restores_language() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "locked_setup_ignores_close_and_quit_but_forced_close_restores_language",
    ) {
        return;
    }
    #[derive(Debug)]
    enum Lock {
        Warning,
        Fetch,
        Install,
    }
    with_window(|rig| {
        crate::i18n::init("en");
        rig.app.close_active_modal();
        let mut ctx = crate::view::ViewCtx {
            modal_active: false,
            engine: None,
            plugin_bindings: Default::default(),
        };
        for lock in [Lock::Warning, Lock::Fetch, Lock::Install] {
            rig.app.open_setup_wizard_modal(rig.active);
            let id = rig.window();
            let view = wizard(rig.app);
            let screen = view.screen_for_test();
            screen.language_for_test("ja");
            let finish: Option<Box<dyn FnOnce()>> = match lock {
                Lock::Warning => {
                    screen.warn_for_test();
                    None
                }
                Lock::Fetch => Some(screen.fetch_for_test()),
                Lock::Install => Some(Box::new(screen.installing_for_test())),
            };
            for event in [WindowEvent::CloseRequested, WindowEvent::RedrawRequested] {
                let action = view.handle_event(event, &mut ctx);
                assert!(matches!(action, crate::view::ViewAction::None), "{lock:?}");
                assert!(view.close_locked(), "{lock:?}");
                assert_eq!(tasty_i18n::current_language(), "ja", "{lock:?}");
            }
            rig.app.handle_quit_requested(rig.active);
            assert_eq!(rig.window(), id, "{lock:?}");
            assert!(wizard(rig.app).close_locked(), "{lock:?}");
            assert_eq!(tasty_i18n::current_language(), "ja", "{lock:?}");

            // 경고를 거두는 동작이 처리되기 전에 잠긴 채로 강제 닫기를 시험한다.
            let screen = wizard(rig.app).screen_for_test();
            screen.escape();
            let expected = match lock {
                Lock::Warning => SetupAction::WarningCancel,
                Lock::Fetch | Lock::Install => SetupAction::None,
            };
            assert_eq!(screen.action, expected, "{lock:?}");
            assert!(screen.close_locked(), "{lock:?}");
            assert_eq!(tasty_i18n::current_language(), "ja", "{lock:?}");
            rig.app.close_active_modal();
            assert!(!rig.app.view.is_modal_active(), "{lock:?}");
            assert_eq!(tasty_i18n::current_language(), "en", "{lock:?}");
            if let Some(finish) = finish {
                finish();
            }
        }
    });
}

#[test]
fn setup_finish_registers_installed_plugins_only_after_the_save() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "setup_finish_registers_installed_plugins_only_after_the_save",
    ) {
        return;
    }
    with_window(|rig| {
        rig.app.close_active_modal();
        let dir = plugin::install_in_home(&rig.home, 10, true);
        plugin::approve_in_home(&rig.home, &dir);
        rig.app.plugin_manager = Some(gui::manager(rig.app));
        rig.app.open_setup_wizard_modal(rig.active);
        let view = wizard(rig.app);
        let screen = view.screen_for_test();
        screen.language_for_test("ko");
        screen.install_for_test(ID);
        screen.finish_for_test(None);
        view.render();
        assert!(view.finishing().is_some());
        let lock = tasty_utils::file_replace::lock(&rig.home.join_local("config.toml")).unwrap();
        rig.app.close_active_modal();
        assert!(!rig.app.view.is_modal_active());
        assert!(rig.app.services.settings_saves_mut().pending() > 0);
        assert_eq!(rig.app.plugin_files_pending(), 0);
        drop(lock);
        rig.until("setup registration", |app| {
            app.plugin_manager
                .as_ref()
                .unwrap()
                .packages()
                .iter()
                .any(|p| p.manifest.id == ID)
        });
        assert_eq!(rig.saved_language(), "ko");
        gui::shut_down(rig.app);
    });
}

/// 마법사가 열린 뒤 엔진에서 바뀐 값도 완료 판정에 들어간다. 고친 뒤 같은 창에서 다시 완료할 수 있다.
#[test]
fn setup_checks_the_merged_settings_before_closing_and_allows_retry() {
    use crate::settings::PluginSettingValue;
    use crate::settings_ui::plugin_rules::save_tests::page;

    if crate::test_support::rerun_alone(
        module_path!(),
        "setup_checks_the_merged_settings_before_closing_and_allows_retry",
    ) {
        return;
    }
    with_window(|rig| {
        rig.app.close_active_modal();
        rig.app
            .plugin_manager
            .as_mut()
            .unwrap()
            .settings_pages
            .register(ID.into(), vec![page()]);
        rig.app.open_setup_wizard_modal(rig.active);
        let id = rig.window();
        let revision = rig.app.services.settings_saves_mut().visible();
        for bypass in [true, false] {
            let (_, engine) = rig.app.engines_mut().first_parked_session().unwrap();
            let current = &mut engine.runtime.settings;
            current.set_plugin_setting(
                ID,
                "default_approval_policy",
                PluginSettingValue::Text("never".into()),
            );
            current.set_plugin_setting(ID, "auto_bypass", PluginSettingValue::Bool(bypass));
            // 거절한 프레임의 표면 획득이 끝나야 다음 프레임에서 다시 완료를 누를 수 있다.
            rig.until("wizard ready for Finish", |app| {
                let view = wizard(app);
                view.base_mut().drive_deferred(std::time::Instant::now());
                view.base().ready_to_draw()
            });
            let view = wizard(rig.app);
            view.screen_for_test().finish_for_test(None);
            view.mark_dirty();
            view.render();
            assert!(view.finishing().is_some());
            rig.app.close_active_modal();
            if bypass {
                assert_eq!(rig.window(), id);
                assert!(wizard(rig.app).finishing().is_none());
                assert_eq!(rig.app.services.settings_saves_mut().visible(), revision);
            }
        }
        assert!(!rig.app.view.is_modal_active());
        assert!(rig.app.services.settings_saves_mut().visible() > revision);
        rig.until("save after retry", |app| {
            app.services.settings_saves_mut().pending() == 0
        });
    });
}
