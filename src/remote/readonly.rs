//! 서버는 attach 점유 중인 터미널의 표시용 사본을 주기적으로 갱신한다.
//! PTY를 가진 원본은 유지하고 GUI는 이 사본을 읽기 전용으로 그린다. 갱신 주기는 호출부 타이머가 정한다.

use crate::runtime::engine::engine_access::EngineMut;
use tasty_selection::TextSelection;
use tasty_terminal::{ContentCut, Terminal};

/// 사본에 마지막으로 적용한 원본의 기준. 건너뛰기와 사본 유지 판정이 함께 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReadonlySource {
    cut: ContentCut,
    /// 원본의 배치 순번(`TerminalReadView::relayout_seq`).
    relayout: u64,
    /// 점유 부여 순번. 새로 점유되면 원본이 그대로여도 바뀐다.
    granted_seq: u64,
}

impl ReadonlySource {
    fn read(view: &tasty_terminal::TerminalReadView<'_>, granted_seq: u64) -> Self {
        Self {
            cut: view.cut(),
            relayout: view.relayout_seq(),
            granted_seq,
        }
    }

    /// 같은 점유가 같은 화면을 보고 있고 그 사이 원본이 글자를 옮기거나 화면을 다시 시작하지 않았다.
    fn same_screen(self, now: Self) -> bool {
        self.granted_seq == now.granted_seq
            && self.cut.epoch == now.cut.epoch
            && self.cut.cols == now.cut.cols
            && self.cut.rows == now.cut.rows
            && self.cut.screen_start == now.cut.screen_start
            && self.relayout == now.relayout
    }
}

impl EngineMut<'_> {
    /// 점유 터미널의 화면을 사본에 적용하고 점유가 끝난 사본은 지운다.
    /// 같은 점유의 같은 화면이고 사본에 묶인 선택의 칸이 그대로면 기존 사본에 다시 그려 선택을 남긴다.
    /// 아니면 사본을 새로 만들어 이전 선택이 다른 글자를 가리키지 않게 한다.
    /// 원본 기준(cut·배치 순번·점유 순번)이 지난 적용과 같으면 직렬화와 재해석을 건너뛴다.
    /// 스트림 회차마다 불리므로 바뀐 것이 없을 때의 비용은 잠금 한 번과 비교 한 번이어야 한다.
    /// `selection`은 이 engine 창의 마우스 선택이다. 창이 없으면 None이다.
    /// 터미널 사본을 하나라도 갱신했으면 true다.
    pub(crate) fn refresh_readonly_views(&mut self, selection: Option<&TextSelection>) -> bool {
        let attached: Vec<(u32, u64)> = self
            .live
            .occupancy
            .locks_snapshot()
            .into_iter()
            .map(|(sid, lock)| (sid, lock.granted_seq))
            .collect();
        let held = |sid: &u32| attached.iter().any(|(id, _)| id == sid);

        self.runtime.readonly_views.retain(|sid, _| held(sid));
        self.runtime.readonly_sources.retain(|sid, _| held(sid));

        let mut any = false;
        for &(sid, granted_seq) in &attached {
            let Some(live) = self.runtime.terminals.get(sid) else {
                continue;
            };
            let previous = self.runtime.readonly_sources.get(&sid).copied();
            let observed = live.with_content(|view| ReadonlySource::read(&view, granted_seq));
            if self.runtime.readonly_views.contains_key(&sid) && previous == Some(observed) {
                continue;
            }
            let (snapshot, source) = live.with_content(|view| {
                (
                    view.snapshot_as_vt(),
                    ReadonlySource::read(&view, granted_seq),
                )
            });
            let kept = previous.is_some_and(|prev| prev.same_screen(source))
                && self
                    .runtime
                    .readonly_views
                    .get_mut(&sid)
                    .is_some_and(|mirror| {
                        redraw_keeping_selection(
                            mirror,
                            &snapshot,
                            selection.filter(|s| s.surface_id == sid),
                        )
                    });
            if !kept {
                let mut mirror = Terminal::new_detached(source.cut.cols, source.cut.rows);
                mirror.feed_bytes(&snapshot);
                self.runtime.readonly_views.insert(sid, mirror);
            }
            self.runtime.readonly_sources.insert(sid, source);
            any = true;
        }
        any
    }
}

/// 같은 화면의 snapshot을 사본에 다시 그린다. 사본에 묶인 선택이 덮는 칸이 바뀌었거나
/// 읽을 수 없으면 false를 돌려 호출자가 사본을 새로 만들게 한다.
fn redraw_keeping_selection(
    mirror: &mut Terminal,
    snapshot: &[u8],
    selection: Option<&TextSelection>,
) -> bool {
    let epoch = mirror.content_cut().epoch;
    let bound = selection.filter(|s| s.anchor.epoch == epoch && s.cursor.epoch == epoch);
    let before =
        bound.map(|s| mirror.with_content(|view| tasty_selection::selected_cells(&view, s)));
    mirror.feed_redraw(snapshot);
    match (bound, before) {
        (Some(s), Some(before)) => {
            before.is_some()
                && mirror.with_content(|view| tasty_selection::selected_cells(&view, s)) == before
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use crate::runtime::engine::engine_access::EngineMut;
    use crate::runtime::engine::engine_session::EngineSession;
    use tasty_selection::{SelectionMode, SelectionPoint, TextSelection};
    use tasty_terminal::Terminal;
    use tasty_type_geometry::length::PhysicalPx;
    use tasty_type_geometry::rect::PhysicalRect;

    const COLS: usize = 20;
    const ROWS: usize = 4;

    /// 점유된 원본 하나를 둔 세션. 원본은 PTY 없는 터미널이라 시험이 출력을 직접 넣는다.
    fn occupied() -> (EngineSession, u32) {
        let mut session = crate::state::tests::test_state().1;
        let sid = session
            .core_state
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        session
            .runtime
            .terminals
            .insert(sid, Terminal::new_detached(COLS, ROWS), None);
        session
            .borrow_mut()
            .live
            .occupancy
            .acquire(sid, 7)
            .expect("lock");
        (session, sid)
    }

    fn feed_source(e: &mut EngineMut<'_>, sid: u32, bytes: &[u8]) {
        e.runtime
            .terminals
            .get_mut(sid)
            .expect("terminal")
            .feed_bytes(bytes);
    }

    /// 사본 `row`행의 `0..len` 칸을 드래그 중인 선택. 사용자가 사본 위에서 끄는 선택과 같은 좌표다.
    fn select_row(copy: &Terminal, sid: u32, row: usize, len: usize) -> TextSelection {
        let cut = copy.content_cut();
        let point = |col| SelectionPoint {
            epoch: cut.epoch,
            col,
            absolute_row: cut.screen_start + row,
        };
        TextSelection {
            anchor: point(0),
            cursor: point(len - 1),
            mode: SelectionMode::Normal,
            surface_id: sid,
            dragging: true,
        }
    }

    /// 렌더러의 하이라이트와 드래그의 시작점 유지가 함께 보는 조건: 선택의 두 끝이 사본의 현재 epoch다.
    fn selection_is_current(copy: &Terminal, selection: &TextSelection) -> bool {
        let epoch = copy.content_cut().epoch;
        selection.anchor.epoch == epoch && selection.cursor.epoch == epoch
    }

    /// 추출 글자를 먼저 단정해 실패 로그에 실제로 복사될 글자가 남게 한다.
    fn assert_kept(copy: &Terminal, selection: &TextSelection, text: &str) {
        assert_eq!(
            tasty_selection::extract_selected_text(copy, selection),
            text
        );
        assert!(selection_is_current(copy, selection));
    }

    fn assert_rejected(copy: &Terminal, selection: &TextSelection) {
        assert_eq!(
            tasty_selection::extract_selected_text(copy, selection),
            "",
            "a stale selection must not copy the refreshed text"
        );
        assert!(!selection_is_current(copy, selection));
    }

    /// 원본에 `before`를 넣고 사본 `row`행 `len` 칸을 고른 뒤 `after`를 넣고 그 선택과 함께 갱신한다.
    fn select_then_refresh(
        before: &[u8],
        row: usize,
        len: usize,
        after: &[u8],
    ) -> (EngineSession, u32, TextSelection) {
        let (mut session, sid) = occupied();
        let selection = {
            let mut e = session.borrow_mut();
            feed_source(&mut e, sid, before);
            assert!(e.refresh_readonly_views(None));
            let selection = select_row(&e.runtime.readonly_views[&sid], sid, row, len);
            feed_source(&mut e, sid, after);
            assert!(e.refresh_readonly_views(Some(&selection)));
            selection
        };
        (session, sid, selection)
    }

    /// 사본 `row`행이 갱신된 글자 `text`인지. 선택을 남긴 갱신도 다른 행을 새 값으로 그려야 한다.
    fn assert_row(copy: &Terminal, row: usize, text: &str) {
        assert_eq!(
            copy.screen_row(row, false),
            text,
            "the kept copy must show the refreshed row"
        );
    }

    /// 선택한 1행 `len` 칸을 남긴 갱신 뒤 사본 `row`행이 `refreshed`이고 추출 글자가 `text`인지.
    fn kept(before: &[u8], len: usize, after: &[u8], (row, refreshed): (usize, &str), text: &str) {
        let (session, sid, selection) = select_then_refresh(before, 0, len, after);
        let copy = &session.runtime.readonly_views[&sid];
        assert_row(copy, row, refreshed);
        assert_kept(copy, &selection, text);
    }

    fn rejected_at(before: &[u8], row: usize, len: usize, after: &[u8]) {
        let (session, sid, selection) = select_then_refresh(before, row, len, after);
        assert_rejected(&session.runtime.readonly_views[&sid], &selection);
    }

    fn rejected(before: &[u8], len: usize, after: &[u8]) {
        rejected_at(before, 0, len, after);
    }

    #[test]
    fn copy_is_rebuilt_only_when_the_source_changes() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        assert!(
            e.refresh_readonly_views(None),
            "the first refresh builds the copy"
        );
        assert!(
            !e.refresh_readonly_views(None),
            "an unchanged source must not be serialized again"
        );
        feed_source(&mut e, sid, b"hello");
        assert!(
            e.refresh_readonly_views(None),
            "new output rebuilds the copy"
        );
        assert!(
            e.runtime.readonly_views[&sid]
                .screen_text(false)
                .contains("hello")
        );
        assert!(!e.refresh_readonly_views(None));
    }

    #[test]
    fn released_occupancy_drops_the_copy_and_its_source_mark() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        assert!(e.refresh_readonly_views(None));
        e.live.occupancy.release_all_for_client(7);
        assert!(!e.refresh_readonly_views(None));
        assert!(e.runtime.readonly_views.is_empty());
        assert!(e.runtime.readonly_sources.is_empty());
        e.live.occupancy.acquire(sid, 8).expect("lock");
        assert!(
            e.refresh_readonly_views(None),
            "a new holder gets a fresh copy even though the source did not change"
        );
    }

    // 유지: 같은 점유, 같은 화면, 선택한 칸이 그대로다.

    #[test]
    fn refreshing_another_row_keeps_the_selection() {
        kept(
            b"\x1b[?1049hKEEP_ME\x1b[3;1Htick=0",
            7,
            b"\x1b[3;6H1",
            (2, "tick=1"),
            "KEEP_ME",
        );
        kept(
            b"KEEP_ME\x1b[3;1Htick=0",
            7,
            b"\x1b[3;6H1",
            (2, "tick=1"),
            "KEEP_ME",
        );
    }

    #[test]
    fn changing_cells_beside_the_selection_on_its_row_keeps_it() {
        kept(b"KEEP_ME 1", 7, b"\x1b[1;9H2", (0, "KEEP_ME 2"), "KEEP_ME");
        kept(b"KEEP_ME\r\nabc", 7, b"\x1b[2;1H\x1b[K", (1, ""), "KEEP_ME");
    }

    #[test]
    fn rewriting_the_same_glyphs_into_the_selected_cells_keeps_the_selection() {
        // 줄 안의 소거 뒤 같은 칸에 같은 글자: 하이라이트와 복사가 가리키는 칸의 글자가 그대로다.
        kept(
            b"KEEP_ME\r\nx",
            7,
            b"\x1b[1;3H\x1b[K\x1b[1;3HEP_ME\x1b[2;1Hy",
            (1, "y"),
            "KEEP_ME",
        );
    }

    #[test]
    fn edits_without_a_screen_effect_keep_the_selection() {
        kept(
            b"KEEP_ME\r\nx\r\ny",
            7,
            b"\x1b[3;1H\x1b[Jw",
            (2, "w"),
            "KEEP_ME",
        );
        kept(
            b"\x1b[?1049hKEEP_ME",
            7,
            b"\x1b[3J\x1b[3;1Ht",
            (2, "t"),
            "KEEP_ME",
        );
        kept(
            b"\x1b[?47hKEEP_ME",
            7,
            b"\x1b[?47h\x1b[3;1Ht",
            (2, "t"),
            "KEEP_ME",
        );
        kept(
            b"KEEP_ME",
            7,
            b"\x1b[1;2r\t\x1b7\x1b[2;2H\x1b8\x1b[!p\x1b[3;1Ht",
            (2, "t"),
            "KEEP_ME",
        );
    }

    // 버림: 같은 글자를 다시 써도 원본이 글자를 옮겼거나 화면을 다시 시작했으면 버린다.

    #[test]
    fn scrolling_rejects_the_selection_even_over_equal_text() {
        rejected(b"AAA\r\nAAA\r\nAAA\r\nAAA", 3, b"\r\nAAA");
        rejected(b"\x1b[?1049hAAA\r\nAAA\r\nAAA\r\nAAA", 3, b"\r\nAAA");
    }

    #[test]
    fn scrolling_rejects_a_selection_now_over_the_next_line() {
        rejected(b"OLD\r\nNEW\r\nx\r\ny", 3, b"\r\nz");
    }

    #[test]
    fn a_wrapping_scroll_rejects_the_selection_even_over_equal_text() {
        let wrap = [b"x".repeat(COLS), b"y".to_vec()].concat();
        // DECSTBM 안의 래핑 스크롤: 영역이 0행이 아니라 원본 screen_start는 그대로다.
        rejected_at(b"top\r\nAAA\r\nAAA\x1b[2;4r\x1b[4;1H", 1, 3, &wrap);
        // 전체 화면 래핑 스크롤.
        rejected(b"\x1b[?1049hAAA\r\nAAA\r\nAAA\r\n", 3, &wrap);
    }

    #[test]
    fn clearing_the_whole_screen_rejects_the_selection_even_over_equal_text() {
        rejected(b"KEEP_ME", 7, b"\x1bcKEEP_ME");
        rejected(b"KEEP_ME", 7, b"\x1b[2J\x1b[HKEEP_ME");
        rejected(b"KEEP_ME", 7, b"\x1b[H\x1b[JKEEP_ME");
    }

    #[test]
    fn erasing_the_primary_scrollback_rejects_the_selection() {
        // 스크롤백 한 줄이 있는 일반 화면. ED3는 화면 글자를 그대로 두지만 스크롤백 epoch를 새로 낸다.
        rejected_at(b"x\r\nx\r\nx\r\nx\r\nKEEP_ME", 3, 7, b"\x1b[3J");
    }

    #[test]
    fn a_47_round_trip_rejects_the_selection() {
        rejected(b"\x1b[?47hKEEP_ME", 7, b"\x1b[?47l\x1b[?47h");
    }

    #[test]
    fn reentering_or_leaving_the_alternate_screen_rejects_the_selection() {
        rejected(b"\x1b[?1049hKEEP_ME", 7, b"\x1b[?1049l\x1b[?1049hKEEP_ME");
        let (session, sid, selection) =
            select_then_refresh(b"PRIMARY\x1b[?1049hKEEP_ME", 0, 7, b"\x1b[?1049l");
        let copy = &session.runtime.readonly_views[&sid];
        assert!(copy.screen_text(false).contains("PRIMARY"));
        assert!(
            !copy.content_cut().alternate,
            "the copy follows the source back to primary"
        );
        assert_rejected(copy, &selection);
    }

    #[test]
    fn overwriting_the_selected_text_rejects_the_selection() {
        rejected(b"\x1b[?1049hKEEP_ME", 7, b"\x1b[1;1HOTHER__");
        rejected(b"KEEP_ME", 7, b"\x1b[1;3H\x1b[K");
    }

    #[test]
    fn a_size_change_rejects_the_selection_even_after_a_round_trip() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME");
        assert!(e.refresh_readonly_views(None));
        let selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 7);
        let source = e.runtime.terminals.get_mut(sid).expect("terminal");
        source.resize(10, ROWS);
        source.resize(COLS, ROWS);
        feed_source(&mut e, sid, b"\x1b[HKEEP_ME");
        assert!(e.refresh_readonly_views(Some(&selection)));
        assert_rejected(&e.runtime.readonly_views[&sid], &selection);

        let selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 7);
        e.runtime
            .terminals
            .get_mut(sid)
            .expect("terminal")
            .resize(24, ROWS);
        feed_source(&mut e, sid, b"\x1b[HKEEP_ME");
        assert!(e.refresh_readonly_views(Some(&selection)));
        assert_rejected(&e.runtime.readonly_views[&sid], &selection);
    }

    /// 스트림 배치 순서대로 점유를 넘긴다: 끊김 표시 → 다른 client의 점유 → 끊긴 client 정리 → 갱신 한 번.
    fn hand_over(e: &mut EngineMut<'_>, sid: u32, output: &[u8], selection: &TextSelection) {
        e.live.occupancy.mark_clients_disconnected(&[7]);
        e.live
            .occupancy
            .acquire(sid, 8)
            .expect("evicts the dead holder");
        e.live.occupancy.release_all_for_client(7);
        feed_source(e, sid, output);
        assert!(e.refresh_readonly_views(Some(selection)));
    }

    #[test]
    fn a_holder_handover_in_one_batch_rejects_the_selection() {
        for output in [&b""[..], b"\x1b[3;1Ht"] {
            let (mut session, sid) = occupied();
            let mut e = session.borrow_mut();
            feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME");
            assert!(e.refresh_readonly_views(None));
            let selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 7);
            hand_over(&mut e, sid, output, &selection);
            assert_rejected(&e.runtime.readonly_views[&sid], &selection);
        }
    }

    #[test]
    fn the_same_client_reacquiring_without_a_refresh_between_rejects_the_selection() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME");
        assert!(e.refresh_readonly_views(None));
        let selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 7);
        e.live.occupancy.release_all_for_client(7);
        e.live.occupancy.acquire(sid, 7).expect("lock");
        assert!(e.refresh_readonly_views(Some(&selection)));
        assert_rejected(&e.runtime.readonly_views[&sid], &selection);
    }

    #[test]
    fn a_replaced_source_terminal_rejects_the_selection() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"KEEP_ME");
        assert!(e.refresh_readonly_views(None));
        let selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 7);
        // 같은 글자를 가진 새 원본(respawn과 같은 교체). 배치 순번은 0부터 같게 센다.
        let mut fresh = Terminal::new_detached(COLS, ROWS);
        fresh.feed_bytes(b"KEEP_ME");
        e.runtime.terminals.insert(sid, fresh, None);
        assert!(e.refresh_readonly_views(Some(&selection)));
        assert_rejected(&e.runtime.readonly_views[&sid], &selection);
    }

    /// 창의 마우스 이동과 같은 경로: 사본의 현재 화면에서 포인터 칸을 구해 드래그 선택을 옮긴다.
    fn drag_to_col(copy: &Terminal, selection: &mut TextSelection, col: usize) {
        let (cell_w, cell_h) = (10.0, 20.0);
        let rect = PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(cell_w * COLS as f32),
            height: PhysicalPx(cell_h * ROWS as f32),
        };
        let point = copy.with_content(|view| {
            tasty_selection::pixel_to_grid(
                cell_w * col as f32 + 5.0,
                10.0,
                &rect,
                cell_w,
                cell_h,
                view.viewport(),
            )
        });
        selection.drag_to(point);
    }

    #[test]
    fn a_drag_across_a_kept_refresh_keeps_its_start_and_restarts_after_a_rejected_one() {
        let (mut session, sid) = occupied();
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME\x1b[3;1Htick=0");
        assert!(e.refresh_readonly_views(None));
        let mut selection = select_row(&e.runtime.readonly_views[&sid], sid, 0, 1);
        drag_to_col(&e.runtime.readonly_views[&sid], &mut selection, 3);

        feed_source(&mut e, sid, b"\x1b[3;6H1");
        assert!(e.refresh_readonly_views(Some(&selection)));
        let copy = &e.runtime.readonly_views[&sid];
        assert_row(copy, 2, "tick=1");
        drag_to_col(copy, &mut selection, 6);
        assert_eq!((selection.anchor.col, selection.cursor.col), (0, 6));
        assert_kept(copy, &selection, "KEEP_ME");

        feed_source(&mut e, sid, b"\x1b[4;1H\n");
        assert!(e.refresh_readonly_views(Some(&selection)));
        let copy = &e.runtime.readonly_views[&sid];
        drag_to_col(copy, &mut selection, 3);
        assert_eq!(
            (selection.anchor.col, selection.cursor.col),
            (3, 3),
            "a rejected screen restarts the drag at the pointer"
        );
        assert_eq!(selection.anchor.epoch, copy.content_cut().epoch);
    }
}
