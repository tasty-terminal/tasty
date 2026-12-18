//! CPU-side instance reuse for consecutive, overlay-free display frames.
//! Keep the previous accumulator intact, so changing panes incur no per-pane copy.
use super::{BgInstance, GlyphInstance, GpuRgb, GpuRgba, types::LineInstance};
use std::{collections::HashMap, ops::Range};

/// These overlays are not represented in the content revision.
pub(super) fn eligible(
    selection: bool,
    vi: bool,
    preedit: bool,
    link: bool,
    search: bool,
    matches: bool,
) -> bool {
    matches && !(selection || vi || preedit || link || search)
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Key {
    pub cut: tasty_terminal::ContentCut,
    pub top: usize,
    pub bounds: [f32; 4],
    pub grid: [f32; 3],
    pub ansi: [GpuRgb; 16],
    pub bg: GpuRgba,
    pub fg: GpuRgba,
    pub cursor: Option<(usize, usize, tasty_terminal::CursorShape)>,
    pub shown: bool,
    pub reversed: bool,
    pub reverse_enabled: bool,
    pub eviction: u64,
}

pub(super) struct Slice {
    pub key: Key,
    pub bg: Range<usize>,
    pub glyphs: Range<usize>,
    pub under: Range<usize>,
    pub over: Range<usize>,
    pub pages: u32,
}

#[derive(Default)]
pub(super) struct Cache {
    pub previous: HashMap<u32, Slice>,
    pub next: HashMap<u32, Slice>,
    pub bg: Vec<BgInstance>,
    pub glyphs: Vec<GlyphInstance>,
    pub under: Vec<LineInstance>,
    pub over: Vec<LineInstance>,
}

impl super::CellRenderer {
    pub(super) fn rotate_instances(&mut self) {
        let cache = &mut self.reuse;
        std::mem::swap(&mut cache.previous, &mut cache.next);
        cache.next.clear();
        std::mem::swap(&mut cache.bg, &mut self.bg_instances);
        std::mem::swap(&mut cache.glyphs, &mut self.glyph_instances);
        std::mem::swap(&mut cache.under, &mut self.decorations.under.instances);
        std::mem::swap(&mut cache.over, &mut self.decorations.over.instances);
    }

    pub(super) fn reuse_instances(
        &mut self,
        id: u32,
        key: &Key,
        viewport: super::PhysicalRect,
    ) -> bool {
        let cache = &self.reuse;
        let Some(slice) = cache.previous.get(&id).filter(|slice| slice.key == *key) else {
            return false;
        };
        if !self.changes.reuse(id) {
            return false;
        }
        self.atlas.touch_pages(slice.pages);
        let start = self.bg_instances.len() as u32;
        let glyph = self.glyph_instances.len() as u32;
        self.bg_instances
            .extend_from_slice(&cache.bg[slice.bg.clone()]);
        self.glyph_instances
            .extend_from_slice(&cache.glyphs[slice.glyphs.clone()]);
        self.decorations
            .under
            .instances
            .extend_from_slice(&cache.under[slice.under.clone()]);
        self.decorations
            .over
            .instances
            .extend_from_slice(&cache.over[slice.over.clone()]);
        self.decorations.under.finish_surface(viewport);
        self.decorations.over.finish_surface(viewport);
        self.surface_ranges.push((
            viewport,
            start..self.bg_instances.len() as u32,
            glyph..self.glyph_instances.len() as u32,
        ));
        tracing::trace!(target:"tasty::gfx::perf",surface_id=id,"cell instance hit");
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_terminal::{CursorShape, Terminal};
    fn base() -> Key {
        let terminal = Terminal::new_detached(80, 24);
        Key {
            cut: terminal.with_content(|v| v.cut()),
            top: 0,
            bounds: [0., 0., 800., 480.],
            grid: [10., 20., 16.],
            ansi: [GpuRgb::dangerously_force_from_array([0.3; 3]); 16],
            fg: GpuRgba::dangerously_force_from_array([1.; 4]),
            bg: GpuRgba::dangerously_force_from_array([0.; 4]),
            cursor: Some((0, 0, CursorShape::Default)),
            shown: true,
            reversed: false,
            reverse_enabled: true,
            eviction: 0,
        }
    }
    macro_rules! miss {
        ($name:ident,$key:ident,$body:expr) => {
            #[test]
            fn $name() {
                let a = base();
                let mut $key = a;
                $body;
                assert!($key != a);
            }
        };
    }
    miss!(revision, k, k.cut.revision += 1);
    miss!(epoch, k, k.cut.epoch = base().cut.epoch);
    miss!(alternate, k, k.cut.alternate = true);
    miss!(retained_rows, k, k.cut.first_row += 1);
    miss!(scrollback, k, k.cut.screen_start += 1);
    miss!(scroll_position, k, k.top += 1);
    miss!(columns, k, k.cut.cols += 1);
    miss!(rows, k, k.cut.rows += 1);
    miss!(horizontal_origin, k, k.bounds[0] += 1.);
    miss!(vertical_origin, k, k.bounds[1] += 1.);
    miss!(width, k, k.bounds[2] += 1.);
    miss!(height, k, k.bounds[3] += 1.);
    miss!(cell_width, k, k.grid[0] += 1.);
    miss!(cell_height, k, k.grid[1] += 1.);
    miss!(baseline, k, k.grid[2] += 1.);
    miss!(
        palette,
        k,
        k.ansi[15] = GpuRgb::dangerously_force_from_array([0.4; 3])
    );
    miss!(background, k, k.bg = k.fg);
    miss!(foreground, k, k.fg = k.bg);
    miss!(
        cursor_position,
        k,
        k.cursor = Some((1, 0, CursorShape::Default))
    );
    miss!(
        cursor_shape,
        k,
        k.cursor = Some((0, 0, CursorShape::SteadyBar))
    );
    miss!(cursor_visibility, k, k.cursor = None);
    miss!(focus, k, k.shown = false);
    miss!(reverse_mode, k, k.reversed = true);
    miss!(reverse_setting, k, k.reverse_enabled = false);
    miss!(atlas_reuse, k, k.eviction += 1);
    #[test]
    fn selection() {
        assert!(!eligible(true, false, false, false, false, true));
    }
    #[test]
    fn vi_cursor() {
        assert!(!eligible(false, true, false, false, false, true));
    }
    #[test]
    fn preedit() {
        assert!(!eligible(false, false, true, false, false, true));
    }
    #[test]
    fn link_hover() {
        assert!(!eligible(false, false, false, true, false, true));
    }
    #[test]
    fn search() {
        assert!(!eligible(false, false, false, false, true, true));
    }
    #[test]
    fn stale_view() {
        assert!(!eligible(false, false, false, false, false, false));
    }
    #[test]
    fn clean() {
        assert!(eligible(false, false, false, false, false, true));
    }
}
