//! A secondary window (settings, presets, plugin list, quit) that cannot get its surface still
//! applies the texture changes of its egui pass, and an early frame while its surface waits
//! neither acquires nor moves the wake. Run separately on an isolated X11 server: winit
//! allows one loop per process.
use super::GpuState;
use std::sync::Arc;
use tasty_view::window::UiPresent;

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn a_secondary_frame_without_a_surface_keeps_its_texture_changes() {
    let display = std::env::var("TASTY_E2E_DISPLAY").expect("isolated test display");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    #[allow(deprecated)]
    let window = Arc::new(
        events
            .create_window(winit::window::Window::default_attributes().with_visible(false))
            .unwrap(),
    );
    let settings = crate::settings::Settings::default();
    let instance = Arc::new(crate::app::new_gpu_instance());
    let mut gpu = pollster::block_on(async {
        let adapter = Arc::new(
            crate::app::select_gpu_adapter(&instance, &window)
                .await
                .unwrap(),
        );
        GpuState::new_shared(
            &instance,
            &adapter,
            window.clone(),
            &settings.appearance,
            settings.theme_runtime(),
            settings.general.wheel_line_scroll,
            events.create_proxy(),
        )
        .await
        .unwrap()
    });
    // The first pass builds the font atlas, so it carries a texture change.
    let output = gpu.run_egui(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| ui.label("settings"));
    });
    assert!(!output.textures_delta.is_empty());
    let atlas = egui::TextureId::default();
    assert!(gpu.egui_renderer.texture(&atlas).is_none());

    gpu.debug_fail_next_acquire(crate::gpu::SurfaceError::Timeout);
    // Dropping a TexturesDelta with changes left in it fails a debug assertion.
    assert_eq!(gpu.finish_egui_frame(&window, output), UiPresent::Missed);
    assert!(gpu.egui_renderer.texture(&atlas).is_some());

    // 대기 중의 이른 프레임은 획득하지 않고 주입한 오류도 쓰지 않는다. 깨울 시각은 그대로다.
    let wake = gpu
        .surface_recovery
        .next_wake()
        .expect("a failed frame reserves a wake");
    gpu.debug_fail_next_acquire(crate::gpu::SurfaceError::Outdated);
    let output = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, output), UiPresent::Missed);
    assert_eq!(gpu.surface_recovery.next_wake(), Some(wake));

    // 시각이 오면 주입한 Outdated로 실패하고, 다음 시도는 표면을 다시 구성할 차례다.
    tasty_utils::time::sleep(wake.saturating_duration_since(std::time::Instant::now()));
    let output = pass(&mut gpu);
    assert_eq!(gpu.finish_egui_frame(&window, output), UiPresent::Missed);
    assert!(gpu.surface_recovery.needs_configure());
    let wake = gpu
        .surface_recovery
        .next_wake()
        .expect("the retry has a wake");
    tasty_utils::time::sleep(wake.saturating_duration_since(std::time::Instant::now()));
    assert_eq!(
        gpu.surface_recovery.step(std::time::Instant::now()),
        tasty_view::surface_recovery::Step::Reconfigure
    );
}

fn pass(gpu: &mut GpuState) -> egui::FullOutput {
    gpu.run_egui(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| ui.label("settings"));
    })
}
