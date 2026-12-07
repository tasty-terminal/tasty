//! Mouse selection and vi copy mode for one terminal window. Coordinates carry the history epoch.
use crate::vi_copy::ViCopyMode;
use std::time::Instant;
use tasty_selection::{SelectionMode, SelectionPoint, TextSelection};

#[derive(Default)]
pub struct TerminalSelection {
    pub mouse: Option<TextSelection>,
    pub vi: Option<ViCopyMode>,
    last_click_time: Option<Instant>,
    last_click_pos: Option<SelectionPoint>,
    click_count: u8,
}

impl TerminalSelection {
    pub fn active(&self) -> Option<TextSelection> {
        self.vi
            .as_ref()
            .map(ViCopyMode::live_selection)
            .or_else(|| self.mouse.clone())
    }

    pub fn extend(&mut self, surface_id: u32, point: SelectionPoint) {
        if let Some(sel) = &mut self.mouse {
            // Existing selection: keep anchor, move cursor
            if sel.surface_id == surface_id && sel.anchor.epoch == point.epoch {
                sel.cursor = point;
                sel.mode = SelectionMode::Normal;
                sel.dragging = true;
            }
        } else if let Some(anchor) = self.last_click_pos.filter(|p| p.epoch == point.epoch) {
            // No selection but have a previous click position: use it as anchor
            self.mouse = Some(TextSelection {
                anchor,
                cursor: point,
                mode: SelectionMode::Normal,
                surface_id,
                dragging: true,
            });
        }
    }

    pub fn start(
        &mut self,
        surface_id: u32,
        point: SelectionPoint,
        word_bounds: (usize, usize),
        cols: usize,
        now: Instant,
    ) {
        // Detect multi-click
        let same_pos = self
            .last_click_pos
            .is_some_and(|previous| previous == point);
        let within_time = self
            .last_click_time
            .is_some_and(|t| now.duration_since(t).as_millis() < 400);
        if same_pos && within_time {
            self.click_count = (self.click_count + 1).min(3);
        } else {
            self.click_count = 1;
        }
        self.last_click_time = Some(now);
        self.last_click_pos = Some(point);

        let (mode, dragging) = match self.click_count {
            2 => (SelectionMode::Word, false),
            3 => {
                self.click_count = 0; // Reset after triple
                (SelectionMode::Line, false)
            }
            _ => (SelectionMode::Normal, true),
        };

        // For word/line mode, expand anchor/cursor
        let (anchor, cursor) = match mode {
            SelectionMode::Word => {
                let (start_col, end_col) = word_bounds;
                (
                    SelectionPoint {
                        col: start_col,
                        ..point
                    },
                    SelectionPoint {
                        col: end_col,
                        ..point
                    },
                )
            }
            SelectionMode::Line => (
                SelectionPoint { col: 0, ..point },
                SelectionPoint {
                    col: cols.saturating_sub(1),
                    ..point
                },
            ),
            SelectionMode::Normal | SelectionMode::Block => {
                // Clear any existing selection on single click. Block mode
                // is never produced by mouse click — defensive default.
                (point, point)
            }
        };

        self.mouse = Some(TextSelection {
            anchor,
            cursor,
            mode,
            surface_id,
            dragging,
        });
    }
}

/// Find word boundaries around the given column in the given absolute row.
pub fn word_bounds(
    view: &tasty_terminal::TerminalReadView<'_>,
    point: SelectionPoint,
) -> (usize, usize) {
    let col = point.col;
    let absolute_row = point.absolute_row;
    let row_text: Vec<(String, usize)> = if absolute_row < view.screen_start() {
        let Some(line) = view.scrollback_line_full(absolute_row) else {
            return (col, col);
        };
        let mut result = Vec::new();
        let mut c = 0;
        for (text, _) in line.cells() {
            result.push((text.to_string(), c));
            c += tasty_cell_width::unicode_width(text.chars().next().unwrap_or(' '));
        }
        result
    } else {
        let lines = view.surface().screen_lines();
        let Some(line) = lines.get(absolute_row - view.screen_start()) else {
            return (col, col);
        };
        line.visible_cells()
            .map(|cell| (cell.str().to_string(), cell.cell_index()))
            .collect()
    };

    // Find which cell the col is in
    let is_word_char = |s: &str| -> bool {
        s.chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    };

    // Find the cell at col
    let target_idx = row_text
        .iter()
        .position(|(_, c)| *c >= col)
        .unwrap_or(row_text.len().saturating_sub(1));
    if row_text.is_empty() {
        return (col, col);
    }
    let target_idx = target_idx.min(row_text.len() - 1);
    let word = is_word_char(&row_text[target_idx].0);

    // Expand left
    let mut start = target_idx;
    while start > 0 && is_word_char(&row_text[start - 1].0) == word {
        start -= 1;
    }
    // Expand right
    let mut end = target_idx;
    while end + 1 < row_text.len() && is_word_char(&row_text[end + 1].0) == word {
        end += 1;
    }

    let start_col = row_text[start].1;
    let end_text = &row_text[end].0;
    let end_ch = end_text.chars().next().unwrap_or(' ');
    let end_col = row_text[end].1 + tasty_cell_width::unicode_width(end_ch) - 1;
    (start_col, end_col)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn mouse_clicks_cycle_from_character_to_word_to_line_then_restart() {
        let term = tasty_terminal::Terminal::new_detached(12, 2);
        let point = SelectionPoint {
            epoch: term.content_cut().epoch,
            absolute_row: 0,
            col: 4,
        };
        let now = Instant::now();
        let mut selection = TerminalSelection::default();
        for (delay, mode, bounds) in [
            (0, SelectionMode::Normal, (4, 4)),
            (80, SelectionMode::Word, (3, 6)),
            (160, SelectionMode::Line, (0, 11)),
            (240, SelectionMode::Normal, (4, 4)),
            (640, SelectionMode::Normal, (4, 4)),
        ] {
            selection.start(7, point, (3, 6), 12, now + Duration::from_millis(delay));
            let picked = selection.active().unwrap();
            assert_eq!(picked.mode, mode);
            assert_eq!((picked.anchor.col, picked.cursor.col), bounds);
        }
    }
}
