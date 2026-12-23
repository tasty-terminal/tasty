//! Run the product composition entry without a Tasty app, window, or session.
#![cfg(feature = "gpu")]
use tasty_cell_renderer::{CellRenderer, ViewportSize};
use tasty_type_geometry::{length::PhysicalPx, rect::PhysicalRect};
use tasty_view::composition::{WindowLayers, WindowPaint};
use tasty_view::main_view::MainView;
use tasty_view::terminal_pass::{
    self, TerminalDisplay, TerminalFocusPaint, TerminalPaintRegion, TerminalPassCost,
    TerminalTarget,
};
use winit::dpi::PhysicalSize;

const WIDTH: u32 = 256;
const HEIGHT: u32 = 96;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
struct Canvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    cells: CellRenderer,
    ui: egui_wgpu::Renderer,
    layers: Vec<&'static str>,
    pixels: Vec<u8>,
}
impl WindowLayers for Canvas {
    type Terminals = Vec<TerminalPaintRegion>;
    type Image = wgpu::Texture;
    fn device_queue(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.device, &self.queue)
    }
    fn terminals(
        &mut self,
        view: &wgpu::TextureView,
        regions: Vec<TerminalPaintRegion>,
        opacity: f32,
    ) -> TerminalPassCost {
        self.layers.push("terminals");
        terminal_pass::render_terminals(
            TerminalTarget {
                renderer: &mut self.cells,
                device: &self.device,
                queue: &self.queue,
                view,
                opacity,
                size: PhysicalSize::new(WIDTH, HEIGHT),
            },
            regions,
            true,
            Default::default(),
            false,
        )
    }
    fn meshes(&mut self, _: &wgpu::TextureView) {
        self.layers.push("meshes");
    }
    fn egui(&mut self, view: &wgpu::TextureView, paint: &WindowPaint<'_>, stage: bool) {
        self.layers.push(if stage { "stage" } else { "egui" });
        tasty_view::window_pass::egui(
            &self.device,
            &self.queue,
            &mut self.ui,
            view,
            paint.textures,
            paint.primitives,
            paint.screen,
        );
    }
    fn overlay(&mut self, _: f32) {
        self.layers.push("overlay");
    }
    fn free_textures(&mut self, textures: &egui::TexturesDelta) {
        self.layers.push("free");
        for id in &textures.free {
            self.ui.free_texture(id);
        }
    }
    fn capture_and_present(&mut self, texture: Self::Image, _: bool) {
        self.layers.push("present");
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(WIDTH * HEIGHT * 4),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(WIDTH * 4),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let (sent, done) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sent.send(result).unwrap()
            });
        #[allow(clippy::disallowed_methods)] // reason: 읽기 매핑이 끝나기를 기다린다
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        done.recv().unwrap().unwrap();
        self.pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    }
}

#[test]
#[ignore = "requires a wgpu adapter"]
fn main_window_composes_detached_terminal_and_egui_pixels() {
    let (device, queue) = pollster::block_on(async {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&Default::default())
            .await
            .expect("GPU adapter");
        adapter.request_device(&Default::default()).await.unwrap()
    });
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: FORMAT,
        width: WIDTH,
        height: HEIGHT,
        present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2,
        alpha_mode: wgpu::CompositeAlphaMode::Opaque,
        view_formats: vec![],
        color_space: Default::default(),
    };
    let cells = CellRenderer::new(
        &device,
        &queue,
        FORMAT,
        tasty_font::FontConfig::new(14., "monospace"),
        ViewportSize::of_surface(&config),
    );
    let ui = egui_wgpu::Renderer::new(
        &device,
        FORMAT,
        egui_wgpu::RendererOptions {
            dithering: false,
            ..Default::default()
        },
    );
    let mut canvas = Canvas {
        device,
        queue,
        cells,
        ui,
        layers: vec![],
        pixels: vec![],
    };
    let mut terminal = tasty_terminal::Terminal::new_detached(10, 4);
    terminal.feed_bytes(b"\x1b[48;2;255;0;0m        ");
    let display =
        TerminalDisplay::capture(&terminal, tasty_terminal::TerminalViewport::LIVE, false);
    drop(terminal);
    let region = TerminalPaintRegion {
        id: 1,
        rect: PhysicalRect {
            x: PhysicalPx(0.),
            y: PhysicalPx(0.),
            width: PhysicalPx(canvas.cells.cell_width() * 10.),
            height: PhysicalPx(canvas.cells.cell_height() * 4.),
        },
        display,
        focus: TerminalFocusPaint {
            bed_focused: false,
            cursor_suppressed: false,
            show_cursor: false,
        },
    };
    let ctx = egui::Context::default();
    let mut output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH as f32, HEIGHT as f32),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.layer_painter(egui::LayerId::background()).rect_filled(
                egui::Rect::from_min_max(egui::pos2(180., 10.), egui::pos2(240., 50.)),
                0.,
                egui::Color32::BLUE,
            );
        },
    );
    let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [WIDTH, HEIGHT],
        pixels_per_point: output.pixels_per_point,
    };
    for (regions, expected) in [
        (
            Some(vec![region]),
            vec!["terminals", "meshes", "egui", "overlay", "free", "present"],
        ),
        (None, vec!["stage", "free", "present"]),
    ] {
        let normal = regions.is_some();
        let texture = canvas.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let cost = MainView::paint(
            &mut canvas,
            texture,
            WindowPaint {
                opacity: 1.,
                textures: &output.textures_delta,
                primitives: &jobs,
                screen: &screen,
            },
            regions,
        );
        assert_eq!(cost.is_some(), normal);
        assert_eq!(std::mem::take(&mut canvas.layers), expected);
        assert_eq!(
            canvas
                .pixels
                .chunks_exact(4)
                .any(|p| p[0] > 220 && p[1] < 30 && p[2] < 30),
            normal
        );
        assert!(
            canvas
                .pixels
                .chunks_exact(4)
                .any(|p| p[2] > 220 && p[0] < 30 && p[1] < 30)
        );
    }
    output.textures_delta.clear();
}
