//! The main window's terminal pass consumes owned visible rows and borrows transient
//! overlays. It neither borrows an engine nor reacquires a terminal while submitting.
use std::sync::Arc;
use std::time::Instant;
use tasty_cell_renderer::{CellRenderer, FrameChanges, RenderPreedit, SearchHighlights};
use tasty_terminal::TerminalViewport;

pub use crate::main_view::ImePreeditState;

/// Visible rows and display policy for one surface. The frame can outlive its terminal.
pub struct TerminalDisplay {
    pub frame: Arc<tasty_cell_renderer::TerminalFrame>,
    pub readonly: bool,
}

impl TerminalDisplay {
    pub fn capture(
        terminal: &tasty_terminal::Terminal,
        viewport: TerminalViewport,
        readonly: bool,
    ) -> Self {
        Self::capture_after(terminal, viewport, readonly, None)
    }

    pub fn capture_after(
        terminal: &tasty_terminal::Terminal,
        viewport: TerminalViewport,
        readonly: bool,
        previous: Option<&Arc<tasty_cell_renderer::TerminalFrame>>,
    ) -> Self {
        let frame = terminal.with_view(&viewport, |view| {
            if let Some(frame) = previous.filter(|p| p.matches(view.viewport())) {
                return Arc::clone(frame);
            }
            Arc::new(tasty_cell_renderer::TerminalFrame::capture(&view))
        });
        Self { frame, readonly }
    }
}

pub struct TerminalPaintRegion {
    pub id: u32,
    pub rect: tasty_type_geometry::rect::PhysicalRect,
    pub display: TerminalDisplay,
    pub focus: TerminalFocusPaint,
}

/// 터미널 하나의 포커스 칠하기 결정. 바탕·기본 잉크·검색 활성 잉크가 `bed_focused`를, PTY 커서가 `show_cursor`를
/// 읽는다. 값은 이 프레임의 키 포커스(`state::key_focus`)와 점유가 정한다. vi 복사 커서는 따로 그리는 overlay다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalFocusPaint {
    pub bed_focused: bool,
    /// focused 바탕인데 출력 중이라 PTY 커서를 숨긴다.
    pub cursor_suppressed: bool,
    pub show_cursor: bool,
}

impl TerminalFocusPaint {
    /// `suppress_during_output`은 focused 바탕일 때만 부른다(Windows에서는 터미널 락을 시도한다).
    pub fn of(bed_focused: bool, suppress_during_output: impl FnOnce() -> bool) -> Self {
        let cursor_suppressed = bed_focused && suppress_during_output();
        Self {
            bed_focused,
            cursor_suppressed,
            show_cursor: bed_focused && !cursor_suppressed,
        }
    }
}

/// 터미널 pass 한 번의 구간 시간과 직전 프레임과 바뀐 양.
pub struct TerminalPassCost {
    /// `begin_frame`부터 모든 surface의 인스턴스를 쌓을 때까지.
    pub build_ms: f64,
    /// 버퍼 업로드, draw 기록, 제출.
    pub submit_ms: f64,
    /// perf 계측이 꺼진 프레임은 `None`이다.
    pub cursor_restore_pending: bool,
    pub changes: Option<FrameChanges>,
}

pub struct TerminalTarget<'a> {
    pub renderer: &'a mut CellRenderer,
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub view: &'a wgpu::TextureView,
    pub opacity: f32,
    pub size: winit::dpi::PhysicalSize<u32>,
}

#[derive(Default)]
pub struct TerminalOverlays<'a> {
    pub selection: Option<&'a tasty_selection::TextSelection>,
    pub vi_cursor: Option<(u32, tasty_selection::SelectionPoint)>,
    pub preedit: Option<&'a ImePreeditState>,
    pub link_hover: Option<(u32, &'a tasty_terminal_link::LinkHighlight)>,
    pub search: Option<&'a crate::search::SearchState>,
}

pub fn render_terminals(
    target: TerminalTarget<'_>,
    regions: Vec<TerminalPaintRegion>,
    reverse_screen_enabled: bool,
    overlays: TerminalOverlays<'_>,
    measure_changes: bool,
) -> TerminalPassCost {
    let prepared = prepare_terminals(
        target.renderer,
        target.device,
        target.queue,
        regions,
        reverse_screen_enabled,
        overlays,
        measure_changes,
    );
    submit_terminals(target, prepared)
}

/// Build and upload before a drawable is held. The same renderer must submit this batch.
pub fn prepare_terminals(
    renderer: &mut CellRenderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    regions: Vec<TerminalPaintRegion>,
    reverse_screen_enabled: bool,
    overlays: TerminalOverlays<'_>,
    measure_changes: bool,
) -> TerminalPassCost {
    let TerminalOverlays {
        selection,
        vi_cursor,
        preedit,
        link_hover,
        search,
    } = overlays;
    let build_start = std::time::Instant::now();
    let mut cursor_restore_pending = false;
    let theme = tasty_themes::theme();
    let term_surface = theme.surface("terminal");
    // ANSI 16 팔레트는 *프레임당 1회* 읽은 테마 사본에서 꺼내 모든 surface 에 넘긴다.
    let ansi = theme.ansi_palette();

    // Accumulate instance data for every surface into the renderer's
    // shared vecs, recording per-surface (rect, bg range, glyph range).
    renderer.begin_frame();
    renderer.begin_change_frame(measure_changes);

    for region in regions {
        let surface_id = region.id;
        let rect = &region.rect;
        let paint = region.focus;
        let is_readonly = region.display.readonly;
        let is_focused = paint.bed_focused;
        let bg = if is_focused {
            term_surface.focused_bg.to_gpu_rgba()
        } else {
            term_surface.unfocused_bg.to_gpu_rgba()
        };
        let fg = if is_focused {
            term_surface.focused_fg.to_gpu_rgba()
        } else {
            term_surface.unfocused_fg.to_gpu_rgba()
        };

        // 읽기 전용에서도 로컬 선택·복사는 표시한다. IME·vi 커서·링크·검색은 제외한다.
        let sel_info = selection
            .filter(|s| s.surface_id == surface_id && !s.is_empty())
            .map(|s| {
                (
                    s.normalized(),
                    theme.selection_bg.to_gpu_rgba(),
                    theme.text_on_active().to_gpu_rgba(),
                )
            });
        let sel_ref = sel_info.as_ref();

        let vi_cursor_info = vi_cursor
            .filter(|_| !is_readonly)
            .filter(|(sid, _)| *sid == surface_id)
            .map(|(_, pt)| {
                (
                    pt,
                    theme.vi_cursor_bg.to_gpu_rgba(),
                    theme.vi_cursor_fg().to_gpu_rgba(),
                )
            });
        let vi_cursor_ref = vi_cursor_info.as_ref();

        let render_preedit = preedit
            .filter(|_| !is_readonly)
            .filter(|ime| ime.surface_id == surface_id && !ime.text.is_empty())
            .map(|ime| RenderPreedit {
                text: ime.text.clone(),
                anchor: ime.anchor,
                bg_color: theme.accent_primary().to_gpu_rgba(),
                fg_color: theme.bg_panel().to_gpu_rgba(),
            });
        let render_preedit_ref = render_preedit.as_ref();

        let link_for_this = link_hover
            .filter(|_| !is_readonly)
            .filter(|(sid, _)| *sid == surface_id)
            .map(|(_, h)| h);

        let search_highlights = search
            .filter(|_| !is_readonly)
            .filter(|s| s.surface_id == surface_id && !s.matches.is_empty())
            .map(|s| {
                SearchHighlights::for_theme(
                    &theme,
                    is_focused,
                    s.epoch,
                    &s.matches,
                    s.current_index,
                )
            });
        let search_ref = search_highlights.as_ref();

        if paint.cursor_suppressed {
            cursor_restore_pending = true;
        }
        let show_cursor = paint.show_cursor;

        renderer.track_surface(surface_id);
        renderer.append_terminal_viewport(
            &region.display.frame,
            queue,
            rect,
            &ansi,
            bg,
            fg,
            show_cursor,
            sel_ref,
            vi_cursor_ref,
            render_preedit_ref,
            link_for_this,
            search_ref,
            reverse_screen_enabled,
        );
    }

    let changes = renderer.finish_change_frame();
    let build_ms = build_start.elapsed().as_secs_f64() * 1000.0;
    let submit_start = std::time::Instant::now();

    // Single buffer upload (auto-grows if needed) + single encoder/submit.
    renderer.flush_buffers(device, queue);

    TerminalPassCost {
        build_ms,
        submit_ms: submit_start.elapsed().as_secs_f64() * 1000.,
        changes,
        cursor_restore_pending,
    }
}

pub fn submit_terminals(
    target: TerminalTarget<'_>,
    mut cost: TerminalPassCost,
) -> TerminalPassCost {
    let TerminalTarget {
        renderer,
        device,
        queue,
        view,
        opacity,
        size,
    } = target;
    let submit_start = Instant::now();
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("terminal_pass"),
    });
    {
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("terminal_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(crate::window_pass::background(opacity)),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        renderer.render_all(&mut render_pass, size.width, size.height);
    }
    submit_commands(queue, std::iter::once(encoder.finish()));
    cost.submit_ms += submit_start.elapsed().as_secs_f64() * 1000.;
    cost
}

pub fn submit_commands(
    queue: &wgpu::Queue,
    commands: impl IntoIterator<Item = wgpu::CommandBuffer>,
) {
    let start = Instant::now();
    queue.submit(commands);
    tracing::debug!(target: "tasty::gpu::surface", phase = "submit",
            elapsed_us = start.elapsed().as_micros() as u64);
}

#[cfg(test)]
mod frame_reuse_tests {
    use super::*;

    #[test]
    fn a_repaint_reuses_cells_until_the_content_or_viewport_changes() {
        let mut terminal = tasty_terminal::Terminal::new_detached(24, 3);
        terminal.feed_bytes(b"a\r\nb\r\nc\r\nd");
        let mut anchor = TerminalViewport::LIVE;
        let first = TerminalDisplay::capture(&terminal, anchor, false);
        let same = TerminalDisplay::capture_after(&terminal, anchor, false, Some(&first.frame));
        assert!(Arc::ptr_eq(&first.frame, &same.frame));
        anchor.scroll_up(terminal.content_cut(), 1);
        let scrolled = TerminalDisplay::capture_after(&terminal, anchor, false, Some(&same.frame));
        assert!(!Arc::ptr_eq(&same.frame, &scrolled.frame));
        terminal.feed_bytes(b"next");
        let changed =
            TerminalDisplay::capture_after(&terminal, anchor, false, Some(&scrolled.frame));
        assert!(!Arc::ptr_eq(&scrolled.frame, &changed.frame));
        let replacement = tasty_terminal::Terminal::new_detached(24, 3);
        let fresh =
            TerminalDisplay::capture_after(&replacement, anchor, false, Some(&changed.frame));
        assert!(!Arc::ptr_eq(&changed.frame, &fresh.frame));
    }
}
