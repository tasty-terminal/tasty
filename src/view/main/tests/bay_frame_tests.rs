//! Run separately on an isolated X11 server. winit allows one loop per process.
use super::{GpuState, MainView};
use crate::adapters::ui;
use crate::app::frame::frame_effect::{FrameEffect, GeometryEffect};
use std::sync::Arc;
use winit::event::{ElementState, MouseButton};

fn paint(view: &mut MainView, read: &crate::runtime::engine::engine_read::EngineRead<'_>) {
    let base = &mut view.base;
    let native = base.gpu.begin_native_frame();
    let frame = base
        .gpu
        .prepare_frame(native, &mut view.state, read, &base.winit, None, None);
    base.gpu
        .submit_frame(&mut view.state, &base.winit, frame, None, None, None, None)
        .unwrap();
}

#[test]
#[ignore = "requires an isolated X11 display and GPU adapter"]
fn bay_product_frame() {
    let display = std::env::var("TASTY_E2E_DISPLAY").expect("isolated test display");
    assert_eq!(std::env::var("DISPLAY").unwrap(), display);
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    #[allow(deprecated)]
    let window = Arc::new(
        events
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(true)
                    .with_inner_size(winit::dpi::PhysicalSize::new(1280, 800)),
            )
            .unwrap(),
    );
    let settings = crate::settings::Settings::default();
    let instance = Arc::new(crate::app::new_gpu_instance());
    let gpu = pollster::block_on(async {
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
    let (state, mut session) = crate::state::tests::test_mirror_state();
    session.runtime.settings.bars = ui::chrome::bars::sidebar_on("right");
    let mut view = MainView::new(gpu, state, window, events.create_proxy(), None);
    let engine = session.as_ref();
    let read = engine.read();
    let sid = read.live_surface_ids().into_iter().next().unwrap();
    let mut widths = vec![];
    for visible in [true, false] {
        view.state.sidebar_visible = [visible; 2];
        view.prepare_redraw(&read, false);
        let width = view.compute_terminal_rect().width.value();
        widths.push(width);
        let columns = view
            .state
            .take_pending_intents()
            .into_iter()
            .find_map(|intent| match intent.body {
                crate::intent::Intent::Frame(FrameEffect::Geometry(GeometryEffect::Resize {
                    targets,
                })) => targets.first().map(|(_, target)| target.cols),
                _ => None,
            });
        assert_eq!(
            columns,
            Some((width / view.base.gpu.cell_width()).floor() as usize),
            "resize must use this frame's work area"
        );
    }
    assert!(widths[0] < widths[1]);
    paint(&mut view, &read);
    paint(&mut view, &read);
    let tab = view.state.sidebar_reopen_shown[1].unwrap();
    let _draft = crate::state::tests::select_pending_draft_for(&mut view.state, &read, |anchor| {
        crate::ipc::stream::StructuralOp::SplitPane {
            placement: Default::default(),
            anchor_surface_id: anchor,
            direction: crate::ipc::stream::SplitAxis::Vertical,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        }
    });
    let id = view
        .state
        .pending_regions(&read, view.compute_terminal_rect(), 1.0)[0]
        .0;
    let pending = ui::chrome::tab_bar::pending_pane_tab_bar_layer(id.0);
    let banner = view.state.banner_layer.expect("banner layer");
    // egui clears sublayer relations at the end of the pass.
    // Assert after submission so a failed check never unwinds through a live GPU frame.
    let grouped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = grouped.clone();
    view.base.gpu.egui_ctx.on_end_pass(
        "pending tab order",
        Arc::new(move |ctx| {
            let parent = ctx.memory(|m| m.areas().parent_layer(pending));
            observed.store(parent == Some(banner), std::sync::atomic::Ordering::Relaxed);
        }),
    );
    paint(&mut view, &read);
    assert!(
        grouped.load(std::sync::atomic::Ordering::Relaxed),
        "pending tab must join the foreground group"
    );
    let ctx = &view.base.gpu.egui_ctx;
    let point = egui::pos2(tab.right() - 2.0, tab.center().y);
    assert_eq!(
        ctx.layer_id_at(point),
        Some(ui::chrome::sidebar::reopen::reopen_layer_id(1))
    );
    view.cursor_position = Some(winit::dpi::PhysicalPosition::new(
        point.x as f64,
        point.y as f64,
    ));
    assert!(
        !view.begin_os_resize_press(ElementState::Pressed, MouseButton::Left, false),
        "reopen tab owns press"
    );
    view.cursor_position = Some(winit::dpi::PhysicalPosition::new(1279.0, 650.0));
    assert!(
        view.begin_os_resize_press(ElementState::Pressed, MouseButton::Left, false),
        "empty band resizes"
    );
    assert!(view.begin_os_resize_press(ElementState::Released, MouseButton::Left, false));
    let page = crate::plugin_bridge::remote_surface::RemoteSurface::new(
        sid,
        "markdown",
        "com.tasty.markdown".into(),
        "md".into(),
    );
    page.set_webview_request(Some("about:blank".into()), None, true, false);
    session.install_surface_object(sid, Box::new(page));
    view.state.attach_pending = Default::default();
    let clips =
        crate::app::webview::webview_sync::sync_halted_clipping(&mut view, &session.as_ref());
    assert!(!clips[&sid].is_empty(), "reopen tab clips the halted page");
    view.state.sidebar_reopen_shown = [None; 2];
    let cleared =
        crate::app::webview::webview_sync::sync_halted_clipping(&mut view, &session.as_ref());
    assert!(cleared[&sid].is_empty());
}
