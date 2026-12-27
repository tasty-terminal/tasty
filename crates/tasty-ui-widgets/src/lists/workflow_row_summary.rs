//! workflow 목록 행의 오른쪽 요약: 조치 필요 수, 대표 상태, job 집계.
//! 행이 좁으면 조각을 정해진 순서로 통째로 뺀다. 말줄임하지 않으며, 툴팁에는 폭과 무관하게 전체 문구가 있다.
//! 이름의 최소 폭은 [`crate::ListCtrl::text_min_width`]가 지키고, 이 위젯은 남은 폭만 본다.

use std::sync::Arc;

use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::theme::Theme;

/// 조치 필요 조각. `count`는 단어가 빠진 뒤에도 `! n`으로 남는다.
#[derive(Debug, Clone, Copy)]
pub struct WorkflowRowNeeds<'a> {
    pub count: usize,
    /// 수를 포함한 문구. 앞의 `!`는 위젯이 붙인다.
    pub text: &'a str,
}

/// 요약에 들어갈 문구와 색. 문구는 호출자가 번역해 넘긴다.
#[derive(Debug, Clone, Copy)]
pub struct WorkflowRowSummaryView<'a> {
    pub needs: Option<WorkflowRowNeeds<'a>>,
    pub rollup_glyph: &'a str,
    pub rollup_word: &'a str,
    pub rollup_fg: HexColor,
    /// `3/7 jobs`.
    pub count: &'a str,
    /// 집계 뒤에 바로 이어 붙는 꼬리(` · 1 not started · open`). 구분점을 포함하며 비어 있을 수 있다.
    pub tail: &'a str,
}

/// 빠질 수 있는 조각이 모두 빠진 단계.
const LAST_LEVEL: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Needs,
    Rollup,
    Count,
}

impl WorkflowRowSummaryView<'_> {
    /// `level` 단계에서 남는 조각과 문구. 화면의 왼쪽부터다. 1은 꼬리, 2는 집계, 3은 대표 상태의 단어, 4는
    /// 조치 필요의 단어까지 뺀다.
    fn parts(&self, level: usize) -> Vec<(Part, String)> {
        let mut parts = Vec::with_capacity(3);
        if let Some(needs) = self.needs {
            let text = if level < 4 {
                format!("! {}", needs.text)
            } else {
                format!("! {}", needs.count)
            };
            parts.push((Part::Needs, text));
        }
        let rollup = if level < 3 {
            format!("{} {}", self.rollup_glyph, self.rollup_word)
        } else {
            self.rollup_glyph.to_owned()
        };
        parts.push((Part::Rollup, rollup));
        if level < 2 {
            let tail = if level < 1 { self.tail } else { "" };
            parts.push((Part::Count, format!("{}{tail}", self.count)));
        }
        parts
    }

    /// 툴팁과 접근성 이름에 쓰는 전체 문구.
    fn full_text(&self) -> String {
        let needs = self
            .needs
            .map(|needs| format!("{} \u{b7} ", needs.text))
            .unwrap_or_default();
        format!(
            "{needs}{} \u{b7} {}{}",
            self.rollup_word, self.count, self.tail
        )
    }
}

fn layout_parts(
    ui: &egui::Ui,
    theme: &Theme,
    view: &WorkflowRowSummaryView<'_>,
    level: usize,
) -> Vec<Arc<egui::Galley>> {
    view.parts(level)
        .into_iter()
        .map(|(part, text)| {
            let (size, fg) = match part {
                Part::Needs => (
                    theme.font_size_caption,
                    theme.workflow_phase_awaiting_label(),
                ),
                Part::Rollup => (theme.font_size_caption, view.rollup_fg),
                Part::Count => (
                    theme.workflow_row_count_font_size(),
                    theme.workflow_row_count_fg(),
                ),
            };
            ui.painter()
                .layout_no_wrap(text, crate::label_font(size.value()), fg.to_egui())
        })
        .collect()
}

fn total_width(galleys: &[Arc<egui::Galley>], gap: f32) -> f32 {
    galleys.iter().map(|g| g.size().x).sum::<f32>() + gap * galleys.len().saturating_sub(1) as f32
}

/// `ListCtrl`의 trailing 칸에 요약을 그린다. 남은 폭에 들어가는 가장 온전한 단계를 고르고, 마지막 단계도
/// 들어가지 않으면 그대로 넘쳐 그린다. 클릭은 행이 받도록 호버만 감지한다.
pub fn draw_workflow_row_summary(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &WorkflowRowSummaryView<'_>,
) {
    let gap = theme.workflow_row_summary_gap().value();
    let available = ui.available_width();
    let mut level = 0;
    let mut galleys = layout_parts(ui, theme, view, level);
    while level < LAST_LEVEL && total_width(&galleys, gap) > available {
        level += 1;
        galleys = layout_parts(ui, theme, view, level);
    }

    let height = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(total_width(&galleys, gap), height),
        egui::Sense::hover(),
    );
    let mut x = rect.left();
    for galley in galleys {
        let size = galley.size();
        ui.painter().galley(
            egui::pos2(x, rect.center().y - size.y * 0.5),
            galley,
            egui::Color32::PLACEHOLDER,
        );
        x += size.x + gap;
    }
    let full = view.full_text();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, full.as_str()));
    response.on_hover_text(full);
}

#[cfg(test)]
#[path = "tests/workflow_row_summary_tests.rs"]
mod tests;
