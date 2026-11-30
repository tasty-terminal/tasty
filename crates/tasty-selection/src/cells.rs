//! 선택이 덮는 화면 칸의 모습. 같은 터미널의 두 시점을 비교해 선택한 글자가 그대로인지 본다.

use crate::{SelectionMode, TextSelection, is_selected, screen_line_soft_wrapped};

/// 선택과 겹치는 칸마다 시작 열·폭·글자, 행마다 다음 행과의 연결 여부.
/// 값이 같으면 하이라이트와 복사 결과가 같은 칸의 같은 글자를 가리킨다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedCells {
    rows: Vec<SelectedRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelectedRow {
    /// (시작 열, 폭, 글자 전체). 넓은 글자는 선택이 둘째 칸에만 걸쳐도 넣는다.
    cells: Vec<(usize, usize, String)>,
    /// 복사가 이 행을 다음 행에 바로 붙이는지(소프트 줄바꿈). 사각 선택은 행을 붙이지 않아 늘 false다.
    /// 추출기의 판정은 행 마지막 칸을 보므로 그 칸이 선택에 든 행에서는 `cells`와 함께 바뀐다.
    joins_next: bool,
}

/// 선택이 이 화면의 격자 안에 있으면 그 칸들을 읽는다.
/// 두 끝 epoch가 화면과 다르거나 선택 행이 스크롤백·격자 밖에 있으면 None이다. 읽지 못한 행은 같다고 보지 않는다.
pub fn selected_cells(
    view: &tasty_terminal::TerminalReadView<'_>,
    selection: &TextSelection,
) -> Option<SelectedCells> {
    let epoch = view.cut().epoch;
    if selection.anchor.epoch != epoch || selection.cursor.epoch != epoch {
        return None;
    }
    let norm = selection.normalized();
    let screen_start = view.screen_start();
    if norm.start.absolute_row < screen_start || norm.end.absolute_row >= view.end_row() {
        return None;
    }
    let cols = view.cols();
    let first = norm.start.absolute_row - screen_start;
    let last = norm.end.absolute_row - screen_start;
    let mut rows = Vec::with_capacity(last - first + 1);
    view.for_each_screen_line(first..last + 1, |screen_row, line| {
        let abs_row = screen_row + screen_start;
        let cells = line
            .visible_cells()
            .filter_map(|cell| {
                let col = cell.cell_index();
                let width = cell.width().max(1);
                (col..col + width)
                    .any(|c| is_selected(c, abs_row, &norm))
                    .then(|| (col, width, cell.str().to_string()))
            })
            .collect();
        let joins_next = norm.mode != SelectionMode::Block
            && screen_row < last
            && screen_line_soft_wrapped(line, cols);
        rows.push(SelectedRow { cells, joins_next });
    });
    (rows.len() == last - first + 1).then_some(SelectedCells { rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SelectionPoint;
    use tasty_terminal::Terminal;

    fn screen(cols: usize, bytes: &[u8]) -> Terminal {
        let mut terminal = Terminal::new_detached(cols, 3);
        terminal.feed_bytes(bytes);
        terminal
    }

    /// 화면 `(row, col)`에서 `(row, col)`까지의 일반 선택.
    fn span(terminal: &Terminal, from: (usize, usize), to: (usize, usize)) -> TextSelection {
        let cut = terminal.content_cut();
        let point = |(row, col): (usize, usize)| SelectionPoint {
            epoch: cut.epoch,
            col,
            absolute_row: cut.screen_start + row,
        };
        TextSelection {
            anchor: point(from),
            cursor: point(to),
            mode: SelectionMode::Normal,
            surface_id: 1,
            dragging: true,
        }
    }

    fn cells(terminal: &Terminal, selection: &TextSelection) -> Option<SelectedCells> {
        terminal.with_content(|view| selected_cells(&view, selection))
    }

    /// `before`에 `after`를 덧붙인 화면에서 같은 선택의 칸이 그대로인지.
    fn unchanged(
        cols: usize,
        before: &[u8],
        after: &[u8],
        from: (usize, usize),
        to: (usize, usize),
    ) -> bool {
        let mut terminal = screen(cols, before);
        let selection = span(&terminal, from, to);
        let old = cells(&terminal, &selection).expect("on screen");
        terminal.feed_bytes(after);
        cells(&terminal, &selection).expect("on screen") == old
    }

    #[test]
    fn a_change_outside_the_selected_cells_keeps_them_equal() {
        assert!(unchanged(20, b"KEEP_ME 1", b"\x1b[1;9H2", (0, 0), (0, 6)));
        assert!(unchanged(
            20,
            b"KEEP_ME\r\nx",
            b"\x1b[2;1Hy",
            (0, 0),
            (0, 6)
        ));
    }

    #[test]
    fn overwriting_a_selected_cell_differs() {
        assert!(!unchanged(20, b"KEEP_ME", b"\x1b[1;3HX", (0, 0), (0, 6)));
        assert!(!unchanged(
            20,
            b"KEEP_ME",
            b"\x1b[1;1H\x1b[K",
            (0, 0),
            (0, 6)
        ));
    }

    #[test]
    fn wide_and_combining_text_is_compared_by_cell() {
        assert!(!unchanged(
            20,
            "가나다".as_bytes(),
            "\x1b[1;3H라".as_bytes(),
            (0, 0),
            (0, 5)
        ));
        // 결합 부호가 붙은 글자는 칸의 글자 전체로 비교한다.
        assert!(!unchanged(
            20,
            "e\u{301}x".as_bytes(),
            "\x1b[1;1Ha\u{301}".as_bytes(),
            (0, 0),
            (0, 1)
        ));
        assert!(unchanged(
            20,
            "e\u{301}x".as_bytes(),
            "\x1b[1;1He\u{301}".as_bytes(),
            (0, 0),
            (0, 1)
        ));
        // 선택 끝이 넓은 글자의 둘째 칸에만 걸친다.
        assert!(!unchanged(
            20,
            "ab가".as_bytes(),
            "\x1b[1;3H나".as_bytes(),
            (0, 0),
            (0, 3)
        ));
        assert!(unchanged(
            20,
            "ab가".as_bytes(),
            "\x1b[1;3H가".as_bytes(),
            (0, 0),
            (0, 3)
        ));
    }

    #[test]
    fn a_selection_across_rows_compares_every_row_and_its_join() {
        // 소프트 줄바꿈된 첫 행은 다음 행에 붙고, 끊긴 첫 행은 붙지 않는다.
        let wrapped = screen(4, b"abcdefg");
        let broken = screen(4, b"abc\r\ndefg");
        let a = span(&wrapped, (0, 0), (1, 2));
        let b = span(&broken, (0, 0), (1, 2));
        assert_ne!(cells(&wrapped, &a), cells(&broken, &b));
        assert!(!unchanged(4, b"abcdefg", b"\x1b[2;2HX", (0, 0), (1, 2)));
        assert!(unchanged(4, b"abcdefg", b"\x1b[2;4HX", (0, 0), (1, 2)));
    }

    #[test]
    fn a_selection_off_the_grid_or_from_another_epoch_is_not_read() {
        let terminal = screen(20, b"KEEP_ME");
        let mut below = span(&terminal, (0, 0), (0, 3));
        below.cursor.absolute_row = terminal.content_cut().end_row();
        assert_eq!(cells(&terminal, &below), None);
        let other = screen(20, b"KEEP_ME");
        assert_eq!(cells(&other, &span(&terminal, (0, 0), (0, 3))), None);
    }
}
