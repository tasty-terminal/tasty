//! 배치 순번(`TerminalReadView::relayout_seq`)이 오르는 처리와 그대로인 처리.
//! 각 처리의 증가 지점은 한 곳이라 시험 하나가 그 지점 하나를 맡는다.

use crate::Terminal;

const COLS: usize = 8;
const ROWS: usize = 3;

fn seq(terminal: &Terminal) -> u64 {
    terminal.with_content(|view| view.relayout_seq())
}

/// `setup`을 넣은 터미널에 `act`를 넣었을 때 배치 순번이 바뀌었는지.
fn moves(setup: &[u8], act: &[u8]) -> bool {
    let mut terminal = Terminal::new_detached(COLS, ROWS);
    terminal.feed_bytes(setup);
    let before = seq(&terminal);
    terminal.feed_bytes(act);
    seq(&terminal) != before
}

#[test]
fn line_moves_through_the_shared_scroll_change_count() {
    // apply_change의 ScrollRegionUp/Down: LF·IND·NEL은 아래 경계, RI는 위 경계, SU·SD·IL·DL.
    assert!(moves(b"a\r\nb\r\nc", b"\n"), "LF at the bottom row");
    assert!(moves(b"a\r\nb\r\nc", b"\x1bD"), "IND at the bottom row");
    assert!(moves(b"\x1b[H", b"\x1bM"), "RI at the top row");
    assert!(moves(b"", b"\x1b[S"), "SU");
    assert!(moves(b"", b"\x1b[T"), "SD");
    assert!(moves(b"\x1b[2;1H", b"\x1b[L"), "IL");
    assert!(moves(b"\x1b[2;1H", b"\x1b[M"), "DL");
    assert!(
        !moves(b"\x1b[1;2r\x1b[3;1H", b"\x1b[L"),
        "IL below the region edits nothing"
    );
}

#[test]
fn whole_screen_clears_count_and_partial_ones_do_not() {
    assert!(moves(b"abc", b"\x1b[2J"), "ED2");
    assert!(moves(b"abc", b"\x1bc"), "RIS on the primary screen");
    assert!(
        moves(b"abc\x1b[H", b"\x1b[J"),
        "ED0 from home clears the screen"
    );
    assert!(!moves(b"abc\x1b[3;1H", b"\x1b[J"), "ED0 from the last row");
    assert!(
        moves(b"abc\x1b[3;8H", b"\x1b[1J"),
        "ED1 through the last cell"
    );
    assert!(
        !moves(b"abc\x1b[1;3H", b"\x1b[1J"),
        "ED1 within the first row"
    );
    assert!(moves(b"abc", b"\x1b#8"), "DECALN");
}

#[test]
fn wrapping_scrolls_count_on_both_text_paths() {
    // 전체 화면 래핑 스크롤(SurfaceScroll)과 DECSTBM 안의 래핑 스크롤(RegionScroll)은 다른 갈래다.
    assert!(
        moves(b"\x1b[3;1H", b"123456789"),
        "wrap past the screen bottom"
    );
    assert!(
        moves(b"\x1b[1;2r\x1b[2;1H", b"123456789"),
        "wrap past the region bottom"
    );
    assert!(
        !moves(b"\x1b[1;2r\x1b[3;1H", b"123456789"),
        "wrap on the bottom row outside the region stays on that row"
    );
    assert!(!moves(b"", b"123456789"), "wrap without a scroll");
}

#[test]
fn character_shifts_count_once_they_edit() {
    assert!(moves(b"abc\x1b[1;1H", b"\x1b[@"), "ICH");
    assert!(moves(b"abc\x1b[1;1H\x1b[4h", b"x"), "IRM print");
    assert!(
        moves(b"abc\x1b[1;1Hx\x1b[4h", b"\x1b[2b"),
        "REP in insert mode"
    );
    assert!(
        !moves(b"x", b"\x1b[2b"),
        "REP without insert mode overwrites"
    );
    assert!(moves(b"abc\x1b[1;1H", b"\x1b[P"), "DCH");
    assert!(!moves(b"12345678", b"\x1b[@"), "ICH with no column left");
    assert!(!moves(b"12345678", b"\x1b[P"), "DCH with no column left");
}

#[test]
fn only_a_real_screen_switch_counts() {
    assert!(moves(b"\x1b[?47h", b"\x1b[?47l\x1b[?47h"), "47 round trip");
    assert!(
        moves(b"\x1b[?1049h", b"\x1b[?1049l\x1b[?47h"),
        "1049 out, 47 back in"
    );
    assert!(!moves(b"\x1b[?47h", b"\x1b[?47h"), "47 while already there");
    assert!(
        !moves(b"\x1b[?1047h", b"\x1b[?1047h"),
        "1047 while already there"
    );
    assert!(!moves(b"", b"\x1b[?1049l"), "1049l on the primary screen");
    assert!(
        !moves(b"\x1b[?1049hA", b"\x1b[3J"),
        "ED3 on the alternate screen"
    );
}

#[test]
fn a_size_change_counts_and_the_same_size_does_not() {
    let mut terminal = Terminal::new_detached(COLS, ROWS);
    let before = seq(&terminal);
    terminal.resize(COLS, ROWS);
    assert_eq!(seq(&terminal), before);
    terminal.resize(4, ROWS);
    terminal.resize(COLS, ROWS);
    assert_ne!(seq(&terminal), before);
}

#[test]
fn cell_edits_and_settings_leave_the_count() {
    for (name, act) in [
        ("text, cursor and SGR", &b"\x1b[31mhi\x1b[2;2Hyo"[..]),
        ("EL", b"\x1b[K"),
        ("ECH", b"\x1b[X"),
        ("DECSTBM", b"\x1b[1;2r"),
        ("tab", b"\t"),
        ("DECSC and DECRC", b"\x1b7\x1b[2;2H\x1b8"),
        ("DECSTR", b"\x1b[!p"),
        ("OSC title", b"\x1b]0;t\x07"),
        ("LF above the bottom row", b"\n"),
    ] {
        assert!(!moves(b"abc", act), "{name}");
    }
}

#[test]
fn a_redraw_that_reopens_and_leaves_keeps_the_newer_alternate_epoch() {
    let mut terminal = Terminal::new_detached(COLS, ROWS);
    terminal.feed_bytes(b"\x1b[?1049hA");
    let opened = terminal.content_cut().epoch;
    // 다시 연 대체 화면(B)을 나온 뒤에는 열려 있던 A로 되돌리지 않는다.
    terminal.feed_redraw(b"\x1b[?1049hX\x1b[?1049l");
    terminal.feed_bytes(b"\x1b[?47h");
    assert!(terminal.content_cut().alternate);
    assert_ne!(terminal.content_cut().epoch, opened);
}
