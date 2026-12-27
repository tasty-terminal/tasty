//! workflow 목록 행 요약이 좁은 폭에서 조각을 빼는 순서.

use super::*;
use crate::{ListCtrl, ListCtrlItem};

fn view(theme: &Theme) -> WorkflowRowSummaryView<'static> {
    WorkflowRowSummaryView {
        needs: Some(WorkflowRowNeeds {
            count: 2,
            text: "2 need input",
        }),
        rollup_glyph: "\u{25D1}",
        rollup_word: "Running",
        rollup_fg: theme.workflow_status_running_label(),
        count: "3/7 jobs",
        tail: " \u{b7} 1 not started \u{b7} open",
    }
}

/// 이름이 긴 행 하나를 `width` 폭에 그리고, 이름이 받은 폭과 요약 조각의 문구를 읽는다.
fn drawn(width: f32, view: &WorkflowRowSummaryView<'_>, theme: &Theme) -> (f32, Vec<String>) {
    const NAME: &str =
        "a-workflow-name-long-enough-to-fill-any-row-it-is-put-in-and-then-some-more";
    let trailing = |ui: &mut egui::Ui, th: &Theme| draw_workflow_row_summary(ui, th, view);
    let items = [ListCtrlItem::new(NAME).trailing(&trailing)];
    let ctx = tasty_egui_theme::new_context();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 200.0),
        )),
        ..Default::default()
    };
    let mut output = ctx.run_pass(raw, |ctx| {
        ctx.root_ui(|ui| {
            ListCtrl::new()
                .width(width)
                .text_min_width(theme.workflow_row_name_min_width())
                .show(ui, theme, &items, None);
        });
    });
    output.textures_delta.clear();
    let mut name_width = None;
    let mut parts = Vec::new();
    for clipped in &output.shapes {
        if let egui::Shape::Text(text) = &clipped.shape {
            if text.galley.job.text == NAME {
                name_width = Some(text.galley.job.wrap.max_width);
            } else {
                parts.push(text.galley.job.text.clone());
            }
        }
    }
    (name_width.expect("the name is drawn"), parts)
}

#[test]
fn parts_drop_whole_and_in_order() {
    let theme = tasty_themes::mocha_fallback();
    let view = view(&theme);
    let texts = |level| -> Vec<String> { view.parts(level).into_iter().map(|p| p.1).collect() };
    assert_eq!(
        texts(0),
        [
            "! 2 need input",
            "\u{25D1} Running",
            "3/7 jobs \u{b7} 1 not started \u{b7} open"
        ]
    );
    assert_eq!(texts(1), ["! 2 need input", "\u{25D1} Running", "3/7 jobs"]);
    assert_eq!(texts(2), ["! 2 need input", "\u{25D1} Running"]);
    assert_eq!(texts(3), ["! 2 need input", "\u{25D1}"]);
    assert_eq!(texts(LAST_LEVEL), ["! 2", "\u{25D1}"]);
    assert_eq!(
        view.full_text(),
        "2 need input \u{b7} Running \u{b7} 3/7 jobs \u{b7} 1 not started \u{b7} open"
    );
}

/// 폭을 줄이는 동안 조각은 정해진 다섯 모양으로만 바뀌고, 이름은 마지막 단계가 들어가는 한 120 이상이다.
#[test]
fn the_name_keeps_its_floor_while_parts_drop() {
    let theme = tasty_themes::mocha_fallback();
    let view = view(&theme);
    let floor = theme.workflow_row_name_min_width().value();
    let shapes: Vec<Vec<String>> = (0..=LAST_LEVEL)
        .map(|level| view.parts(level).into_iter().map(|p| p.1).collect())
        .collect();
    let mut level = 0;
    let mut reached = vec![0];
    for width in (240..=800).rev().step_by(4) {
        let (name, parts) = drawn(width as f32, &view, &theme);
        let now = shapes
            .iter()
            .position(|shape| *shape == parts)
            .unwrap_or_else(|| panic!("{width}: unexpected parts {parts:?}"));
        assert!(now >= level, "{width}: a dropped part came back");
        if now != level {
            reached.push(now);
        }
        level = now;
        assert!(name >= floor - 0.01, "{width}: the name got {name}");
    }
    assert_eq!(reached, [0, 1, 2, 3, 4]);
    // 남는 조각과 이름의 최소 폭이 함께 들어가지 않을 때만 이름이 더 줄어든다.
    let (name, parts) = drawn(160.0, &view, &theme);
    assert_eq!(parts, shapes[LAST_LEVEL]);
    assert!(name < floor);
}

/// 짧은 요약은 긴 요약이 조각을 뺀 폭에서도 온전하다.
#[test]
fn each_row_measures_its_own_summary() {
    let theme = tasty_themes::mocha_fallback();
    let long = view(&theme);
    let short = WorkflowRowSummaryView {
        needs: None,
        tail: " \u{b7} open",
        ..long
    };
    let (_, long_parts) = drawn(400.0, &long, &theme);
    let (_, short_parts) = drawn(400.0, &short, &theme);
    assert!(!long_parts.iter().any(|p| p.contains("open")));
    assert_eq!(short_parts, ["\u{25D1} Running", "3/7 jobs \u{b7} open"]);
}
