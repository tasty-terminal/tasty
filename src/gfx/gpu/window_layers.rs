use super::{
    GpuState, ImePreeditState, MainViewState, PhysicalRect, stall_watchdog,
    surface_frame::SurfaceFrame,
};
use tasty_view::composition::{WindowLayers, WindowPaint};
use tasty_view::terminal_pass::{TerminalPaintRegion, TerminalPassCost};

pub(super) struct MainWindowLayers<'a> {
    pub gpu: &'a mut GpuState,
    pub state: &'a mut MainViewState,
    pub surfaces: Option<&'a SurfaceFrame>,
    pub banners: &'a [(u64, PhysicalRect)],
    pub selection: Option<&'a tasty_selection::TextSelection>,
    pub vi_cursor: Option<(u32, tasty_selection::SelectionPoint)>,
    pub preedit: Option<&'a ImePreeditState>,
    pub link_hover: Option<(u32, &'a tasty_terminal_link::LinkHighlight)>,
    pub overlay_job: Option<crate::state::webview_overlay::OverlayPaintJob>,
}
impl WindowLayers for MainWindowLayers<'_> {
    type Image = wgpu::SurfaceTexture;
    fn device_queue(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.gpu.device, &self.gpu.queue)
    }
    fn terminals(
        &mut self,
        view: &wgpu::TextureView,
        regions: Vec<TerminalPaintRegion>,
    ) -> TerminalPassCost {
        let search = (!self.state.search.matches.is_empty()).then_some(&self.state.search);
        self.gpu.render_terminals(
            view,
            regions,
            self.surfaces.expect("normal frame").reverse_screen,
            self.selection,
            self.vi_cursor,
            self.preedit,
            self.link_hover,
            search,
        )
    }
    fn meshes(&mut self, view: &wgpu::TextureView) {
        let surfaces = self.surfaces.expect("normal frame");
        self.gpu
            .render_egui_mesh_surfaces(view, &surfaces.local_targets);
        if !surfaces.attach_targets.is_empty()
            || !surfaces.attach_existing.is_empty()
            || !self.gpu.attach_mesh_targets.is_empty()
        {
            self.gpu.render_attach_mesh_surfaces(
                view,
                &surfaces.attach_targets,
                &surfaces.attach_existing,
            );
        }
    }
    fn egui(&mut self, view: &wgpu::TextureView, paint: &WindowPaint<'_>, stage: bool) {
        if stage {
            self.gpu
                .render_egui_pass(view, paint.textures, paint.primitives, paint.screen);
        } else {
            self.gpu
                .retain_drawn_mesh_popups(&self.state.plugin_mesh_popup_regions);
            self.gpu.render_egui_pass_and_mesh_popups(
                view,
                paint.textures,
                paint.primitives,
                paint.screen,
            );
        }
    }
    fn overlay(&mut self, ppp: f32) {
        self.overlay_job =
            crate::state::webview_overlay::take_main_surface_job(&mut self.state.webview_overlay);
        self.gpu.paint_webview_overlay(self.state, ppp);
    }
    fn free_textures(&mut self, textures: &egui::TexturesDelta) {
        self.gpu.free_egui_textures(textures);
    }
    fn banners(&mut self, view: &wgpu::TextureView) {
        self.gpu.render_egui_mesh_banners(view, self.banners);
    }
    fn capture_and_present(&mut self, output: Self::Image, _stage: bool) {
        if let Some(path) = self.gpu.pending_screenshot.take() {
            self.gpu.capture_frame_to_png(
                &output.texture,
                self.gpu.size.width,
                self.gpu.size.height,
                &path,
            );
        }
        stall_watchdog::set_phase(stall_watchdog::Phase::Present);
        stall_watchdog::StallSite::Present.take();
        self.gpu.present_surface(output);
        if let Some(job) = self.overlay_job.take() {
            self.state
                .webview_overlay
                .record_present(job, [self.gpu.size.width, self.gpu.size.height]);
        }
    }
}
