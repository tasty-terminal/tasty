use super::{GpuState, MainViewState, stall_watchdog, surface_frame::SurfaceFrame};
use tasty_view::composition::{WindowLayers, WindowPaint};
use tasty_view::terminal_pass::{TerminalPassCost, TerminalTarget};

pub(super) struct MainWindowLayers<'a> {
    pub gpu: &'a mut GpuState,
    pub state: &'a mut MainViewState,
    pub surfaces: Option<&'a SurfaceFrame>,
    pub overlay_job: Option<crate::state::pointer::webview_overlay::OverlayPaintJob>,
}
impl WindowLayers for MainWindowLayers<'_> {
    type Terminals = TerminalPassCost;
    type Image = wgpu::SurfaceTexture;
    fn device_queue(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.gpu.device, &self.gpu.queue)
    }
    fn terminals(
        &mut self,
        view: &wgpu::TextureView,
        prepared: TerminalPassCost,
        opacity: f32,
    ) -> TerminalPassCost {
        self.gpu.terminal_cursor_restore_pending = prepared.cursor_restore_pending;
        tasty_view::terminal_pass::submit_terminals(
            TerminalTarget {
                renderer: &mut self.gpu.renderer,
                device: &self.gpu.device,
                queue: &self.gpu.queue,
                view,
                opacity,
                size: self.gpu.size,
            },
            prepared,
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
        self.overlay_job = crate::state::pointer::webview_overlay::take_main_surface_job(
            &mut self.state.webview_overlay,
        );
        self.gpu.paint_webview_overlay(self.state, ppp);
    }
    fn free_textures(&mut self, textures: &egui::TexturesDelta) {
        self.gpu.free_egui_textures(textures);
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
        // Metal은 present를 별도로 제출한다. 뒤따르는 WebKit 마스크 갱신이 이를
        // 앞지르면 한 프레임 동안 카드 대신 창 배경이 드러난다.
        #[cfg(target_os = "macos")]
        if self.state.toasts.present_opens_cutout() {
            let submitted = self.gpu.queue.submit([]);
            #[allow(clippy::disallowed_methods)] // reason: present 제출이 끝나기를 기다린다
            if let Err(e) = self.gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(submitted),
                timeout: None,
            }) {
                tracing::warn!("waiting for the present submission failed: {e}");
            }
        }
        if let Some(job) = self.overlay_job.take() {
            self.state
                .webview_overlay
                .record_present(job, [self.gpu.size.width, self.gpu.size.height]);
        }
    }
}
