use super::motion::rows_chars;
use super::*;
use tasty_terminal::Terminal;
fn handle_vi_key(
    vi: &mut ViCopyMode,
    t: &Terminal,
    key: &Key,
    mods: ModifiersState,
) -> ViKeyOutcome {
    t.with_content(|view| super::handle_vi_key(vi, &view, key, mods))
}

/// 셸 출력과 경합하지 않도록 PTY 없이 격자만 만들고 process_bytes로 입력한다.
fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new_detached(cols, rows)
}

fn key_char(c: char) -> Key {
    Key::Character(c.to_string().into())
}

#[test]
fn word_jump_rows_read_as_one_range_match_the_per_row_reads() {
    let mut t = term(20, 4);
    t.enable_disk_scrollback(u32::MAX - 931);
    t.set_scrollback_limit(10);
    for i in 0..200 {
        t.feed_bytes(format!("w{i:03} 가나 foo_bar-baz qux{i}\r\n").as_bytes());
    }
    t.with_content(|view| {
        let end = view.end_row();
        for from in [0, 5, end - 50, end - 20, end - 6] {
            let to = (from + 60).min(end - 1);
            let per_row: Vec<_> = (from..=to)
                .flat_map(|r| {
                    row_chars(&view, r)
                        .into_iter()
                        .map(move |(c, ch)| (r, c, ch))
                })
                .collect();
            assert!(!per_row.is_empty());
            assert_eq!(rows_chars(&view, from, to), per_row, "rows {from}..={to}");
        }
        assert!(rows_chars(&view, 9, 8).is_empty());
    });
}

#[test]
fn enter_then_exit_returns_to_normal() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    assert_eq!(vi.visual, ViCopyVisual::None);
    let out = handle_vi_key(
        &mut vi,
        &t,
        &Key::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    assert!(matches!(out, ViKeyOutcome::Exit));
}

#[test]
fn hjkl_move_cursor() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    let start = vi.cursor;
    // j moves down
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    assert_eq!(vi.cursor.absolute_row, start.absolute_row + 1);
    // l moves right
    handle_vi_key(&mut vi, &t, &key_char('l'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 1);
    // h moves left
    handle_vi_key(&mut vi, &t, &key_char('h'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 0);
    // k moves up
    handle_vi_key(&mut vi, &t, &key_char('k'), ModifiersState::empty());
    assert_eq!(vi.cursor.absolute_row, start.absolute_row);
}

#[test]
fn count_prefix_repeats_movement() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    let start = vi.cursor;
    handle_vi_key(&mut vi, &t, &key_char('5'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('l'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, start.col + 5);
    // count buf cleared after use
    assert!(vi.count_buf.is_empty());
}

#[test]
fn zero_alone_is_line_start_but_part_of_count() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.col = 10;
    // '0' alone: line start.
    handle_vi_key(&mut vi, &t, &key_char('0'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 0);
    // '1' then '0' then 'l' → 10 cols right.
    handle_vi_key(&mut vi, &t, &key_char('1'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('0'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('l'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 10);
}

#[test]
fn visual_char_then_escape_clears_visual_not_mode() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('v'), ModifiersState::empty());
    assert_eq!(vi.visual, ViCopyVisual::Char);
    let out = handle_vi_key(
        &mut vi,
        &t,
        &Key::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    assert!(matches!(out, ViKeyOutcome::Moved));
    assert_eq!(vi.visual, ViCopyVisual::None);
}

#[test]
fn yank_outcome_signals_copy() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('v'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('l'), ModifiersState::empty());
    let out = handle_vi_key(&mut vi, &t, &key_char('y'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::Yank));
}

#[test]
fn search_slash_opens_buffer_and_enter_commits() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('/'), ModifiersState::empty());
    assert!(vi.search.is_some());
    assert!(vi.search.as_ref().unwrap().buffer.is_some());
    handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('b'), ModifiersState::empty());
    let out = handle_vi_key(
        &mut vi,
        &t,
        &Key::Named(NamedKey::Enter),
        ModifiersState::empty(),
    );
    match out {
        ViKeyOutcome::SearchCommit {
            ref query,
            direction,
        } => {
            assert_eq!(query, "ab");
            assert_eq!(direction, SearchDir::Forward);
        }
        other => panic!("expected SearchCommit, got {other:?}"),
    }
    assert!(vi.search.as_ref().unwrap().buffer.is_none());
}

#[test]
fn gg_moves_to_top() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = 5;
    handle_vi_key(&mut vi, &t, &key_char('g'), ModifiersState::empty());
    assert_eq!(vi.cursor.absolute_row, 5, "first g should not move");
    assert_eq!(vi.pending_op, Some(PendingOp::G));
    handle_vi_key(&mut vi, &t, &key_char('g'), ModifiersState::empty());
    assert_eq!(vi.cursor.absolute_row, 0);
    assert_eq!(vi.cursor.col, 0);
    assert_eq!(vi.pending_op, None);
}

#[test]
fn single_g_then_other_cancels_pending() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = 5;
    handle_vi_key(&mut vi, &t, &key_char('g'), ModifiersState::empty());
    assert_eq!(vi.pending_op, Some(PendingOp::G));
    // j → pending 취소 + 정상 j 이동.
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    assert_eq!(vi.pending_op, None);
    assert_eq!(
        vi.cursor.absolute_row, 6,
        "j should still move after pending cancel"
    );
}

#[test]
fn g_then_escape_cancels_pending_then_exits() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('g'), ModifiersState::empty());
    assert_eq!(vi.pending_op, Some(PendingOp::G));
    let out = handle_vi_key(
        &mut vi,
        &t,
        &Key::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    // pending 취소 후 escape 정상 처리 (visual 없으므로 Exit).
    assert!(matches!(out, ViKeyOutcome::Exit));
    assert_eq!(vi.pending_op, None);
}

/// 터미널 첫 화면 행에 텍스트를 주입한다.
fn write_line(t: &mut Terminal, text: &str) {
    t.process_bytes(text.as_bytes());
}

#[test]
fn caret_jumps_to_first_non_whitespace() {
    let mut t = term(40, 10);
    write_line(&mut t, "   foo");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    // 첫 화면 행 = scrollback_len.
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 10;
    handle_vi_key(&mut vi, &t, &key_char('^'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 3, "should land on first non-whitespace");
}

#[test]
fn caret_on_empty_line_stays_at_zero() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 5;
    handle_vi_key(&mut vi, &t, &key_char('^'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 0);
}

#[test]
fn caret_on_all_whitespace_line_goes_to_zero() {
    let mut t = term(40, 10);
    write_line(&mut t, "      ");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 4;
    handle_vi_key(&mut vi, &t, &key_char('^'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, 0);
}

#[test]
fn big_w_jumps_over_punctuation() {
    let mut t = term(40, 10);
    write_line(&mut t, "foo.bar baz");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 0;
    handle_vi_key(&mut vi, &t, &key_char('W'), ModifiersState::empty());
    // BIG WORD treats `foo.bar` as one — next start = col 8 (`baz`).
    assert_eq!(vi.cursor.col, 8);
}

#[test]
fn big_e_jumps_to_big_word_end() {
    let mut t = term(40, 10);
    write_line(&mut t, "foo.bar baz");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 0;
    handle_vi_key(&mut vi, &t, &key_char('E'), ModifiersState::empty());
    // BIG word end of `foo.bar` is col 6 (last char `r`).
    assert_eq!(vi.cursor.col, 6);
}

#[test]
fn big_b_jumps_to_prev_big_word_start() {
    let mut t = term(40, 10);
    write_line(&mut t, "foo.bar baz");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 8;
    handle_vi_key(&mut vi, &t, &key_char('B'), ModifiersState::empty());
    // Previous BIG word start = col 0.
    assert_eq!(vi.cursor.col, 0);
}

#[test]
fn big_w_count_repeats() {
    let mut t = term(40, 10);
    write_line(&mut t, "a.b c.d e.f");
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    vi.cursor.absolute_row = t.scrollback_len();
    vi.cursor.col = 0;
    handle_vi_key(&mut vi, &t, &key_char('2'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('W'), ModifiersState::empty());
    // 2W from col 0 → `e.f` at col 8.
    assert_eq!(vi.cursor.col, 8);
}

#[test]
fn register_prefix_plus_sets_active_register() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    let out = handle_vi_key(&mut vi, &t, &key_char('"'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::Consumed));
    assert_eq!(vi.pending_op, Some(PendingOp::DoubleQuote));
    handle_vi_key(&mut vi, &t, &key_char('+'), ModifiersState::empty());
    assert_eq!(vi.active_register, Some('+'));
    assert_eq!(vi.pending_op, None);
}

#[test]
fn register_prefix_star_sets_active_register() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('"'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('*'), ModifiersState::empty());
    assert_eq!(vi.active_register, Some('*'));
}

#[test]
fn invalid_register_returns_invalid_register_outcome() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('"'), ModifiersState::empty());
    let out = handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::InvalidRegister));
    assert_eq!(vi.active_register, None);
    assert_eq!(vi.pending_op, None);
}

#[test]
fn record_then_replay_repeats_motion() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    // qa l j j j q → register a 에 4 키 저장.
    handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());
    let out = handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::MacroRecordToggle));
    handle_vi_key(&mut vi, &t, &key_char('l'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    let stop = handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());
    assert!(matches!(stop, ViKeyOutcome::MacroRecordToggle));
    assert!(vi.recording.is_none());
    assert_eq!(vi.registers.get(&'a').map(|v| v.len()), Some(4));

    let after_record = vi.cursor;
    // @a → replay: 다시 한번 (l, j×3) 실행.
    handle_vi_key(&mut vi, &t, &key_char('@'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    assert_eq!(vi.cursor.col, after_record.col + 1);
    assert_eq!(vi.cursor.absolute_row, after_record.absolute_row + 3);
}

#[test]
fn empty_macro_replay_signals_failure() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('@'), ModifiersState::empty());
    let out = handle_vi_key(&mut vi, &t, &key_char('z'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::MacroReplayFailed));
}

#[test]
fn recursive_macro_depth_capped() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    // register a 에 `@a` 만 들어가는 매크로 — 무한 재귀 시도.
    let mk_at = MacroKey::from_winit(&key_char('@'), ModifiersState::empty()).unwrap();
    let mk_a = MacroKey::from_winit(&key_char('a'), ModifiersState::empty()).unwrap();
    vi.registers.insert('a', vec![mk_at, mk_a]);
    handle_vi_key(&mut vi, &t, &key_char('@'), ModifiersState::empty());
    let _ = handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty()); // outcome 무관 — depth 가 다시 0 으로 돌아왔는지만 확인.
    assert_eq!(vi.replay_depth, 0, "depth should reset after replay");
}

#[test]
fn recording_esc_stops_recording_then_exits() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    assert!(vi.recording.is_some());
    let out = handle_vi_key(
        &mut vi,
        &t,
        &Key::Named(NamedKey::Escape),
        ModifiersState::empty(),
    );
    assert!(matches!(out, ViKeyOutcome::Exit));
    assert!(vi.recording.is_none());
    assert!(vi.registers.contains_key(&'a'));
}

#[test]
fn q_alone_then_non_register_exits() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());
    assert_eq!(vi.pending_op, Some(PendingOp::Q));
    // ASCII 비알파숫자 키 (`!`) → vim 비표준 호환 동작 = Exit.
    let out = handle_vi_key(&mut vi, &t, &key_char('!'), ModifiersState::empty());
    assert!(matches!(out, ViKeyOutcome::Exit));
    assert!(vi.recording.is_none());
}

#[test]
fn macro_replay_does_not_leak_count_buf() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    // qa 3 j q  → register a 에 `3` `j` 저장 (count prefix 가 buffer 에 들어감).
    handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('3'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('j'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('q'), ModifiersState::empty());

    // replay.
    handle_vi_key(&mut vi, &t, &key_char('@'), ModifiersState::empty());
    handle_vi_key(&mut vi, &t, &key_char('a'), ModifiersState::empty());
    assert!(
        vi.count_buf.is_empty(),
        "count_buf should be empty after replay; got {:?}",
        vi.count_buf
    );
}

#[test]
fn count_buf_overflow_capped() {
    let t = term(40, 10);
    let mut vi = t.with_content(|view| ViCopyMode::enter(0, &view));
    for _ in 0..15 {
        handle_vi_key(&mut vi, &t, &key_char('9'), ModifiersState::empty());
    }
    let count = vi.take_count();
    assert!(count <= 999_999, "count {count} exceeds cap");
}
