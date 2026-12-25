#[cfg(all(test, target_os = "linux"))]
use crate::state::terminal_view::TerminalPaintRegion;
#[cfg(all(test, target_os = "linux"))]
use tasty_view::terminal_pass::{self, TerminalOverlays, TerminalPassCost, TerminalTarget};

use super::GpuState;

impl super::PreparedFrame {
    /// 그릴 창이 없는 프레임을 버린다. 비우지 않고 버린 텍스처 변경은 debug 빌드에서 epaint가 패닉으로 알린다.
    pub(crate) fn discard(mut self) {
        self.textures.clear();
    }
}

impl GpuState {
    #[cfg(all(test, target_os = "linux"))]
    #[allow(clippy::too_many_arguments)] // reason: 터미널 렌더 컨텍스트 전체
    pub(super) fn render_terminals(
        &mut self,
        view: &wgpu::TextureView,
        regions: Vec<TerminalPaintRegion>,
        opacity: f32,
        reverse_screen_enabled: bool,
        selection: Option<&tasty_selection::TextSelection>,
        vi_cursor: Option<(u32, tasty_selection::SelectionPoint)>,
        preedit: Option<&super::ImePreeditState>,
        link_hover: Option<(u32, &tasty_terminal_link::LinkHighlight)>,
        search: Option<&crate::search_state::SearchState>,
    ) -> TerminalPassCost {
        let cost = terminal_pass::render_terminals(
            TerminalTarget {
                renderer: &mut self.renderer,
                device: &self.device,
                queue: &self.queue,
                view,
                opacity,
                size: self.size,
            },
            regions,
            reverse_screen_enabled,
            TerminalOverlays {
                selection,
                vi_cursor,
                preedit,
                link_hover,
                search,
            },
            crate::gfx::perf::changes_enabled(),
        );
        self.terminal_cursor_restore_pending = cost.cursor_restore_pending;
        cost
    }

    pub(super) fn render_egui_pass(
        &mut self,
        view: &wgpu::TextureView,
        textures_delta: &egui::TexturesDelta,
        paint_jobs: &[egui::ClippedPrimitive],
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
    ) {
        self.upload_egui_textures(textures_delta);
        // 이 프레임의 앞선 제출에서 device를 잃었으면 egui 렌더러가 버퍼를 쓰지 못해 패닉한다.
        if self.device_lost() {
            return;
        }
        tasty_view::window_pass::egui(
            &self.device,
            &self.queue,
            &mut self.egui_renderer,
            view,
            &egui::TexturesDelta::default(),
            paint_jobs,
            screen_descriptor,
        );
    }

    fn upload_egui_textures(&mut self, textures: &egui::TexturesDelta) {
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.egui_renderer
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }
    }

    /// Applies the texture changes of a frame that is not drawn.
    pub(super) fn keep_egui_textures(&mut self, textures: &egui::TexturesDelta) {
        self.upload_egui_textures(textures);
        self.free_egui_textures(textures);
    }

    /// 이번 프레임에 해제할 egui 텍스처를 푼다. 메인 pass 와 WebView 오버레이 pass 가 모두 끝난 뒤
    /// 부른다. 오버레이 pass 가 같은 텍스처를 쓰기 때문이다.
    pub(super) fn free_egui_textures(&mut self, textures_delta: &egui::TexturesDelta) {
        for id in &textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
    }

    /// Render host primitives up to each plugin body, then resume above that body.
    pub(super) fn render_egui_pass_and_mesh_popups(
        &mut self,
        view: &wgpu::TextureView,
        textures_delta: &egui::TexturesDelta,
        paint_jobs: &[egui::ClippedPrimitive],
        screen_descriptor: &egui_wgpu::ScreenDescriptor,
    ) {
        let empty = egui::TexturesDelta::default();
        let mut textures = textures_delta;
        let mut start = 0;
        for (i, job) in paint_jobs.iter().enumerate() {
            let egui::epaint::Primitive::Callback(callback) = &job.primitive else {
                continue;
            };
            let popup = callback
                .callback
                .downcast_ref::<crate::plugin_bridge::popup_render::PopupMeshPaint>();
            let banner = callback
                .callback
                .downcast_ref::<crate::plugin_bridge::banner_render::BannerMeshPaint>();
            if popup.is_none() && banner.is_none() {
                continue;
            }
            if start < i || !textures.set.is_empty() {
                self.render_egui_pass(view, textures, &paint_jobs[start..i], screen_descriptor);
                textures = &empty;
            }
            if let Some(body) = popup {
                self.render_popup_body(view, body, screen_descriptor.size_in_pixels, job.clip_rect);
            } else if let Some(body) = banner {
                self.render_banner_body(
                    view,
                    body,
                    screen_descriptor.size_in_pixels,
                    job.clip_rect,
                );
            }
            start = i + 1;
        }
        if start < paint_jobs.len() || !textures.set.is_empty() {
            self.render_egui_pass(view, textures, &paint_jobs[start..], screen_descriptor);
        }
    }
}
