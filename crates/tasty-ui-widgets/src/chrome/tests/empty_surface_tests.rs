//! 빈 surface 본문의 배치: 사유 없음, 사유 한 덩어리 가운데, 줄 폭, 줄 수, 잘림.

use super::*;

fn theme() -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
}

const MD: &str = "The 'Markdown Viewer' plugin is disabled, so this surface can't be shown.";
const LONG: &str = "The 'Acme Corporation Internal Observability Dashboards and Trace Explorer (beta build)' plugin stopped responding, so this surface can't be shown.";
const UNBROKEN: &str = "The 'AcmeCorporationInternalObservabilityDashboardsTraceExplorer' plugin is disabled, so this surface can't be shown.";

struct Drawn {
    rect: egui::Rect,
    button: egui::Rect,
    lines: usize,
    cut: bool,
    reason: Option<egui::Rect>,
}

fn draw(w: f32, h: f32, reason: Option<&str>) -> Drawn {
    draw_at(1.0, w, h, reason)
}

/// 화면 배율 `pixels_per_point`에서 그린다.
fn draw_at(pixels_per_point: f32, w: f32, h: f32, reason: Option<&str>) -> Drawn {
    let theme = theme();
    let ctx = tasty_egui_theme::new_context();
    let mut out = None;
    for _ in 0..2 {
        let mut input = egui::RawInput::default();
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(pixels_per_point);
        ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let rect = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(w, h));
                    let o = empty_surface(
                        ui,
                        &theme,
                        rect,
                        &EmptySurfaceView {
                            focused: true,
                            button_label: "Surface Type",
                            reason,
                        },
                    );
                    out = Some(Drawn {
                        rect,
                        button: o.button.rect,
                        lines: o.reason_lines,
                        cut: o.reason_cut,
                        reason: o.reason_rect,
                    });
                })
            });
        })
        .textures_delta
        .clear();
    }
    out.expect("drawn")
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

/// 줄 수는 시안 `lineFit`과 같다: 220 높이 8줄, 100 높이 1줄, 64 높이 0줄.
#[test]
fn the_lines_that_fit_follow_the_design() {
    let th = theme();
    assert_eq!(empty_reason_line_fit(&th, 220.0, 1.0), 8);
    assert_eq!(empty_reason_line_fit(&th, 170.0, 1.0), 5);
    assert_eq!(empty_reason_line_fit(&th, 100.0, 1.0), 1);
    assert_eq!(empty_reason_line_fit(&th, 64.0, 1.0), 0);
    assert_eq!(empty_reason_line_fit(&th, 0.0, 1.0), 0);
}

/// 분수 배율에서는 egui 가 픽셀에 맞춰 그리는 줄 높이로 센다. 1.25 에서 18.2 줄은 18.4 로 그려져
/// 163 높이에 4줄, 145 높이에 3줄이 들어가고, 1.5 에서는 18 로 그려져 162 높이에 5줄이 들어간다.
#[test]
fn the_lines_that_fit_follow_the_drawn_line_height() {
    let th = theme();
    assert_eq!(empty_reason_line_fit(&th, 163.0, 1.25), 4);
    assert_eq!(empty_reason_line_fit(&th, 145.0, 1.25), 3);
    assert_eq!(empty_reason_line_fit(&th, 162.0, 1.5), 5);
}

/// 분수 배율에서도 보인 줄은 위아래 여백 16 안에 있고, 들어가는 줄을 버리지 않는다.
#[test]
fn fractional_scales_keep_the_padding_and_every_line_that_fits() {
    let th = theme();
    let pad = th.empty_surface_padding().value();
    let room =
        |h: f32| h - 2.0 * pad - th.button_height().value() - th.empty_surface_reason_gap().value();
    for (ppp, h, lines) in [
        (1.25, 163.0, 4),
        (1.5, 162.0, 5),
        (1.25, 145.0, 3),
        (1.5, 150.0, 4),
    ] {
        let d = draw_at(ppp, 180.0, h, Some(LONG));
        let text = d.reason.expect("reason shown");
        assert!(d.cut, "{ppp} {h}");
        assert_eq!(d.lines, lines, "{ppp} {h}");
        assert!(
            text.top() >= d.rect.top() + pad - 0.1,
            "{ppp} {h}: {text:?}"
        );
        assert!(
            d.button.bottom() <= d.rect.bottom() - pad + 0.1,
            "{ppp} {h}: {:?}",
            d.button
        );
        // 한 줄을 더하면 자리를 넘는다: 들어가는 줄을 버리지 않았다.
        let row = text.height() / d.lines as f32;
        assert!(text.height() + row > room(h) + 0.01, "{ppp} {h}: {text:?}");
    }
}

/// egui 는 여러 줄 글자 영역 높이를 GUI 좌표 단위로 한 번 더 반올림한다. 1.25 배율, 물리 159px 칸
/// (127.1875)에서 남은 55.1875 에 18.4 줄 세 개(영역 높이 55.1875)가 들어간다.
#[test]
fn the_lines_that_fit_follow_the_drawn_block_height() {
    let th = theme();
    let pad = th.empty_surface_padding().value();
    let h = 127.1875;
    let room = h - 2.0 * pad - th.button_height().value() - th.empty_surface_reason_gap().value();
    assert_eq!(empty_reason_line_fit(&th, h, 1.25), 3);
    let d = draw_at(1.25, 180.0, h, Some(LONG));
    let text = d.reason.expect("reason shown");
    assert!(d.cut, "{text:?}");
    assert_eq!(d.lines, 3, "{text:?}");
    assert!(text.height() <= room + 0.001, "{text:?}");
    assert!(text.top() >= d.rect.top() + pad - 0.1, "{text:?}");
    assert!(
        d.button.bottom() <= d.rect.bottom() - pad + 0.1,
        "{:?}",
        d.button
    );
    // 한 줄을 더하면 자리를 넘는다.
    let row = text.height() / d.lines as f32;
    assert!(text.height() + row > room + 0.01, "{text:?}");
}

/// 사유가 없으면 영역 없이 버튼 하나가 가운데에 있고 높이는 button-height 다.
#[test]
fn no_reason_is_the_button_alone_at_the_centre() {
    let d = draw(360.0, 220.0, None);
    assert!(d.reason.is_none());
    assert_eq!(d.lines, 0);
    assert!(close(d.button.height(), theme().button_height().value()));
    assert!(
        close(d.button.center().y, d.rect.center().y),
        "{:?}",
        d.button
    );
    assert!(
        close(d.button.center().x, d.rect.center().x),
        "{:?}",
        d.button
    );
}

/// 사유가 있으면 문장 → 12 → 버튼이 한 덩어리로 세로 가운데에 있고 줄 폭은 300 안이다.
#[test]
fn the_reason_and_the_button_centre_as_one_block() {
    let th = theme();
    let d = draw(360.0, 220.0, Some(MD));
    let text = d.reason.expect("reason shown");
    assert!(d.lines >= 1 && !d.cut);
    assert!(close(
        d.button.top() - text.bottom(),
        th.empty_surface_reason_gap().value()
    ));
    assert!(close(
        text.top() - d.rect.top(),
        d.rect.bottom() - d.button.bottom()
    ));
    assert!(text.width() <= th.empty_surface_reason_max_width().value() + 0.5);
    assert!(close(text.center().x, d.rect.center().x));
}

/// 좁은 분할에서는 줄 폭이 바탕에서 양쪽 16을 뺀 폭이다.
#[test]
fn a_narrow_split_takes_the_bed_less_the_padding() {
    let th = theme();
    let d = draw(180.0, 220.0, Some(MD));
    let text = d.reason.expect("reason shown");
    let pad = th.empty_surface_padding().value();
    assert!(text.width() <= 180.0 - 2.0 * pad + 0.5, "{text:?}");
    assert!(text.left() >= d.rect.left() + pad - 0.5);
}

/// 줄보다 긴 한 낱말만 낱말 안에서 끊는다. 긴 이름도 줄 폭을 넘지 않는다.
#[test]
fn a_word_longer_than_the_line_breaks_inside() {
    let th = theme();
    let d = draw(360.0, 400.0, Some(UNBROKEN));
    let text = d.reason.expect("reason shown");
    assert!(!d.cut);
    assert!(text.width() <= th.empty_surface_reason_max_width().value() + 0.5);
}

/// 다 들어가지 않으면 들어가는 줄 수만 보이고 잘린 것으로 표시된다. 여백 16은 지킨다.
#[test]
fn a_low_split_shows_the_lines_that_fit() {
    let th = theme();
    let d = draw(180.0, 170.0, Some(LONG));
    assert!(d.cut);
    assert_eq!(d.lines, empty_reason_line_fit(&th, 170.0, 1.0));
    let text = d.reason.expect("reason shown");
    let pad = th.empty_surface_padding().value();
    assert!(text.top() >= d.rect.top() + pad - 1.0, "{text:?}");
    assert!(
        d.button.bottom() <= d.rect.bottom() - pad + 1.0,
        "{:?}",
        d.button
    );
}

/// 한 줄도 들어가지 않으면 글자 없이 버튼만 가운데에 있다(문장은 버튼의 툴팁).
#[test]
fn too_short_leaves_the_button_alone() {
    let d = draw(360.0, 64.0, Some(MD));
    assert!(d.reason.is_none());
    assert_eq!(d.lines, 0);
    assert!(close(d.button.center().y, d.rect.center().y));
}

/// 100 높이에서는 한 줄이 보이고 …로 끝난다.
#[test]
fn a_short_surface_shows_one_line() {
    let d = draw(360.0, 100.0, Some(MD));
    assert_eq!(d.lines, 1);
    assert!(d.cut);
}
