//! 실제 X11 창과 GPU로 창을 닫았다 다시 여는 흐름을 본다. winit은 프로세스마다 이벤트 루프 하나만 허용하므로
//! 시험마다 자식 프로세스에서 돈다.
use super::*;
use crate::app::event::WindowRequestOrigin;
use crate::gpu::debug_surface::debug_fail_next_inits;

fn run(engines: usize, body: impl FnOnce(&mut App, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let mut event_loop = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    for _ in 0..engines {
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
    }
    let mut body = Some(body);
    // reason: One Resumed turn's ActiveEventLoop is enough; pump_app_events needs a handler.
    #[allow(deprecated)]
    event_loop.pump_events(Some(Duration::ZERO), |event, active| {
        if matches!(event, winit::event::Event::Resumed)
            && let Some(body) = body.take()
        {
            for _ in 0..engines {
                crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
            }
            body(&mut app, active);
        }
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

fn fault(app: &App) {
    let view = app.view.views.values().next().expect("an open window");
    view.base().gpu.debug_fault_device();
}

fn until(app: &mut App, active: &ActiveEventLoop, done: impl Fn(&App) -> bool) {
    assert!(tasty_utils::test_wait::holds_by(
        Instant::now() + Duration::from_secs(30),
        || {
            app.drive_gpu_outage(active);
            done(app)
        }
    ));
}

fn open_engines(app: &App) -> Vec<EngineId> {
    let views = app.view.views.keys();
    let mut ids: Vec<_> = views.filter_map(|w| app.engines.of_window(*w)).collect();
    ids.sort();
    ids
}

#[test]
fn a_device_error_closes_every_window_and_opens_them_again() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_device_error_closes_every_window_and_opens_them_again",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    run(2, |app, active| {
        let before = open_engines(app);
        assert_eq!(before.len(), 2);
        app.drive_gpu_outage(active);
        assert_eq!(app.view.views.len(), 2, "nothing happens without an error");

        fault(app);
        // 다시 여는 첫 두 시도도 실패한다.
        debug_fail_next_inits(2);
        app.drive_gpu_outage(active);
        assert!(app.view.views.is_empty() && app.gpu_outage.active());
        assert_eq!(app.engines.parked_engines().count(), 2);

        until(app, active, |app| !app.gpu_outage.active());
        assert_eq!(open_engines(app), before);
        assert!(app.gpu_outage.closed.is_empty());
        assert_eq!(app.shared_gpu.device.fault(), None);
        for view in app.view.views.values_mut() {
            let main = view.as_main_mut().expect("a main window");
            assert_eq!(
                main.state.toasts.kinds(),
                [crate::adapters::ui::ToastKind::Warning]
            );
        }
    });
}

#[test]
fn a_requested_window_is_tried_at_once_and_brings_back_the_others() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_requested_window_is_tried_at_once_and_brings_back_the_others",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    run(2, |app, active| {
        let before = open_engines(app);
        fault(app);
        app.drive_gpu_outage(active);
        app.gpu_outage.plan.phase = Phase::Headless {
            next_at: Instant::now() + HEADLESS_INTERVAL,
        };
        debug_fail_next_inits(1);
        let refused = app.create_new_window(active, WindowRequestOrigin::Agent);
        assert!(refused.is_err() && app.view.views.is_empty());
        assert_eq!(app.engines.parked_engines().count(), 2);

        let opened = app.create_new_window(active, WindowRequestOrigin::Agent);
        assert!(opened.is_ok(), "{opened:?}");
        app.drive_gpu_outage(active);
        assert_eq!(open_engines(app), before);
        assert!(!app.gpu_outage.active());
    });
}

#[test]
fn booting_without_a_gpu_finishes_and_opens_the_window_later() {
    if crate::test_support::rerun_alone_in_temp_home(
        module_path!(),
        "booting_without_a_gpu_finishes_and_opens_the_window_later",
    ) {
        return;
    }
    run(0, |app, active| {
        debug_fail_next_inits(u32::MAX);
        let window = active
            .create_window(App::boot_window_attributes())
            .expect("isolated X11 window");
        let settings = crate::settings::Settings::default();
        app.begin_boot(
            std::sync::Arc::new(window),
            None,
            settings,
            Instant::now(),
            true,
            false,
        );
        assert!(app.gpu_outage.active());
        assert!(tasty_utils::test_wait::holds_by(
            Instant::now() + Duration::from_secs(60),
            || {
                app.drive_gpu_outage(active);
                app.drive_boot_frame(active);
                app.boot.is_none()
            }
        ));
        assert!(!app.state.boot_error_mode && app.view.views.is_empty());
        assert_eq!(app.engines.parked_engines().count(), 1);

        debug_fail_next_inits(0);
        app.gpu_outage.plan.move_next(Instant::now());
        until(app, active, |app| !app.gpu_outage.active());
        assert_eq!(app.view.views.len(), 1);
    });
}
