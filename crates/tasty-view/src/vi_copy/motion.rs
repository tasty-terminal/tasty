use tasty_selection::SelectionPoint;

/// 한 글자가 word character 인가? (vi 의 `iskeyword` 기본값과 동일)
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// 한 row 의 셀 텍스트를 col → char 매핑으로 추출. col 인덱스는 visible_cells 의
/// cell_index 와 동일 (멀티-byte 셀의 시작 col).
pub(super) fn row_chars(
    terminal: &tasty_terminal::TerminalReadView<'_>,
    abs_row: usize,
) -> Vec<(usize, char)> {
    let scrollback_len = terminal.screen_start();
    let mut out: Vec<(usize, char)> = Vec::new();
    if abs_row < scrollback_len {
        if let Some(line) = terminal.scrollback_line_full(abs_row) {
            out = history_chars(&line);
        }
    } else {
        let screen_row = abs_row - scrollback_len;
        if let Some(line) = terminal.screen_lines().get(screen_row) {
            for cell in line.visible_cells() {
                let col = cell.cell_index();
                let ch = cell.str().chars().next().unwrap_or(' ');
                out.push((col, ch));
            }
        }
    }
    out
}

fn history_chars(line: &tasty_terminal::ScrollbackLine) -> Vec<(usize, char)> {
    let mut out = Vec::with_capacity(line.cell_count());
    let mut col = 0usize;
    for (text, _) in line.cells() {
        let ch = text.chars().next().unwrap_or(' ');
        out.push((col, ch));
        #[cfg(feature = "gui")]
        let w = tasty_cell_width::unicode_width(ch);
        #[cfg(not(feature = "gui"))]
        let w = if ch.is_ascii() { 1 } else { 2 };
        col += w.max(1);
    }
    out
}

/// `from..=to` 행의 (abs_row, col, char)를 행 순서대로 펼친다. history 행은 한 구간으로
/// 읽어 디스크 행마다 파일을 열지 않는다.
pub(super) fn rows_chars(
    terminal: &tasty_terminal::TerminalReadView<'_>,
    from: usize,
    to: usize,
) -> Vec<(usize, usize, char)> {
    let history_end = to.saturating_add(1).min(terminal.screen_start()).max(from);
    let mut flat = Vec::new();
    terminal.for_each_scrollback_line(from..history_end, |r, line| {
        flat.extend(history_chars(line).into_iter().map(|(c, ch)| (r, c, ch)));
    });
    for r in history_end..=to {
        flat.extend(row_chars(terminal, r).into_iter().map(|(c, ch)| (r, c, ch)));
    }
    flat
}

/// word jump 종류.
#[derive(Debug, Clone, Copy)]
pub enum WordJump {
    /// `w` — 다음 word 의 시작.
    NextStart,
    /// `b` — 이전 word 의 시작.
    PrevStart,
    /// `e` — 다음 word 의 끝.
    NextEnd,
    /// `W` — 다음 WORD (whitespace-delimited) 의 시작.
    NextStartBig,
    /// `B` — 이전 WORD 의 시작.
    PrevStartBig,
    /// `E` — 다음 WORD 의 끝.
    NextEndBig,
}

fn is_big_word_char(ch: char) -> bool {
    !ch.is_whitespace()
}

fn class(kind: WordJump, ch: char) -> bool {
    match kind {
        WordJump::NextStartBig | WordJump::PrevStartBig | WordJump::NextEndBig => {
            is_big_word_char(ch)
        }
        _ => is_word_char(ch),
    }
}

/// 단어 점프. `count` 반복.
pub fn word_jump(
    terminal: &tasty_terminal::TerminalReadView<'_>,
    start: SelectionPoint,
    kind: WordJump,
    count: usize,
) -> SelectionPoint {
    let scrollback_len = terminal.screen_start();
    let rows = terminal.rows();
    let total_rows = scrollback_len + rows;
    let mut cur = start;
    for _ in 0..count {
        cur = word_jump_once(terminal, cur, kind, total_rows);
    }
    cur
}

fn word_jump_once(
    terminal: &tasty_terminal::TerminalReadView<'_>,
    start: SelectionPoint,
    kind: WordJump,
    total_rows: usize,
) -> SelectionPoint {
    // 커서 앞뒤 20행으로 단어 검색 범위를 제한한다.
    let span: isize = 30;
    let from = (start.absolute_row as isize - span).max(terminal.first_row() as isize) as usize;
    let to = ((start.absolute_row as isize + span) as usize).min(total_rows.saturating_sub(1));
    let flat = rows_chars(terminal, from, to);
    if flat.is_empty() {
        return start;
    }
    // start 위치를 flat 안의 index 로 매핑 (없으면 가까운 위치).
    let mut idx = flat
        .iter()
        .position(|(r, c, _)| {
            *r > start.absolute_row || (*r == start.absolute_row && *c >= start.col)
        })
        .unwrap_or(flat.len() - 1);
    match kind {
        WordJump::NextStart | WordJump::NextStartBig => {
            // 현재 word 끝까지 진행 → 다음 word 시작까지.
            if idx >= flat.len() {
                return start;
            }
            let starting_word = class(kind, flat[idx].2);
            let mut i = idx + 1;
            while i < flat.len() && class(kind, flat[i].2) == starting_word && starting_word {
                i += 1;
            }
            while i < flat.len() && !class(kind, flat[i].2) {
                i += 1;
            }
            if i < flat.len() {
                let (r, c, _) = flat[i];
                return SelectionPoint {
                    col: c,
                    absolute_row: r,
                    ..start
                };
            }
            start
        }
        WordJump::PrevStart | WordJump::PrevStartBig => {
            if idx == 0 {
                return start;
            }
            // 한 칸 뒤로 후 word 의 시작점까지 뒤로.
            let mut i = idx.saturating_sub(1);
            // skip non-word backward
            while i > 0 && !class(kind, flat[i].2) {
                i -= 1;
            }
            // back to start of current word
            while i > 0 && class(kind, flat[i - 1].2) {
                i -= 1;
            }
            let (r, c, _) = flat[i];
            SelectionPoint {
                col: c,
                absolute_row: r,
                ..start
            }
        }
        WordJump::NextEnd | WordJump::NextEndBig => {
            if idx >= flat.len() {
                return start;
            }
            let mut i = idx;
            // 현재가 word 마지막 char 면 다음 word 의 끝으로.
            if class(kind, flat[i].2) && (i + 1 >= flat.len() || !class(kind, flat[i + 1].2)) {
                i += 1;
            }
            // skip non-word forward
            while i < flat.len() && !class(kind, flat[i].2) {
                i += 1;
            }
            // advance to end of word
            while i + 1 < flat.len() && class(kind, flat[i + 1].2) {
                i += 1;
            }
            if i < flat.len() {
                let (r, c, _) = flat[i];
                return SelectionPoint {
                    col: c,
                    absolute_row: r,
                    ..start
                };
            }
            // fallback
            idx = flat.len() - 1;
            let (r, c, _) = flat[idx];
            SelectionPoint {
                col: c,
                absolute_row: r,
                ..start
            }
        }
    }
}
