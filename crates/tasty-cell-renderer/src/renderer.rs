//! 터미널 격자를 GPU 인스턴스 버퍼로 만든다. 강조·선택 등은 인자로 받아 앱 상태를 조회하지 않는다.
//! 입력 타입은 소유 크레이트를 직접 참조한다. 셀 색 해석은 헤드리스와 같은 cell_palette를 사용한다.
//! 의존 경계: docs/architecture/index.md.

mod cell_decor;
mod cell_lines;
mod cell_paint;
mod change_track;
mod decoration_batch;
mod line_render;
mod overlay;
mod pipeline;
mod reuse;
mod search_paint;
mod shaders;
mod types;

use std::cell::Cell;
use std::ops::Range;

use crate::TerminalFrame;
use tasty_cell_width::unicode_width;
use tasty_type_appearance::color::{GpuRgb, GpuRgba};

use tasty_font::{FontConfig, GlyphAtlas, GlyphKey};
use tasty_selection::{NormalizedSelection, SelectionPoint};
use tasty_terminal_link::LinkHighlight;
use tasty_type_geometry::{length::PhysicalPx, rect::PhysicalRect};

use cell_decor::{CellPlace, LineGeometry, covered_columns, draws_glyph, fill_cell};
use cell_paint::{CellOverlays, CellPaint, ScreenPaint, cursor_paint_at, paint_cell, screen_paint};
pub use change_track::FrameChanges;
use overlay::composite_over;
pub use search_paint::SearchHighlights;
pub use types::ViewportSize;

/// How the text cursor cell is painted, derived from DECSCUSR (`cursor_shape()`).
/// Blink variants collapse to their steady shape — terminal content does not
/// animate (theme policy), so the cursor is drawn statically.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum CursorPaint {
    /// Full-cell reverse (default fg/bg swap).
    Block,
    /// Thin vertical bar at the cell's left edge.
    Bar,
    /// Thin horizontal bar at the cell's bottom.
    Underline,
}

impl CursorPaint {
    fn from_shape(shape: tasty_terminal::CursorShape) -> Self {
        use tasty_terminal::CursorShape as S;
        match shape {
            S::Default | S::SteadyBlock | S::BlinkingBlock => CursorPaint::Block,
            S::SteadyUnderline | S::BlinkingUnderline => CursorPaint::Underline,
            S::SteadyBar | S::BlinkingBar => CursorPaint::Bar,
        }
    }

    /// Block-element glyph that draws this shape as a sub-cell overlay, or `None`
    /// for Block (which is drawn by the fg/bg swap, not a glyph).
    fn overlay_glyph(self) -> Option<char> {
        match self {
            CursorPaint::Block => None,
            CursorPaint::Bar => Some('\u{258f}'), // ▏ LEFT ONE EIGHTH BLOCK
            CursorPaint::Underline => Some('\u{2581}'), // ▁ LOWER ONE EIGHTH BLOCK
        }
    }
}

use types::{BgInstance, GlyphInstance, Uniforms};

pub struct RenderPreedit {
    pub text: String,
    pub anchor: SelectionPoint,
    pub bg_color: GpuRgba,
    pub fg_color: GpuRgba,
}

impl RenderPreedit {
    /// Returns the exclusive end column of the preedit text.
    fn end_col(&self) -> usize {
        let mut col = self.anchor.col;
        for ch in self.text.chars() {
            col += unicode_width(ch);
        }
        col
    }

    /// Check if a cell at (col, row) is covered by the preedit overlay.
    fn covers(&self, col: usize, row: usize) -> bool {
        row == self.anchor.absolute_row && col >= self.anchor.col && col < self.end_col()
    }
}

/// 셀 글리프 atlas의 프레임 통계.
pub struct AtlasStats {
    pub eviction_count: u64,
    pub active_pages: u32,
    pub entry_count_sum: u32,
}

pub struct CellRenderer {
    decorations: decoration_batch::Decorations,
    last_frame_line_draws: Cell<u32>,
    line_pipeline: wgpu::RenderPipeline,
    bg_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    uniform_buffer: wgpu::Buffer,
    _bg_bind_group_layout: wgpu::BindGroupLayout,
    _glyph_bind_group_layout: wgpu::BindGroupLayout,
    bg_bind_group: wgpu::BindGroup,
    glyph_bind_group: wgpu::BindGroup,
    bg_instance_buffer: wgpu::Buffer,
    glyph_instance_buffer: wgpu::Buffer,
    /// 프레임 데이터가 넘으면 늘리는 GPU 인스턴스 버퍼 용량.
    max_instances: usize,
    font_config: FontConfig,
    atlas: GlyphAtlas,
    /// Per-frame accumulator (cleared on `begin_frame`).
    pub(crate) bg_instances: Vec<BgInstance>,
    pub(crate) glyph_instances: Vec<GlyphInstance>,
    /// Per-surface instance ranges recorded during accumulation:
    /// (scissor rect, bg range, glyph range).
    surface_ranges: Vec<(PhysicalRect, Range<u32>, Range<u32>)>,
    /// viewport_offset baked into instances pushed during the current
    /// `append_terminal_viewport` call. Set at the start of accumulation
    /// for a surface and read by per-cell push helpers.
    pub(crate) current_viewport_offset: [f32; 2],
    /// 칸이 긋는 선의 기하. `current_viewport_offset`처럼 viewport마다 정한다.
    current_line_geometry: LineGeometry,
    /// render_all에서 기록한 draw call 수. RenderPass 대여와 겹치지 않도록 Cell로 갱신한다.
    last_frame_bg_draws: Cell<u32>,
    last_frame_glyph_draws: Cell<u32>,
    /// perf 계측이 켜진 프레임에서 직전 프레임과 바뀐 양을 센다.
    changes: change_track::ChangeTracker,
    /// 다음 `append_terminal_viewport`를 비교할 surface. 화면 캡처처럼 지정하지 않은 호출은 세지 않는다.
    tracked_surface: Option<u32>,
    reuse: reuse::Cache,
    /// 생성 뒤 `update_font` 호출 수. 저장값이 생성 때 적용됐는지 실행 중에 확인하는 데 쓴다.
    /// debug IPC(`debug info`)만 읽으므로 debug 빌드에만 둔다.
    #[cfg(debug_assertions)]
    font_updates: u64,
}

impl CellRenderer {
    /// Update viewport-size uniforms when the window resizes. Per-surface
    /// offset lives on each instance, so we only refresh the global size here.
    pub fn resize(&self, queue: &wgpu::Queue, width: u32, height: u32) {
        let uniforms = Uniforms::new(
            [
                self.font_config.metrics.cell_width,
                self.font_config.metrics.cell_height,
            ],
            width,
            height,
        );
        queue.write_buffer(&self.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
    }

    /// Reset per-frame accumulators. Call once at the start of `render_terminals`.
    /// Bumps the atlas frame counter so per-page LRU stamps stay coherent.
    pub fn begin_frame(&mut self) {
        self.rotate_instances();
        self.bg_instances.clear();
        self.decorations.under.clear();
        self.decorations.over.clear();
        self.last_frame_line_draws.set(0);
        self.glyph_instances.clear();
        self.surface_ranges.clear();
        self.last_frame_bg_draws.set(0);
        self.last_frame_glyph_draws.set(0);
        self.atlas.begin_frame();
    }

    /// 이번 프레임의 변화 집계를 시작한다. `enabled`가 거짓이면 직전 프레임 사본을 버리고 아무것도 보관하지 않는다.
    pub fn begin_change_frame(&mut self, enabled: bool) {
        self.tracked_surface = None;
        self.changes.begin_frame(enabled);
    }

    /// 다음 `append_terminal_viewport` 호출을 이 surface의 직전 프레임과 비교한다.
    pub fn track_surface(&mut self, surface_id: u32) {
        self.tracked_surface = Some(surface_id);
    }

    /// 변화 집계를 끝낸다. 계측이 꺼진 프레임은 `None`이다.
    pub fn finish_change_frame(&mut self) -> Option<FrameChanges> {
        self.tracked_surface = None;
        self.changes.finish_frame()
    }

    /// 이번 프레임에 쌓은 (bg, glyph) 인스턴스 수.
    pub fn instance_counts(&self) -> (u32, u32) {
        (
            u32::try_from(self.bg_instances.len()).unwrap_or(u32::MAX),
            u32::try_from(self.glyph_instances.len()).unwrap_or(u32::MAX),
        )
    }

    /// Append a terminal viewport's instances to the frame accumulator.
    /// `ansi` is hoisted to the caller so the theme is read once per
    /// frame, not per surface.
    #[allow(clippy::too_many_arguments)]
    pub fn append_terminal_viewport(
        &mut self,
        view: &TerminalFrame,
        queue: &wgpu::Queue,
        viewport: &PhysicalRect,
        ansi: &[GpuRgb; 16],
        default_bg: GpuRgba,
        default_fg: GpuRgba,
        show_cursor: bool,
        selection: Option<&(NormalizedSelection, GpuRgba, GpuRgba)>,
        vi_cursor: Option<&(SelectionPoint, GpuRgba, GpuRgba)>,
        preedit: Option<&RenderPreedit>,
        link: Option<&LinkHighlight>,
        search: Option<&SearchHighlights<'_>>,
        // DECSCNM 렌더 허용 여부(설정 `general.reverse_screen_enabled`). false 면
        // 터미널이 reverse-screen 모드여도 화면 반전을 적용하지 않는다(플래시 억제).
        reverse_screen_enabled: bool,
    ) {
        let bg_start = self.bg_instances.len() as u32;
        let glyph_start = self.glyph_instances.len() as u32;
        let under_start = self.decorations.under.instances.len();
        let over_start = self.decorations.over.instances.len();
        let tracked = self.tracked_surface.take();
        let cacheable = tracked.filter(|_| {
            reuse::eligible(
                selection.is_some(),
                vi_cursor.is_some(),
                preedit.is_some(),
                link.is_some(),
                search.is_some(),
                view.matches(view.viewport),
            )
        });
        let key = cacheable.map(|id| {
            (
                id,
                reuse::Key {
                    cut: view.viewport.cut,
                    top: view.viewport.top_row,
                    bounds: [
                        viewport.x.value(),
                        viewport.y.value(),
                        viewport.width.value(),
                        viewport.height.value(),
                    ],
                    grid: [
                        self.font_config.metrics.cell_width,
                        self.font_config.metrics.cell_height,
                        self.font_config.metrics.baseline,
                    ],
                    ansi: *ansi,
                    bg: default_bg,
                    fg: default_fg,
                    cursor: view.cursor,
                    shown: show_cursor,
                    reversed: view.reversed,
                    reverse_enabled: reverse_screen_enabled,
                    eviction: self.atlas.eviction_count(),
                },
            )
        });
        let hit = key.is_some_and(|(id, key)| self.reuse_instances(id, &key, *viewport));
        if !hit {
            self.current_viewport_offset = [viewport.x.value(), viewport.y.value()];
            self.current_line_geometry = LineGeometry::for_grid(
                PhysicalPx(self.font_config.metrics.cell_height),
                PhysicalPx(self.font_config.metrics.baseline),
            );

            // Rows, modes and cursor come from one content cut.
            {
                let epoch = view.viewport.cut.epoch;
                let selection =
                    selection.filter(|(s, ..)| s.start.epoch == epoch && s.end.epoch == epoch);
                let vi_cursor = vi_cursor.filter(|(p, ..)| p.epoch == epoch);
                let link = link.filter(|l| l.epoch == epoch);
                let preedit = preedit.filter(|p| p.anchor.epoch == epoch);
                let ScreenPaint {
                    search,
                    selection_ink,
                    default_bg,
                    default_fg,
                } = screen_paint(
                    epoch,
                    reverse_screen_enabled && view.reversed,
                    search,
                    selection.map(|(.., ink)| *ink),
                    default_bg,
                    default_fg,
                );
                let overlays = CellOverlays {
                    selection,
                    selection_ink,
                    vi_cursor,
                    link,
                    search: search.as_ref(),
                    preedit,
                };
                let cursor = if let Some((cx, cy, shape)) = view.cursor
                    && show_cursor
                    && view.viewport.scroll_offset() == 0
                {
                    let wide = view
                        .screen
                        .get(cy)
                        .and_then(|line| {
                            line.visible_cells()
                                .find(|cell| cell.cell_index() == cx)
                                .map(|cell| {
                                    let ch = cell.str().chars().next().unwrap_or(' ');
                                    unicode_width(ch) > 1
                                })
                        })
                        .unwrap_or(false);
                    Some((cx, cy, wide, CursorPaint::from_shape(shape)))
                } else {
                    None
                };

                let (cols, rows) = view.dimensions();
                if let Some(id) = tracked {
                    self.changes
                        .begin_surface(id, view.viewport.cut.revision, cols, rows);
                }
                let sign = self.changes.recording().then_some(change_track::SignInput {
                    default_bg,
                    default_fg,
                    ansi,
                    cursor: if view.viewport.scroll_offset() == 0 {
                        cursor
                    } else {
                        None
                    },
                    overlays,
                    cols,
                    rows,
                });

                if view.viewport.scroll_offset() == 0 {
                    let row_offset = view.viewport.cut.screen_start;
                    if let Some(sign) = &sign {
                        change_track::sign_live_screen(
                            &mut self.changes,
                            sign,
                            &view.screen,
                            row_offset,
                        );
                        change_track::sign_overlays(
                            &mut self.changes,
                            sign,
                            preedit,
                            view.viewport.top_row,
                        );
                    }
                    self.fill_surface(
                        view, queue, default_bg, default_fg, ansi, cursor, row_offset, overlays,
                    );
                    self.append_preedit_overlay(preedit, queue, cols, rows, view.viewport.top_row);
                } else {
                    let scroll_offset = view.viewport.scroll_offset();
                    let scrollback_len = view.viewport.cut.screen_start;
                    let surface_lines = &view.screen;
                    let history_start = view.viewport.top_row;
                    let history = &view.history;
                    if let Some(sign) = &sign {
                        self.sign_scrolled_rows(sign, view);
                        change_track::sign_overlays(
                            &mut self.changes,
                            sign,
                            preedit,
                            view.viewport.top_row,
                        );
                    }

                    for row_idx in 0..rows {
                        let source_line =
                            scrollback_len as isize - scroll_offset as isize + row_idx as isize;

                        if source_line < 0 {
                            let off = self.current_viewport_offset;
                            for col_idx in 0..cols {
                                self.bg_instances.push(BgInstance {
                                    pos: [col_idx as f32, row_idx as f32],
                                    viewport_offset: off,
                                    bg_color: default_bg,
                                });
                            }
                            continue;
                        }
                        let source_line = source_line as usize;

                        if source_line < scrollback_len {
                            if let Some(line) = history
                                .get(source_line - history_start)
                                .and_then(Option::as_ref)
                            {
                                self.render_scrollback_line(
                                    line,
                                    row_idx,
                                    cols,
                                    default_bg,
                                    default_fg,
                                    ansi,
                                    queue,
                                    source_line,
                                    overlays,
                                );
                            }
                        } else {
                            let surface_row = source_line - scrollback_len;
                            if surface_row < surface_lines.len() {
                                self.render_surface_line(
                                    &surface_lines[surface_row],
                                    row_idx,
                                    cols,
                                    default_bg,
                                    default_fg,
                                    ansi,
                                    queue,
                                    source_line,
                                    overlays,
                                );
                            }
                        }
                    }

                    let off = self.current_viewport_offset;
                    for row_idx in 0..rows {
                        self.bg_instances.push(BgInstance {
                            pos: [cols as f32, row_idx as f32],
                            viewport_offset: off,
                            bg_color: default_bg,
                        });
                    }
                    for col_idx in 0..=cols {
                        self.bg_instances.push(BgInstance {
                            pos: [col_idx as f32, rows as f32],
                            viewport_offset: off,
                            bg_color: default_bg,
                        });
                    }

                    self.append_preedit_overlay(preedit, queue, cols, rows, view.viewport.top_row);
                }
            }

            let under = self.decorations.under.finish_surface(*viewport);
            let over = self.decorations.over.finish_surface(*viewport);
            let bg_range = bg_start..self.bg_instances.len() as u32;
            let glyph_range = glyph_start..self.glyph_instances.len() as u32;
            if self.changes.recording() {
                self.changes.record_lines(under, over);
                self.changes.end_surface(
                    bytemuck::cast_slice(&self.bg_instances[bg_start as usize..]),
                    bytemuck::cast_slice(&self.glyph_instances[glyph_start as usize..]),
                    (
                        std::mem::size_of::<BgInstance>(),
                        std::mem::size_of::<GlyphInstance>(),
                    ),
                );
            }
            self.surface_ranges.push((*viewport, bg_range, glyph_range));
        }
        if let Some((id, key)) = key
            && self.atlas.cacheable_since(key.eviction)
        {
            let glyphs = glyph_start as usize..self.glyph_instances.len();
            let pages = if hit {
                self.reuse.previous[&id].pages
            } else {
                self.glyph_instances[glyphs.clone()]
                    .iter()
                    .fold(0, |mask, g| mask | (1u32 << g.page))
            };
            self.reuse.next.insert(
                id,
                reuse::Slice {
                    key,
                    pages,
                    glyphs,
                    bg: bg_start as usize..self.bg_instances.len(),
                    under: under_start..self.decorations.under.instances.len(),
                    over: over_start..self.decorations.over.instances.len(),
                },
            );
        }
    }

    /// 스크롤한 위치의 칸 서명을 낸다. 렌더가 꺼내 쓰기 전의 기록 줄을 읽는다.
    fn sign_scrolled_rows(&mut self, sign: &change_track::SignInput<'_>, view: &TerminalFrame) {
        let scrollback_len = view.viewport.cut.screen_start;
        let surface_lines = &view.screen;
        for row in 0..sign.rows {
            let Some(source) = (scrollback_len + row).checked_sub(view.viewport.scroll_offset())
            else {
                change_track::RowSigner::new(&mut self.changes, sign, row, usize::MAX).finish();
                continue;
            };
            let mut signer = change_track::RowSigner::new(&mut self.changes, sign, row, source);
            if source < scrollback_len {
                if let Some(Some(line)) = source
                    .checked_sub(view.viewport.top_row)
                    .and_then(|i| view.history.get(i))
                {
                    let mut col = 0usize;
                    for (text, attrs) in line.cells() {
                        if !signer.cell(col, text, attrs) {
                            break;
                        }
                        col += unicode_width(text.chars().next().unwrap_or(' '));
                    }
                }
            } else if let Some(line) = surface_lines.get(source - scrollback_len) {
                for cell in line.visible_cells() {
                    if !signer.cell(cell.cell_index(), cell.str(), cell.attrs()) {
                        break;
                    }
                }
            }
            signer.finish();
        }
    }

    /// 스크롤백이 아닌 현재 화면의 인스턴스를 추가한다.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::cognitive_complexity)] // complexity-exempt: 리팩터 후보 — GPU 셀 인스턴스 append(스타일/커서/셀 분기 밀집). hot path 라 분해 신중
    fn fill_surface(
        &mut self,
        view: &TerminalFrame,
        queue: &wgpu::Queue,
        default_bg: GpuRgba,
        default_fg: GpuRgba,
        ansi: &[GpuRgb; 16],
        cursor: Option<(usize, usize, bool, CursorPaint)>,
        row_offset: usize,
        overlays: CellOverlays<'_>,
    ) {
        let (cols, rows) = view.dimensions();
        let lines = &view.screen;
        let off = self.current_viewport_offset;

        for (row_idx, line) in lines.iter().enumerate() {
            if row_idx >= rows {
                break;
            }
            let mut last_col = 0usize;
            for cell_ref in line.visible_cells() {
                let col_idx = cell_ref.cell_index();
                if col_idx >= cols {
                    break;
                }

                let attrs = cell_ref.attrs();
                // Only the Block shape swaps fg/bg; Bar/Underline render the cell
                // normally and get a sub-cell overlay glyph after the loop.
                let cursor_paint = cursor_paint_at(cursor, col_idx, row_idx);
                let abs_row = row_offset + row_idx;
                let paint = paint_cell(
                    col_idx,
                    abs_row,
                    attrs,
                    default_bg,
                    default_fg,
                    ansi,
                    cursor_paint,
                    &overlays,
                );
                let text = cell_ref.str();
                let wide = text.chars().next().is_some_and(|ch| unicode_width(ch) > 1);
                let columns = covered_columns(col_idx, if wide { 2 } else { 1 }, cols);
                last_col = columns.end;
                let place = CellPlace {
                    columns,
                    row: row_idx,
                    absolute_row: abs_row,
                };
                self.push_cell(place, text, attrs, paint, &overlays, queue);
            }
            // Trailing cells in the row (incl. cursor on empty cell).
            let abs_row = row_offset + row_idx;
            for col_idx in last_col..cols {
                // Only a Block cursor fills the empty trailing cell; Bar/Underline
                // get an overlay glyph after the loop instead.
                let is_block_cursor = matches!(
                    cursor,
                    Some((cx, cy, _, CursorPaint::Block)) if row_idx == cy && col_idx == cx
                );
                let mut bg = if is_block_cursor {
                    default_fg
                } else {
                    default_bg
                };
                // vi copy mode cursor cell: trailing 영역 (콘텐츠 없는 row 끝) 에 vi cursor 가 위치한 경우 강조.
                if let Some((pt, cursor_bg, _)) = overlays.vi_cursor
                    && pt.col == col_idx
                    && pt.absolute_row == abs_row
                {
                    bg = composite_over(*cursor_bg, bg);
                }
                self.bg_instances.push(BgInstance {
                    pos: [col_idx as f32, row_idx as f32],
                    viewport_offset: off,
                    bg_color: bg,
                });
            }
        }

        // Bar/Underline cursor overlay: pushed after every cell glyph so the
        // block element renders on top of the character under the cursor. Block
        // cursors are already drawn via the fg/bg swap above.
        if let Some((cx, cy, wide, shape)) = cursor
            && let Some(glyph_ch) = shape.overlay_glyph()
            && cy < rows
        {
            // Underline spans both cells of a wide glyph; a bar marks only the
            // primary (left) cell.
            let span = if shape == CursorPaint::Underline && wide {
                2
            } else {
                1
            };
            for i in 0..span {
                let col = cx + i;
                if col < cols {
                    self.push_overlay_glyph(glyph_ch, col, cy, default_fg, off, queue);
                }
            }
        }

        // Right + bottom gutter (fractional cell area beyond grid).
        for row_idx in 0..rows {
            self.bg_instances.push(BgInstance {
                pos: [cols as f32, row_idx as f32],
                viewport_offset: off,
                bg_color: default_bg,
            });
        }
        for col_idx in 0..=cols {
            self.bg_instances.push(BgInstance {
                pos: [col_idx as f32, rows as f32],
                viewport_offset: off,
                bg_color: default_bg,
            });
        }
    }

    /// 칸 하나의 바탕, 글리프 아래 선, 글리프, 글리프 위 선을 낸다. 현재 화면과 스크롤한 위치가 함께 쓴다.
    /// 선 판단은 공백 칸 검사 앞이라 글자가 없는 칸도 선을 긋는다.
    fn push_cell(
        &mut self,
        place: CellPlace,
        text: &str,
        attrs: &termwiz::cell::CellAttributes,
        paint: CellPaint,
        overlays: &CellOverlays<'_>,
        queue: &wgpu::Queue,
    ) {
        let (_, covered_by_preedit) = fill_cell(
            (&mut self.bg_instances, &mut self.decorations),
            &place,
            attrs,
            &paint,
            overlays.preedit,
            &self.current_line_geometry,
            self.current_viewport_offset,
        );
        let CellPlace { columns, row, .. } = place;
        let col = columns.start;
        if draws_glyph(text, attrs, covered_by_preedit) {
            self.push_cell_glyph(col, row, text, attrs, paint.fg, queue);
        }
    }

    fn push_cell_glyph(
        &mut self,
        col: usize,
        row: usize,
        text: &str,
        attrs: &termwiz::cell::CellAttributes,
        fg_color: GpuRgba,
        queue: &wgpu::Queue,
    ) {
        let Some(ch) = text.chars().next() else {
            return;
        };
        let key = GlyphKey {
            ch,
            bold: attrs.intensity() == termwiz::cell::Intensity::Bold,
            italic: attrs.italic(),
        };
        if let Some(entry) = self.atlas.get_or_insert(key, &mut self.font_config, queue)
            && entry.width > 0.0
            && entry.height > 0.0
        {
            self.glyph_instances.push(GlyphInstance {
                pos: [col as f32, row as f32],
                viewport_offset: self.current_viewport_offset,
                uv_offset: [entry.uv_x, entry.uv_y],
                uv_size: [entry.uv_w, entry.uv_h],
                fg_color,
                glyph_offset: [entry.offset_x, entry.offset_y],
                glyph_size: [entry.width, entry.height],
                page: entry.page,
                _pad: 0,
            });
        }
    }

    /// Push a single glyph instance used to overlay a sub-cell cursor shape
    /// (bar/underline block element) on top of the cell under the cursor.
    fn push_overlay_glyph(
        &mut self,
        ch: char,
        col: usize,
        row: usize,
        color: GpuRgba,
        off: [f32; 2],
        queue: &wgpu::Queue,
    ) {
        let key = GlyphKey {
            ch,
            bold: false,
            italic: false,
        };
        if let Some(entry) = self.atlas.get_or_insert(key, &mut self.font_config, queue)
            && entry.width > 0.0
            && entry.height > 0.0
        {
            self.glyph_instances.push(GlyphInstance {
                pos: [col as f32, row as f32],
                viewport_offset: off,
                uv_offset: [entry.uv_x, entry.uv_y],
                uv_size: [entry.uv_w, entry.uv_h],
                fg_color: color,
                glyph_offset: [entry.offset_x, entry.offset_y],
                glyph_size: [entry.width, entry.height],
                page: entry.page,
                _pad: 0,
            });
        }
    }

    /// Compute terminal grid size from a viewport rect (physical pixels).
    pub fn grid_size_for_rect(&self, rect: &PhysicalRect) -> (usize, usize) {
        self.font_config
            .metrics
            .grid_size(rect.width.value(), rect.height.value())
    }

    fn append_preedit_overlay(
        &mut self,
        preedit: Option<&RenderPreedit>,
        queue: &wgpu::Queue,
        cols: usize,
        rows: usize,
        top_row: usize,
    ) {
        let Some(preedit) = preedit else {
            return;
        };
        let Some(screen_row) = preedit.anchor.absolute_row.checked_sub(top_row) else {
            return;
        };
        if preedit.text.is_empty() || screen_row >= rows || preedit.anchor.col >= cols {
            return;
        }

        let off = self.current_viewport_offset;
        let mut col_idx = preedit.anchor.col;
        for ch in preedit.text.chars() {
            if col_idx >= cols {
                break;
            }

            let width = unicode_width(ch);
            for i in 0..width {
                if col_idx + i < cols {
                    self.bg_instances.push(BgInstance {
                        pos: [(col_idx + i) as f32, screen_row as f32],
                        viewport_offset: off,
                        bg_color: preedit.bg_color,
                    });
                }
            }

            let key = GlyphKey {
                ch,
                bold: false,
                italic: false,
            };
            if let Some(entry) = self.atlas.get_or_insert(key, &mut self.font_config, queue)
                && entry.width > 0.0
                && entry.height > 0.0
            {
                self.glyph_instances.push(GlyphInstance {
                    pos: [col_idx as f32, screen_row as f32],
                    viewport_offset: off,
                    uv_offset: [entry.uv_x, entry.uv_y],
                    uv_size: [entry.uv_w, entry.uv_h],
                    fg_color: preedit.fg_color,
                    glyph_offset: [entry.offset_x, entry.offset_y],
                    glyph_size: [entry.width, entry.height],
                    page: entry.page,
                    _pad: 0,
                });
            }

            col_idx += width;
        }
    }

    /// 필요한 만큼 버퍼를 늘리고 종류별로 프레임 데이터를 한 번 업로드한다.
    pub fn flush_buffers(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.decorations.under.upload(device, queue);
        self.decorations.over.upload(device, queue);
        let bg_len = self.bg_instances.len();
        let glyph_len = self.glyph_instances.len();
        let needed = bg_len.max(glyph_len);

        if needed > self.max_instances {
            let mut new_cap = self.max_instances.max(1);
            while new_cap < needed {
                new_cap = new_cap.saturating_mul(2);
            }
            // Hard ceiling — 16M instances ≈ 1 GiB. Above this, clamp + warn.
            const HARD_CAP: usize = 16 * 1024 * 1024;
            if new_cap > HARD_CAP {
                tracing::warn!(
                    target: "tasty::gfx::renderer",
                    "renderer instance count {} exceeds hard cap {}; clamping",
                    needed,
                    HARD_CAP
                );
                new_cap = HARD_CAP;
                self.bg_instances.truncate(HARD_CAP);
                self.glyph_instances.truncate(HARD_CAP);
            }
            self.bg_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bg_instances"),
                size: (new_cap * std::mem::size_of::<BgInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.glyph_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("glyph_instances"),
                size: (new_cap * std::mem::size_of::<GlyphInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.max_instances = new_cap;
        }

        if bg_len > 0 {
            queue.write_buffer(
                &self.bg_instance_buffer,
                0,
                bytemuck::cast_slice(&self.bg_instances),
            );
        }
        if glyph_len > 0 {
            queue.write_buffer(
                &self.glyph_instance_buffer,
                0,
                bytemuck::cast_slice(&self.glyph_instances),
            );
        }
    }

    /// Issue all accumulated draws (background, underline, glyph, then upper lines) into a single
    /// render pass, applying per-surface scissor rects around the draw ranges.
    pub fn render_all<'a>(
        &'a self,
        render_pass: &mut wgpu::RenderPass<'a>,
        surface_width: u32,
        surface_height: u32,
    ) {
        if self.surface_ranges.is_empty() {
            return;
        }

        let any_bg = self.surface_ranges.iter().any(|(_, bg, _)| !bg.is_empty());
        let any_glyph = self.surface_ranges.iter().any(|(_, _, gl)| !gl.is_empty());

        if any_bg {
            render_pass.set_pipeline(&self.bg_pipeline);
            render_pass.set_bind_group(0, &self.bg_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.bg_instance_buffer.slice(..));
            for (rect, bg_range, _) in &self.surface_ranges {
                if bg_range.is_empty() {
                    continue;
                }
                let (x, y, w, h) = clip_scissor(rect, surface_width, surface_height);
                render_pass.set_scissor_rect(x, y, w, h);
                render_pass.draw(0..6, bg_range.clone());
                self.last_frame_bg_draws
                    .set(self.last_frame_bg_draws.get() + 1);
            }
        }

        let under = self.decorations.under.draw(
            render_pass,
            &self.line_pipeline,
            &self.bg_bind_group,
            surface_width,
            surface_height,
        );
        if any_glyph {
            render_pass.set_pipeline(&self.glyph_pipeline);
            render_pass.set_bind_group(0, &self.glyph_bind_group, &[]);
            render_pass.set_vertex_buffer(0, self.glyph_instance_buffer.slice(..));
            for (rect, _, gl_range) in &self.surface_ranges {
                if gl_range.is_empty() {
                    continue;
                }
                let (x, y, w, h) = clip_scissor(rect, surface_width, surface_height);
                render_pass.set_scissor_rect(x, y, w, h);
                render_pass.draw(0..6, gl_range.clone());
                self.last_frame_glyph_draws
                    .set(self.last_frame_glyph_draws.get() + 1);
            }
        }
        let over = self.decorations.over.draw(
            render_pass,
            &self.line_pipeline,
            &self.bg_bind_group,
            surface_width,
            surface_height,
        );
        self.last_frame_line_draws
            .set(self.last_frame_line_draws.get() + under + over);
    }

    /// Frame 종료 시점의 draw call 카운트 `(bg, glyph, 장식을 포함한 전체)`. `render_all`
    /// 직후 (render() 끝) 에 호출되는 의미. `RenderPass::draw()` 호출만 셈 —
    /// `set_pipeline` / `set_scissor_rect` 는 포함하지 않음.
    pub fn draw_call_count(&self) -> (u32, u32, u32) {
        let bg = self.last_frame_bg_draws.get();
        let gl = self.last_frame_glyph_draws.get();
        (bg, gl, bg + gl + self.last_frame_line_draws.get())
    }

    /// 활성 (bg 또는 glyph range 비어있지 않은) surface 의 수.
    /// `regions` 의 변수 type 에 의존하지 않고 draw 결과로부터 직접 센다.
    pub fn active_surface_count(&self) -> u32 {
        self.surface_ranges
            .iter()
            .filter(|(_, bg, gl)| !bg.is_empty() || !gl.is_empty())
            .count() as u32
    }

    /// 글리프 atlas를 변경하지 않고 현재 통계를 반환한다.
    pub fn atlas_stats(&self) -> AtlasStats {
        AtlasStats {
            eviction_count: self.atlas.eviction_count(),
            active_pages: self.atlas.active_page_count(),
            entry_count_sum: self.atlas.entry_count_sum(),
        }
    }

    /// Get cell width in pixels.
    pub fn cell_width(&self) -> f32 {
        self.font_config.metrics.cell_width
    }

    /// Get cell height in pixels.
    pub fn cell_height(&self) -> f32 {
        self.font_config.metrics.cell_height
    }

    /// The font values the renderer currently draws with.
    pub fn font_request(&self) -> &tasty_font::FontRequest {
        self.font_config.request()
    }

    /// Number of `update_font` calls since the renderer was built.
    #[cfg(debug_assertions)]
    pub fn font_updates(&self) -> u64 {
        self.font_updates
    }
}

fn clip_scissor(
    viewport: &PhysicalRect,
    surface_width: u32,
    surface_height: u32,
) -> (u32, u32, u32, u32) {
    let x = (viewport.x.value().max(0.0) as u32).min(surface_width.saturating_sub(1));
    let y = (viewport.y.value().max(0.0) as u32).min(surface_height.saturating_sub(1));
    let max_w = surface_width.saturating_sub(x);
    let max_h = surface_height.saturating_sub(y);
    let w = (viewport.width.value().max(1.0) as u32).min(max_w).max(1);
    let h = (viewport.height.value().max(1.0) as u32).min(max_h).max(1);
    (x, y, w, h)
}

#[cfg(test)]
#[path = "renderer/tests/cell_decor_tests.rs"]
mod cell_decor_tests;
#[cfg(test)]
#[path = "renderer/tests/cell_paint_tests.rs"]
mod cell_paint_tests;
#[cfg(test)]
#[path = "renderer/tests/change_track_tests.rs"]
mod change_track_tests;
#[cfg(test)]
#[path = "renderer/tests/hidden_cell_tests.rs"]
mod hidden_cell_tests;
#[cfg(test)]
#[path = "renderer/tests/search_paint_tests.rs"]
mod search_paint_tests;
