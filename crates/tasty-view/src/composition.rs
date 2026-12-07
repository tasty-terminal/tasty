//! Main-window composition. The target can be a swapchain image or an offscreen
//! texture. Application-specific mesh, overlay and capture adapters run synchronously.
use crate::main_view::MainView;
use crate::terminal_pass::{TerminalPaintRegion, TerminalPassCost};
use std::time::Instant;

pub trait FrameImage {
    fn texture(&self) -> &wgpu::Texture;
}
impl FrameImage for wgpu::SurfaceTexture {
    fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }
}
impl FrameImage for wgpu::Texture {
    fn texture(&self) -> &wgpu::Texture {
        self
    }
}

pub struct WindowPaint<'a> {
    pub opacity: f32,
    pub textures: &'a egui::TexturesDelta,
    pub primitives: &'a [egui::ClippedPrimitive],
    pub screen: &'a egui_wgpu::ScreenDescriptor,
}

pub trait WindowLayers {
    type Image: FrameImage;
    fn device_queue(&self) -> (&wgpu::Device, &wgpu::Queue);
    fn terminals(
        &mut self,
        view: &wgpu::TextureView,
        regions: Vec<TerminalPaintRegion>,
    ) -> TerminalPassCost;
    fn meshes(&mut self, view: &wgpu::TextureView);
    fn egui(&mut self, view: &wgpu::TextureView, paint: &WindowPaint<'_>, stage: bool);
    fn overlay(&mut self, pixels_per_point: f32);
    fn free_textures(&mut self, textures: &egui::TexturesDelta);
    fn banners(&mut self, view: &wgpu::TextureView);
    fn capture_and_present(&mut self, output: Self::Image, stage: bool);
}

pub struct PaintCost {
    pub clear_ms: f64,
    pub terminals_ms: f64,
    pub egui_ms: f64,
    pub present_ms: f64,
    pub terminal: TerminalPassCost,
}

impl MainView {
    pub fn paint<L: WindowLayers>(
        layers: &mut L,
        output: L::Image,
        paint: WindowPaint<'_>,
        regions: Option<Vec<TerminalPaintRegion>>,
    ) -> Option<PaintCost> {
        let start = Instant::now();
        let view = output.texture().create_view(&Default::default());
        let (device, queue) = layers.device_queue();
        crate::window_pass::clear(device, queue, &view, paint.opacity);
        let clear_ms = start.elapsed().as_secs_f64() * 1000.;
        let Some(regions) = regions else {
            layers.egui(&view, &paint, true);
            layers.free_textures(paint.textures);
            layers.capture_and_present(output, true);
            return None;
        };
        let start = Instant::now();
        let terminal = layers.terminals(&view, regions);
        let terminals_ms = start.elapsed().as_secs_f64() * 1000.;
        layers.meshes(&view);
        let start = Instant::now();
        layers.egui(&view, &paint, false);
        let egui_ms = start.elapsed().as_secs_f64() * 1000.;
        layers.overlay(paint.screen.pixels_per_point);
        layers.free_textures(paint.textures);
        layers.banners(&view);
        let start = Instant::now();
        layers.capture_and_present(output, false);
        Some(PaintCost {
            clear_ms,
            terminals_ms,
            egui_ms,
            present_ms: start.elapsed().as_secs_f64() * 1000.,
            terminal,
        })
    }
}
