//! 서버는 attach 점유 중인 터미널의 표시용 사본을 주기적으로 갱신한다.
//! PTY를 가진 원본은 유지하고 GUI는 이 사본을 읽기 전용으로 그린다. 갱신 주기는 호출부 타이머가 정한다.

use crate::runtime::engine_access::EngineMut;
use tasty_terminal::Terminal;

impl EngineMut<'_> {
    /// 점유 터미널의 화면을 사본에 적용하고 점유가 끝난 사본은 지운다.
    /// snapshot의 clear·home으로 이전 화면을 덮는다. 원본 화면의 epoch나 크기가 바뀌면 사본을 다시 만든다.
    /// 원본의 내용 기준점(ContentCut)이 사본을 만들 때와 같으면 직렬화와 재해석을 건너뛴다.
    /// 스트림 회차마다 불리므로 바뀐 것이 없을 때의 비용은 잠금 한 번과 비교 한 번이어야 한다.
    /// 터미널 사본을 하나라도 갱신했으면 true다.
    pub(crate) fn refresh_readonly_views(&mut self) -> bool {
        let attached: Vec<u32> = self
            .live
            .occupancy
            .locks_snapshot()
            .into_iter()
            .map(|(sid, _)| sid)
            .collect();

        self.runtime
            .readonly_views
            .retain(|sid, _| attached.contains(sid));
        self.runtime
            .readonly_sources
            .retain(|sid, _| attached.contains(sid));

        let mut any = false;
        for sid in attached {
            let Some(live) = self.runtime.terminals.get(sid) else {
                continue;
            };
            let current = live.with_content(|view| view.cut());
            if self.runtime.readonly_views.contains_key(&sid)
                && self.runtime.readonly_sources.get(&sid) == Some(&current)
            {
                continue;
            }
            let (snapshot, cut) = live.with_content(|view| (view.snapshot_as_vt(), view.cut()));
            // 원본 화면의 epoch와 크기가 지난 적용과 같으면 같은 화면을 다시 그리는 것이라 사본의 선택을 둔다.
            // 원본이 화면을 바꿨거나 다시 초기화했으면 사본을 새로 만들어 이전 선택이 새 내용에 붙지 않게 한다.
            let same_screen = self.runtime.readonly_sources.get(&sid).is_some_and(|prev| {
                prev.epoch == cut.epoch && prev.cols == cut.cols && prev.rows == cut.rows
            });
            match self.runtime.readonly_views.get_mut(&sid) {
                Some(mirror) if same_screen => {
                    mirror.feed_redraw(&snapshot);
                }
                _ => {
                    let mut mirror = Terminal::new_detached(cut.cols, cut.rows);
                    mirror.feed_bytes(&snapshot);
                    self.runtime.readonly_views.insert(sid, mirror);
                }
            }
            self.runtime.readonly_sources.insert(sid, cut);
            any = true;
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use tasty_selection::{SelectionMode, SelectionPoint, TextSelection};
    use tasty_terminal::Terminal;

    /// 점유된 원본 하나를 둔 세션. 원본은 PTY 없는 터미널이라 시험이 출력을 직접 넣는다.
    fn occupied(cols: usize, rows: usize) -> (crate::runtime::engine_session::EngineSession, u32) {
        let mut session = crate::state::tests::test_state().1;
        let sid = session
            .core_state
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        session
            .runtime
            .terminals
            .insert(sid, Terminal::new_detached(cols, rows), None);
        session
            .borrow_mut()
            .live
            .occupancy
            .acquire(sid, 7)
            .expect("lock");
        (session, sid)
    }

    fn feed_source(e: &mut crate::runtime::engine_access::EngineMut<'_>, sid: u32, bytes: &[u8]) {
        e.runtime
            .terminals
            .get_mut(sid)
            .expect("terminal")
            .feed_bytes(bytes);
    }

    /// 사본의 맨 윗줄 `0..len` 칸을 고른다. 사용자가 사본 위에서 끄는 선택과 같은 좌표다.
    fn select_top_row(copy: &Terminal, len: usize) -> TextSelection {
        let cut = copy.content_cut();
        let point = |col| SelectionPoint {
            epoch: cut.epoch,
            col,
            absolute_row: cut.screen_start,
        };
        TextSelection {
            anchor: point(0),
            cursor: point(len - 1),
            mode: SelectionMode::Normal,
            surface_id: 0,
            dragging: false,
        }
    }

    /// 렌더러의 하이라이트와 드래그의 시작점 유지가 함께 보는 조건: 선택의 두 끝이 사본의 현재 epoch다.
    fn selection_is_current(copy: &Terminal, selection: &TextSelection) -> bool {
        let epoch = copy.content_cut().epoch;
        selection.anchor.epoch == epoch && selection.cursor.epoch == epoch
    }

    #[test]
    fn copy_is_rebuilt_only_when_the_source_changes() {
        let mut session = crate::state::tests::test_state().1;
        let sid = session
            .core_state
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        session
            .runtime
            .terminals
            .insert(sid, Terminal::new_detached(40, 5), None);
        let mut e = session.borrow_mut();
        e.live.occupancy.acquire(sid, 7).expect("lock");

        assert!(
            e.refresh_readonly_views(),
            "the first refresh builds the copy"
        );
        assert!(
            !e.refresh_readonly_views(),
            "an unchanged source must not be serialized again"
        );

        e.runtime
            .terminals
            .get_mut(sid)
            .expect("terminal")
            .feed_bytes(b"hello");
        assert!(e.refresh_readonly_views(), "new output rebuilds the copy");
        assert!(
            e.runtime.readonly_views[&sid]
                .screen_text(false)
                .contains("hello")
        );
        assert!(!e.refresh_readonly_views());
    }

    #[test]
    fn released_occupancy_drops_the_copy_and_its_source_mark() {
        let mut session = crate::state::tests::test_state().1;
        let sid = session
            .core_state
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        session
            .runtime
            .terminals
            .insert(sid, Terminal::new_detached(40, 5), None);
        let mut e = session.borrow_mut();
        e.live.occupancy.acquire(sid, 7).expect("lock");
        assert!(e.refresh_readonly_views());

        e.live.occupancy.release_all_for_client(7);
        assert!(!e.refresh_readonly_views());
        assert!(e.runtime.readonly_views.is_empty());
        assert!(e.runtime.readonly_sources.is_empty());

        e.live.occupancy.acquire(sid, 8).expect("lock");
        assert!(
            e.refresh_readonly_views(),
            "a new holder gets a fresh copy even though the source did not change"
        );
    }

    #[test]
    fn alternate_refresh_keeps_a_selection_whose_text_did_not_change() {
        let (mut session, sid) = occupied(20, 4);
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME\x1b[3;1Htick=0");
        assert!(e.refresh_readonly_views());
        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());
        assert_eq!(
            tasty_selection::extract_selected_text(&e.runtime.readonly_views[&sid], &selection),
            "KEEP_ME"
        );

        feed_source(&mut e, sid, b"\x1b[3;6H1");
        assert!(e.refresh_readonly_views(), "the other row changed");
        let copy = &e.runtime.readonly_views[&sid];
        assert!(copy.screen_text(false).contains("tick=1"));
        assert!(
            selection_is_current(copy, &selection),
            "a redraw of the same screen must keep the selection drawn and the drag anchor"
        );
        assert_eq!(
            tasty_selection::extract_selected_text(copy, &selection),
            "KEEP_ME"
        );
    }

    #[test]
    fn primary_refresh_keeps_a_selection_whose_text_did_not_change() {
        let (mut session, sid) = occupied(20, 4);
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"KEEP_ME\x1b[3;1Htick=0");
        assert!(e.refresh_readonly_views());
        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());

        feed_source(&mut e, sid, b"\x1b[3;6H1");
        assert!(e.refresh_readonly_views());
        let copy = &e.runtime.readonly_views[&sid];
        assert!(copy.screen_text(false).contains("tick=1"));
        assert!(selection_is_current(copy, &selection));
        assert_eq!(
            tasty_selection::extract_selected_text(copy, &selection),
            "KEEP_ME"
        );
    }

    #[test]
    fn reentered_alternate_screen_rejects_the_previous_selection() {
        let (mut session, sid) = occupied(20, 4);
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME\x1b[3;1Htick=0");
        assert!(e.refresh_readonly_views());
        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());

        // 두 갱신 사이에 원본이 대체 화면을 나왔다 다시 연다. 크기와 모드는 같다.
        feed_source(
            &mut e,
            sid,
            b"\x1b[?1049l\x1b[?1049hNEW_TEXT\x1b[3;1Htick=1",
        );
        assert!(e.refresh_readonly_views());
        let copy = &e.runtime.readonly_views[&sid];
        assert!(copy.screen_text(false).contains("NEW_TEXT"));
        assert!(!selection_is_current(copy, &selection));
        assert!(tasty_selection::extract_selected_text(copy, &selection).is_empty());
    }

    #[test]
    fn leaving_alternate_screen_rejects_the_previous_selection() {
        let (mut session, sid) = occupied(20, 4);
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"PRIMARY\x1b[?1049hKEEP_ME");
        assert!(e.refresh_readonly_views());
        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());

        feed_source(&mut e, sid, b"\x1b[?1049l");
        assert!(e.refresh_readonly_views());
        let copy = &e.runtime.readonly_views[&sid];
        assert!(
            !copy.content_cut().alternate,
            "the copy follows the source back to primary"
        );
        assert!(copy.screen_text(false).contains("PRIMARY"));
        assert!(!selection_is_current(copy, &selection));
        assert!(tasty_selection::extract_selected_text(copy, &selection).is_empty());
    }

    #[test]
    fn resize_and_new_holder_reject_the_previous_selection() {
        let (mut session, sid) = occupied(20, 4);
        let mut e = session.borrow_mut();
        feed_source(&mut e, sid, b"\x1b[?1049hKEEP_ME");
        assert!(e.refresh_readonly_views());
        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());

        e.runtime
            .terminals
            .get_mut(sid)
            .expect("terminal")
            .resize(24, 4);
        feed_source(&mut e, sid, b"\x1b[HKEEP_ME");
        assert!(e.refresh_readonly_views());
        assert!(!selection_is_current(
            &e.runtime.readonly_views[&sid],
            &selection
        ));

        let selection = select_top_row(&e.runtime.readonly_views[&sid], "KEEP_ME".len());
        e.live.occupancy.release_all_for_client(7);
        assert!(!e.refresh_readonly_views());
        e.live.occupancy.acquire(sid, 8).expect("lock");
        assert!(e.refresh_readonly_views());
        assert!(!selection_is_current(
            &e.runtime.readonly_views[&sid],
            &selection
        ));
    }
}
