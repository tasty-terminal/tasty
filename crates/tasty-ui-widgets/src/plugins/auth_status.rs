//! 플러그인 설치·업데이트·제거가 어디까지 왔고 어떻게 끝났는지 알리는 표시. OS 인증 창은 OS가 띄우고 여기서는
//! 그 창을 기다리는 동안과 그 뒤의 결과만 그린다. 플러그인 창과 첫 실행 마법사가 함께 쓴다.

use egui::{Color32, Galley, Sense, vec2};
use std::sync::Arc;
use tasty_type_appearance::theme::Theme;

use crate::{ControlSize, Spinner};

/// 상태 줄의 글리프와 글자색.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Success,
    Danger,
    Warning,
    Info,
}

impl StatusTone {
    fn look(self, theme: &Theme) -> (tasty_icons::Icon, Color32) {
        match self {
            Self::Success => (tasty_icons::CHECK, theme.accent_success_raised().to_egui()),
            Self::Danger => (
                tasty_icons::ALERT_CIRCLE,
                theme.accent_danger_raised().to_egui(),
            ),
            Self::Warning => (
                tasty_icons::ALERT_TRIANGLE,
                theme.accent_warning_raised().to_egui(),
            ),
            Self::Info => (tasty_icons::INFO, theme.text_secondary().to_egui()),
        }
    }
}

/// 작업의 지금 단계나 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStatus<'a> {
    /// 받기나 확인처럼 버튼 자리에 놓이는 짧은 진행 표시.
    Progress(&'a str),
    /// OS 인증 창의 답을 기다린다. `note`는 다음 줄이다.
    Waiting { text: &'a str, note: &'a str },
    /// 인증 뒤의 파일 작업.
    Working(&'a str),
    /// 끝난 결과 한 줄.
    Line { tone: StatusTone, text: &'a str },
}

/// 상태의 글과 놓일 자리. 높이를 먼저 알아야 하는 바와 고정 띠가 그리기 전에 잰다.
struct Plan {
    text: Arc<Galley>,
    note: Option<Arc<Galley>>,
    glyph: f32,
    gap: f32,
    height: f32,
}

fn plan(ui: &egui::Ui, theme: &Theme, status: &PluginStatus<'_>, small: bool, width: f32) -> Plan {
    let caption = theme.font_size_caption.value();
    let size = if small {
        caption
    } else {
        theme.font_size_body.value()
    };
    let glyph = theme.icon_glyph_size_sm.value();
    let (text, size, color, gap) = match *status {
        PluginStatus::Progress(text) => (
            text,
            caption,
            theme.text_muted().to_egui(),
            theme.spacing_xs,
        ),
        PluginStatus::Waiting { text, .. } | PluginStatus::Working(text) => (
            text,
            size,
            theme.text_secondary().to_egui(),
            theme.spacing_sm,
        ),
        PluginStatus::Line { tone, text } => (text, size, tone.look(theme).1, theme.spacing_xs),
    };
    let gap = gap.value();
    let layout = |text: &str, size: f32, color, width: f32| {
        ui.painter().layout(
            text.to_owned(),
            egui::FontId::proportional(size),
            color,
            width.max(0.0),
        )
    };
    let text = layout(text, size, color, width - glyph - gap);
    let note = match *status {
        PluginStatus::Waiting { note, .. } => {
            Some(layout(note, caption, theme.text_muted().to_egui(), width))
        }
        _ => None,
    };
    let mut height = text.size().y.max(glyph);
    if let Some(note) = &note {
        height += theme.spacing_xs.value() + note.size().y;
    }
    if matches!(status, PluginStatus::Progress(_)) {
        height = height.max(ControlSize::Sm.height(theme));
    }
    Plan {
        text,
        note,
        glyph,
        gap,
        height,
    }
}

/// 상태가 폭 `width`에서 차지할 높이.
pub fn plugin_status_height(
    ui: &egui::Ui,
    theme: &Theme,
    status: &PluginStatus<'_>,
    small: bool,
    width: f32,
) -> f32 {
    plan(ui, theme, status, small, width).height
}

/// 진행 표시가 한 줄로 차지할 폭.
pub(crate) fn plugin_status_width(ui: &egui::Ui, theme: &Theme, status: &PluginStatus<'_>) -> f32 {
    let plan = plan(ui, theme, status, true, f32::INFINITY);
    plan.glyph + plan.gap + plan.text.size().x
}

/// 상태를 남은 폭에 그린다. `small`은 행이나 바 안에서 쓰는 caption 크기다.
pub fn plugin_status(ui: &mut egui::Ui, theme: &Theme, status: &PluginStatus<'_>, small: bool) {
    let plan = plan(ui, theme, status, small, ui.available_width());
    let used = (plan.glyph + plan.gap + plan.text.size().x)
        .max(plan.note.as_ref().map_or(0.0, |note| note.size().x));
    let (rect, response) = ui.allocate_exact_size(vec2(used, plan.height), Sense::hover());
    let text = match *status {
        PluginStatus::Progress(text)
        | PluginStatus::Waiting { text, .. }
        | PluginStatus::Working(text)
        | PluginStatus::Line { text, .. } => text,
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let line_h = plan.text.size().y.max(plan.glyph);
    let progress = matches!(status, PluginStatus::Progress(_));
    let top = if progress {
        rect.center().y - line_h * 0.5
    } else {
        rect.top()
    };
    // 글리프는 첫 줄 가운데에 맞춘다.
    let first = plan
        .text
        .rows
        .first()
        .map_or(line_h, |row| row.height())
        .max(plan.glyph);
    let glyph = egui::Rect::from_min_size(
        egui::pos2(rect.left(), top + (first - plan.glyph) * 0.5),
        vec2(plan.glyph, plan.glyph),
    );
    match status {
        PluginStatus::Line { tone, .. } => {
            let (icon, color) = tone.look(theme);
            icon.image(plan.glyph, color).paint_at(ui, glyph);
        }
        _ => {
            // 자리는 이미 잡았다. 커서를 되돌리지 않는 자식에 그린다.
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(glyph));
            Spinner::new().size(plan.glyph).show(&mut child, theme);
        }
    }
    let first_text = plan.text.rows.first().map_or(first, |row| row.height());
    ui.painter().galley(
        egui::pos2(glyph.right() + plan.gap, top + (first - first_text) * 0.5),
        plan.text,
        Color32::PLACEHOLDER,
    );
    if let Some(note) = plan.note {
        ui.painter().galley(
            egui::pos2(rect.left(), top + line_h + theme.spacing_xs.value()),
            note,
            Color32::PLACEHOLDER,
        );
    }
}

/// OS에 묻는 버튼 옆의 자물쇠와 안내.
pub fn plugin_needs_confirm(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    let color = theme.text_muted().to_egui();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        ui.add(tasty_icons::LOCK.image(theme.icon_glyph_size_sm.value(), color));
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .size(theme.font_size_caption.value())
                    .color(color),
            )
            .selectable(false)
            .wrap(),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_ui(check: impl Fn(&mut egui::Ui, &Theme)) {
        let theme = tasty_themes::mocha_fallback();
        tasty_egui_theme::new_context()
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default().show(root, |ui| check(ui, &theme))
                });
            })
            .textures_delta
            .clear();
    }

    #[test]
    fn the_measured_height_is_the_drawn_height() {
        in_ui(|ui, theme| {
            let long =
                "a reason long enough to wrap over several lines of a narrow column ".repeat(3);
            for status in [
                PluginStatus::Progress("Downloading"),
                PluginStatus::Waiting {
                    text: "Waiting",
                    note: &long,
                },
                PluginStatus::Working("Installing"),
                PluginStatus::Line {
                    tone: StatusTone::Danger,
                    text: &long,
                },
            ] {
                for small in [true, false] {
                    ui.scope(|ui| {
                        ui.set_width(180.0);
                        let measured = plugin_status_height(ui, theme, &status, small, 180.0);
                        let drawn = ui.scope(|ui| plugin_status(ui, theme, &status, small));
                        assert!((drawn.response.rect.height() - measured).abs() < 1.0);
                    });
                }
            }
        });
    }
}
