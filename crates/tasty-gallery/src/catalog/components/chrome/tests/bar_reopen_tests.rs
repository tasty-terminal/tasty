//! 다시 여는 탭의 자리: 탭은 작업 영역 변에 서서 바 위에 놓이지 않고, 한 모서리의 두 탭은 겹치지 않는다.

use super::*;
use crate::catalog::components::primitives::painted::paint;

fn theme() -> Theme {
    crate::host_shell::latte_theme()
}

fn drawn(f: &Frame) -> (egui::Rect, Vec<(BarReopenEdge, egui::Rect)>) {
    let th = theme();
    let mut seen = None;
    drop(paint(|ui| {
        seen = Some(frame(ui, &th, f, "gallery.bar_reopen.test"))
    }));
    seen.expect("drawn")
}

/// 정본 place 프레임마다 탭은 작업 영역 안에 서고(바 위에 놓이지 않는다), 서로 겹치지 않는다.
#[test]
fn place_tabs_stay_on_the_work_area_and_apart() {
    for f in &PLACE {
        let (work, tabs) = drawn(f);
        for (edge, tab) in &tabs {
            assert!(
                work.contains_rect(*tab),
                "{}: {edge:?} {tab:?} {work:?}",
                f.label
            );
        }
        for (i, (_, a)) in tabs.iter().enumerate() {
            for (_, b) in &tabs[i + 1..] {
                assert!(!a.intersects(*b), "{}: {a:?} {b:?}", f.label);
            }
        }
    }
}

/// 모서리를 가졌던 왼쪽 사이드바가 접히면 상단바가 모서리로 자라고, 탭은 작업 영역 위 끝을 따라 내려간다.
#[test]
fn a_sidebar_tab_moves_down_with_the_work_area_edge() {
    let th = theme();
    let (open_work, open_tabs) = drawn(&PLACE[1]);
    let (under_work, under_tabs) = drawn(&PLACE[4]);
    assert_eq!(under_work.top() - open_work.top(), th.band_height().value());
    let (_, open_tab) = open_tabs[0];
    let (_, under_tab) = under_tabs[0];
    assert!(under_tab.top() >= under_work.top());
    assert!(open_tab.top() > open_work.top());
}

/// `open`의 상·하 바는 `band_height()` 두께로 작업 영역을 그만큼 줄인다.
#[test]
fn open_top_and_bottom_bars_take_one_band_height() {
    let th = theme();
    let (bare, _) = drawn(&EDGES[2]);
    for f in &OPEN[2..] {
        let (work, tabs) = drawn(f);
        assert!(tabs.is_empty(), "frame {}", f.label);
        assert_eq!(
            bare.height() - work.height(),
            th.band_height().value(),
            "frame {}",
            f.label
        );
    }
}

/// 상태 바를 그리는 두 프레임: 하단바가 접힌 프레임만 첫 칸을 탭 끝과 `space-xs` 뒤로 민다(정본 `leadInset`).
#[test]
fn only_the_collapsed_bottom_bar_frame_moves_the_first_cell() {
    let th = theme();
    let status: Vec<&Frame> = PLACE.iter().filter(|f| f.status).collect();
    assert_eq!(status.len(), 2);
    let lead = tasty_ui_widgets::bar_reopen_status_lead(&th);
    for f in status {
        let collapsed = f.bars.bottom == Edge::Collapsed;
        let data = status_data(&th, collapsed);
        assert_eq!(
            data.lead_inset,
            collapsed.then_some(lead),
            "frame {}",
            f.label
        );
        let (work, tabs) = drawn(f);
        if collapsed {
            let (_, tab) = tabs[0];
            assert_eq!(
                tab.right() - work.left() + th.spacing_xs.value(),
                lead.value()
            );
        } else {
            assert!(tabs.is_empty(), "frame {}", f.label);
        }
    }
}
