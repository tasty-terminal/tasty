//! 마법사 창의 크기와, 마법사를 끝낸 뒤 메인 창으로 넘어가는 부팅을 본다.

use super::content_size;
use tasty_type_appearance::theme::Theme;

/// 창의 내용은 제목 줄과 패널로 꽉 찬다. 패널 크기는 그 배율의 Theme이 정한다.
#[test]
fn the_window_holds_the_scaled_panel_and_an_unscaled_titlebar() {
    for scale in [0.85, 1.0, 1.2, 1.25] {
        let base = tasty_themes::mocha_fallback();
        let theme = Theme::with_colors_and_zoom(base.to_colors(), base.is_light, scale);
        let panel = tasty_ui_widgets::setup_wizard_size(&theme);
        let bare = content_size(scale, false);
        assert_eq!((bare.width, bare.height), (panel.x, panel.y), "{scale}");
        let framed = content_size(scale, true);
        assert_eq!(framed.width, bare.width, "{scale}");
        assert_eq!(framed.height, bare.height + 36.0, "{scale}");
    }
    let linux = content_size(1.0, true);
    assert_eq!((linux.width, linux.height), (600.0, 476.0));
}

#[cfg(target_os = "linux")]
mod boot {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::ActiveEventLoop;

    use crate::app::App;
    use crate::app::startup::setup_window::SetupWizardWindow;
    use crate::settings::Settings;

    fn run_app(body: impl FnOnce(&mut App, &ActiveEventLoop)) {
        use winit::platform::pump_events::EventLoopExtPumpEvents;
        let mut event_loop = crate::x11_test_loop::x11_event_loop();
        let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
        let mut body = Some(body);
        // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
        #[allow(deprecated)]
        event_loop.pump_events(Some(Duration::ZERO), |event, active| {
            if matches!(event, winit::event::Event::Resumed)
                && let Some(body) = body.take()
            {
                body(&mut app, active);
            }
        });
        assert!(body.is_none(), "the event loop never resumed");
        app.view.views.clear();
    }

    /// 마법사를 끝내면 창을 바꾸고, 마법사가 저장한 설정을 부팅이 다시 저장하지 않는다. 닫은 창으로 늦게 온
    /// 닫기와 크기 사건은 메인 창의 부팅에 닿지 않는다.
    #[test]
    fn finishing_the_wizard_boots_a_new_window_without_saving_again() {
        if crate::test_support::rerun_alone_in_temp_home(
            module_path!(),
            "finishing_the_wizard_boots_a_new_window_without_saving_again",
        ) {
            return;
        }
        run_app(|app, active| {
            let window = active
                .create_window(winit::window::WindowAttributes::default().with_visible(false))
                .expect("isolated X11 window");
            let settings = Settings::default();
            let setup = SetupWizardWindow::new(Arc::new(window), &settings);
            let wizard = setup.window.id();
            app.setup_window = Some(setup);
            app.boot_after_setup_window(active, settings, true);
            assert!(app.setup_window.is_none());
            let main = app
                .boot
                .as_ref()
                .expect("the main window boots")
                .window
                .id();
            assert_ne!(main, wizard);

            let boot_values = |app: &App| {
                let grid = app.state.boot.as_ref().expect("boot work").boot_grid();
                let surface = app
                    .boot
                    .as_ref()
                    .and_then(|boot| boot.gpu.as_ref())
                    .expect("a resize can only change the boot grid and surface with a GPU")
                    .size();
                (grid, surface)
            };
            let before = boot_values(app);
            assert_ne!(before.1, winit::dpi::PhysicalSize::new(1, 1));

            app.window_event(active, wizard, WindowEvent::CloseRequested);
            app.window_event(
                active,
                wizard,
                WindowEvent::Resized(winit::dpi::PhysicalSize::new(1, 1)),
            );
            assert!(app.state.shutdown.is_none() && !active.exiting());
            assert_eq!(boot_values(app), before, "a late resize reached the boot");

            assert!(tasty_utils::test_wait::holds_by(
                Instant::now() + Duration::from_secs(60),
                || {
                    app.drive_boot_frame(active);
                    app.boot.is_none()
                }
            ));
            let config = Settings::config_path().expect("a config path");
            assert!(
                !config.exists(),
                "the wizard already saved; the boot must not write the settings again"
            );
        });
    }
}
