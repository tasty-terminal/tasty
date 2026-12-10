//! 사이드바 위젯 사이 선(정본 `bay.jsx` 위젯 사이 선 규칙, tasty-page 6a46b01ddd): 첫 위젯이 아닌 위젯마다 위 끝에
//! 1px 전폭 선을 긋고, 워크스페이스 목록 위와 첫 위젯 앞·마지막 위젯 뒤에는 긋지 않는다.

use super::*;

const HEIGHT: f32 = 600.0;

/// 그린 위젯 사이 선의 y(위에서 아래 순). 바 전폭의 가로 선 가운데 `separator` 색·`border-width` 굵기인 것이다.
fn splits(output: &egui::FullOutput, theme: &Theme) -> Vec<f32> {
    fn walk(shape: &egui::Shape, stroke: egui::Stroke, ys: &mut Vec<f32>) {
        match shape {
            egui::Shape::LineSegment { points, stroke: s }
                if *s == stroke
                    && points[0].y == points[1].y
                    && points[0].x.min(points[1].x) <= 0.0
                    && points[0].x.max(points[1].x) >= WIDTH =>
            {
                ys.push(points[0].y);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, stroke, ys)),
            _ => {}
        }
    }
    let stroke = egui::Stroke::new(
        theme.border_width.value(),
        theme.separator.to_egui_premultiplied(),
    );
    let mut ys = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, stroke, &mut ys);
    }
    ys.sort_by(f32::total_cmp);
    ys
}

/// 위젯이 그린 첫 글자의 y. 머리 행은 워드마크다.
fn widget_text_y(drawn: &Drawn, kind: BayWidget) -> f32 {
    fn walk(shape: &egui::Shape, wanted: &str) -> Option<f32> {
        match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(wanted) => Some(text.pos.y),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, wanted)),
            _ => None,
        }
    }
    let wanted = match kind {
        BayWidget::Header => "tasty",
        BayWidget::Workspaces => "WORKSPACES",
        BayWidget::Notifications => "Notifications",
        BayWidget::Toolbar => "Tools",
    };
    drawn
        .output
        .shapes
        .iter()
        .find_map(|clipped| walk(&clipped.shape, wanted))
        .unwrap_or_else(|| panic!("{kind:?} drew no {wanted:?}"))
}

/// `widgets`를 그린 둘째 패스에서 선을 세고, 선마다 바로 아래 위젯과 그 앞 위젯 사이에 있는지 본다. `below`는 선이
/// 위 끝에 붙는 위젯(위에서 아래 순)이다.
fn assert_splits(widgets: &[BayWidget], below: &[BayWidget]) {
    let theme = theme(1.0);
    let ctx = context(&theme);
    let kb = tasty_settings::KeybindingSettings::default();
    let list = workspaces(2);
    let mut props = props(&theme, &kb, &list, &NO_UNREAD, None);
    props.widgets = widgets;
    drop(frame(&ctx, &props, HEIGHT, Vec::new()));
    let drawn = frame(&ctx, &props, HEIGHT, Vec::new());
    let ys = splits(&drawn.output, &theme);
    assert_eq!(ys.len(), below.len(), "{widgets:?}: splits at {ys:?}");
    for (y, kind) in ys.iter().zip(below) {
        let at = widgets
            .iter()
            .position(|w| w == kind)
            .expect("the widget is in the list");
        assert!(at > 0, "{widgets:?}: a split above the first widget");
        let below_y = widget_text_y(&drawn, *kind);
        let above_y = widget_text_y(&drawn, widgets[at - 1]);
        assert!(
            above_y < *y && *y < below_y,
            "{widgets:?}: the split at {y} is not between {:?} ({above_y}) and {kind:?} ({below_y})",
            widgets[at - 1]
        );
    }
}

/// 기본 배치(머리·워크스페이스·알림·도구 모음)는 알림 위와 도구 모음 위에만 선이 있다. 머리 행 아래(워크스페이스 위)에는
/// 없다.
#[test]
fn the_default_sidebar_splits_above_the_notifications_and_the_toolbar() {
    assert_splits(
        &crate::DEFAULT_STACK,
        &[BayWidget::Notifications, BayWidget::Toolbar],
    );
}

/// 첫 자리의 알림 요약은 위 선을 그리지 않는다.
#[test]
fn notifications_first_draw_no_split_above_them() {
    assert_splits(
        &[
            BayWidget::Notifications,
            BayWidget::Workspaces,
            BayWidget::Toolbar,
        ],
        &[BayWidget::Toolbar],
    );
}

/// 첫 자리가 아닌 머리 행은 위 선을 갖는다.
#[test]
fn a_header_second_gains_a_split_above_it() {
    assert_splits(
        &[
            BayWidget::Toolbar,
            BayWidget::Header,
            BayWidget::Workspaces,
            BayWidget::Notifications,
        ],
        &[BayWidget::Header, BayWidget::Notifications],
    );
}

/// 가운데의 워크스페이스 목록 위에는 선이 없고, 그 아래 위젯 위에는 있다.
#[test]
fn workspaces_in_the_middle_have_no_split_above_them() {
    assert_splits(
        &[
            BayWidget::Header,
            BayWidget::Toolbar,
            BayWidget::Workspaces,
            BayWidget::Notifications,
        ],
        &[BayWidget::Toolbar, BayWidget::Notifications],
    );
}

/// 위젯이 하나면 선이 없다.
#[test]
fn a_lone_widget_has_no_split() {
    for lone in [
        BayWidget::Toolbar,
        BayWidget::Notifications,
        BayWidget::Header,
    ] {
        assert_splits(&[lone], &[]);
    }
}
