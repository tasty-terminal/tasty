//! 상·하 바와 키로 연 알림 팝업의 자리: 그린 요약에서 `space-xs`, 창 안에 두기, 요약이 없을 때 작업 영역 왼쪽
//! 아래. 사각형은 그리는 패스 안에서 읽는다(요약 사각형은 그 패스의 `BarDrawResult`다).

use super::*;
use crate::catalog::components::chrome::sidebar::with_zoom;
use crate::catalog::components::primitives::painted::paint;

/// 팝업(높이 400 × 배율)이 480 창 안에서 자리를 지키는 배율. 1.2에서는 팝업이 창과 같은 높이라 창 안에 두기가
/// 팝업을 창 위 끝으로 옮긴다.
const FITTING_ZOOMS: [f32; 2] = [0.85, 1.0];

fn theme(zoom: f32) -> Theme {
    with_zoom(&crate::host_shell::latte_theme(), zoom)
}

fn drawn(th: &Theme, win: &NotifWindow) -> NotifRects {
    let mut seen = None;
    drop(paint(|ui| seen = Some(notif_window(ui, th, win))));
    seen.expect("drawn")
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn stage(mode: Mode) -> NotifWindow {
    stage_windows()
        .into_iter()
        .map(|(_, win)| win)
        .find(|win| win.mode == mode)
        .expect("stage window")
}

/// 상단바의 요약에서 연 팝업: 위 끝이 요약 아래 끝 + `space-xs`, 왼쪽이 요약 왼쪽이다. 팝업은 제 크기다.
#[test]
fn the_top_bar_popup_opens_below_the_summary() {
    for zoom in FITTING_ZOOMS {
        let th = theme(zoom);
        let rects = drawn(&th, &stage(Mode::Top));
        let summary = rects.summary.expect("the top bar shows the summary");
        let popup = rects.popup.expect("popup");
        let top_bar = rects.window.bay(BaySide::Top).expect("open");
        assert!(top_bar.contains_rect(summary), "{zoom}: {summary:?}");
        assert!(
            close(popup.top(), summary.bottom() + th.spacing_xs.value()),
            "{zoom}: {popup:?} {summary:?}"
        );
        assert!(close(popup.left(), summary.left()), "{zoom}");
        assert!(
            close(popup.width(), th.notifications_popup_width().value()),
            "{zoom}"
        );
        assert!(
            close(popup.height(), th.notifications_popup_height().value()),
            "{zoom}"
        );
    }
}

/// 하단바의 요약에서 연 팝업: 아래 끝이 요약 위 끝 − `space-xs`, 왼쪽이 요약 왼쪽이고 상태바 위에 놓인다.
#[test]
fn the_bottom_bar_popup_opens_above_the_summary_over_the_status_bar() {
    for zoom in FITTING_ZOOMS {
        let th = theme(zoom);
        let rects = drawn(&th, &stage(Mode::Bottom));
        let summary = rects.summary.expect("the bottom bar shows the summary");
        let popup = rects.popup.expect("popup");
        let bottom_bar = rects.window.bay(BaySide::Bottom).expect("open");
        assert!(bottom_bar.contains_rect(summary), "{zoom}: {summary:?}");
        assert!(
            close(popup.bottom(), summary.top() - th.spacing_xs.value()),
            "{zoom}: {popup:?} {summary:?}"
        );
        assert!(close(popup.left(), summary.left()), "{zoom}");
        assert!(popup.intersects(rects.window.status), "{zoom}");
    }
}

/// 상단바 끝의 요약(폭 680 창): 요약 아래에 놓은 팝업이 창을 넘어 왼쪽으로 옮겨지고, 오른쪽 끝이 창 오른쪽 끝이다.
/// 세로 자리는 그대로 요약 아래 + `space-xs`다.
#[test]
fn keep_in_room_puts_the_popup_right_edge_on_the_window() {
    let th = theme(1.0);
    let rects = drawn(&th, &keep_in_room_window());
    let summary = rects.summary.expect("the top bar shows the summary");
    let popup = rects.popup.expect("popup");
    assert!(popup.left() < summary.left(), "{popup:?} {summary:?}");
    assert!(
        close(popup.right(), rects.window.bounds.right()),
        "{popup:?} {:?}",
        rects.window.bounds
    );
    assert!(close(popup.top(), summary.bottom() + th.spacing_xs.value()));
    assert!(close(popup.width(), th.notifications_popup_width().value()));
}

/// 요약이 어느 바에도 보이지 않을 때(상단바가 접혔다) 키로 연 팝업: 왼쪽이 작업 영역 왼쪽 + `space-xs`, 아래 끝이
/// 상태바 위 끝 − `space-xs`다. 접힌 상단바나 요약을 꺼내 그리지 않는다.
#[test]
fn the_keys_popup_stands_inside_the_work_area_above_the_status_bar() {
    for zoom in FITTING_ZOOMS {
        let th = theme(zoom);
        let rects = drawn(&th, &keys_window());
        assert_eq!(rects.summary, None, "{zoom}");
        assert_eq!(rects.window.bay(BaySide::Top), None, "{zoom}");
        let popup = rects.popup.expect("popup");
        assert!(
            close(
                popup.left(),
                rects.window.work.left() + th.spacing_xs.value()
            ),
            "{zoom}: {popup:?} {:?}",
            rects.window.work
        );
        assert!(
            close(
                popup.bottom(),
                rects.window.status.top() - th.spacing_xs.value()
            ),
            "{zoom}: {popup:?} {:?}",
            rects.window.status
        );
    }
}

/// 팝업 그림자는 정본 `shadow-popover`이고 창 경계에서 잘린다: 그림자 도형의 클립은 팝업이 아니라 창(갤러리 클립과
/// 겹친 부분)이므로 팝업 밖으로 번진 그림자가 남는다. `shadow-modal` 그림자는 그리지 않는다.
#[test]
fn the_popup_shadow_is_the_popover_one_cut_at_the_window() {
    let th = theme(1.0);
    let popover = th.shadow_popover().to_egui();
    let modal = th.shadow_modal().to_egui();
    let ctx = tasty_egui_theme::new_context();
    let mut rects = None;
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 1200.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    rects = Some(notif_window(ui, &th, &stage(Mode::Top)));
                })
            });
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let rects = rects.expect("drawn");
    let popup = rects.popup.expect("popup");
    let blurred: Vec<(egui::Rect, f32)> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.blur_width > 0.0 => Some((c.clip_rect, r.blur_width)),
            _ => None,
        })
        .collect();
    assert!(
        blurred
            .iter()
            .all(|(_, blur)| *blur != f32::from(modal.blur) || modal.blur == popover.blur),
        "{blurred:?}"
    );
    let (clip, _) = blurred
        .iter()
        .find(|(_, blur)| *blur == f32::from(popover.blur))
        .copied()
        .expect("the popover shadow");
    assert!(clip.contains_rect(popup), "{clip:?} {popup:?}");
    let spread = (popup + popover.margin()).intersect(rects.window.bounds);
    assert!(clip.contains_rect(spread), "{clip:?} {spread:?}");
    assert!(spread.width() > popup.width(), "{spread:?} {popup:?}");
    assert!(rects.window.bounds.contains_rect(clip), "{clip:?}");
}
