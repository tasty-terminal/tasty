//! Draw a terminal through both product GPU paths using only detached display data.
use super::GpuState;
use crate::model::{PhysicalPx, PhysicalRect};
use crate::state::focusing::surface_focus::TerminalFocusPaint;
use crate::state::terminal_view::{TerminalDisplay, TerminalPaintRegion};
use std::sync::Arc;
use tasty_terminal::{Terminal, TerminalViewport};
use tasty_utils::local_path::LocalPathExt as _;

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn render_and_capture_terminal_pixels_without_an_engine_session() {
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
            window,
            &settings.appearance,
            settings.theme_runtime(),
            settings.general.wheel_line_scroll,
            events.create_proxy(),
        )
        .await
        .unwrap()
    });
    let mut terminal = Terminal::new_detached(10, 4);
    terminal.feed_bytes(b"\x1b[48;2;255;0;0m    \r\n\x1b[48;2;0;0;255m    ");
    let rect = PhysicalRect {
        x: PhysicalPx(0.),
        y: PhysicalPx(0.),
        width: PhysicalPx(gpu.renderer.cell_width() * 10.),
        height: PhysicalPx(gpu.renderer.cell_height() * 4.),
    };
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("detached_terminal_frame"),
        size: wgpu::Extent3d {
            width: gpu.size.width,
            height: gpu.size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: gpu.config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target = texture.create_view(&Default::default());
    let display = TerminalDisplay::capture(&terminal, TerminalViewport::LIVE, false);
    let screenshot = TerminalDisplay::capture(&terminal, TerminalViewport::LIVE, false);
    drop(terminal);
    let region = TerminalPaintRegion {
        id: 1,
        rect,
        display,
        focus: TerminalFocusPaint {
            bed_focused: false,
            cursor_suppressed: false,
            show_cursor: false,
        },
    };
    gpu.render_terminals(
        &target,
        vec![region],
        1.,
        true,
        None,
        None,
        None,
        None,
        None,
    );
    let dir = tempfile::tempdir().unwrap();
    let frame = dir.path().join_local("frame.png");
    let capture = dir.path().join_local("capture.png");
    gpu.capture_frame_to_png(&texture, gpu.size.width, gpu.size.height, &frame);
    gpu.capture_surface_to_png(screenshot, true, &capture);
    let line = gpu.renderer.cell_height() as u32;
    for path in [frame, capture] {
        let pixels = image::open(&path).unwrap().into_rgb8();
        assert_eq!(
            pixels.get_pixel(2, line / 2).0,
            [255, 0, 0],
            "{}",
            path.display()
        );
        assert_eq!(
            pixels.get_pixel(2, line + line / 2).0,
            [0, 0, 255],
            "{}",
            path.display()
        );
    }
}
