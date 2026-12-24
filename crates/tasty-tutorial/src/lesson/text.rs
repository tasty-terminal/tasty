//! 카드의 글 배치. 줄 높이는 모두 글자 크기 × `line_height_ui`다.
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use std::sync::Arc;
use tasty_design_tokens::generated::semantic::FONT_WEIGHT_SEMIBOLD;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 굵기 600. 본문 글꼴의 굵은 면이 고정폭이라 컴퓨터 이름과 명령에도 쓴다.
fn semibold(ctx: &egui::Context) -> egui::FontFamily {
    tasty_egui_theme::app_fonts::ui_family_for_weight(ctx, FONT_WEIGHT_SEMIBOLD)
}

fn format(
    theme: &Theme,
    family: egui::FontFamily,
    size: LogicalPx,
    color: egui::Color32,
) -> TextFormat {
    TextFormat {
        font_id: egui::FontId::new(size.value(), family),
        color,
        line_height: Some(size.value() * theme.line_height_ui),
        ..Default::default()
    }
}

fn lay(ctx: &egui::Context, job: LayoutJob) -> Arc<egui::Galley> {
    ctx.fonts_mut(|fonts| fonts.layout_job(job))
}

pub(super) fn line_height(theme: &Theme) -> f32 {
    theme.font_size_caption.value() * theme.line_height_ui
}

pub(super) fn number(ctx: &egui::Context, theme: &Theme, text: String) -> Arc<egui::Galley> {
    let ink = theme.accent_primary_raised().to_egui();
    let format = format(theme, semibold(ctx), theme.font_size_micro, ink);
    lay(ctx, LayoutJob::single_section(text, format))
}

pub(super) fn title(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    width: f32,
) -> Arc<egui::Galley> {
    let ink = theme.text_primary().to_egui();
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        format(theme, semibold(ctx), theme.font_size_body, ink),
    );
    job.wrap.max_width = width;
    lay(ctx, job)
}

/// 백틱 구간이 코드 칩인 작은 글. 칩은 [`tasty_ui_widgets::paint_ui_copy`]가 칠한다.
pub(super) fn rich(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    ink: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = tasty_ui_widgets::ui_copy_job(theme, text, theme.font_size_caption, ink, width);
    for section in &mut job.sections {
        section.format.line_height = Some(line_height(theme));
    }
    lay(ctx, job)
}

/// 컴퓨터 이름 하나가 들어간 문장. 이름은 굵은 고정폭이고 길면 줄이지 않고 줄을 바꾼다.
pub(super) fn with_name(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    (slot, name): (&str, &str),
    ink: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let slot = format!("{{{slot}}}");
    let Some((before, after)) = text.split_once(slot.as_str()) else {
        return rich(ctx, theme, text, ink, width);
    };
    let caption = theme.font_size_caption;
    let plain = format(theme, egui::FontFamily::Proportional, caption, ink);
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.append(before, 0.0, plain.clone());
    job.append(name, 0.0, format(theme, semibold(ctx), caption, ink));
    job.append(after, 0.0, plain);
    lay(ctx, job)
}

/// 터미널 명령. 낱말째 줄을 바꾸고, `<…>` 자리는 굵은 경고 잉크로 쓴다.
pub(super) fn command(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    width: f32,
) -> Arc<egui::Galley> {
    let caption = theme.font_size_caption;
    let ink = theme.text_primary().to_egui();
    let plain = format(theme, egui::FontFamily::Monospace, caption, ink);
    let slot_ink = theme.accent_warning_raised().to_egui();
    let slot = format(theme, semibold(ctx), caption, slot_ink);
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for (at, word) in text.split(' ').enumerate() {
        if at > 0 {
            job.append(" ", 0.0, plain.clone());
        }
        let format = if word.starts_with('<') && word.ends_with('>') {
            &slot
        } else {
            &plain
        };
        job.append(word, 0.0, format.clone());
    }
    lay(ctx, job)
}

/// 고정폭 작은 글. `rows` 줄을 넘으면 끝을 …로 줄인다.
pub(super) fn mono(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    ink: egui::Color32,
    width: f32,
    rows: usize,
) -> Arc<egui::Galley> {
    let family = egui::FontFamily::Monospace;
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        format(theme, family, theme.font_size_caption, ink),
    );
    job.wrap = TextWrapping {
        max_width: width,
        max_rows: rows,
        break_anywhere: rows == 1,
        ..Default::default()
    };
    lay(ctx, job)
}

/// 폭을 넘으면 끝을 …로 줄이는 한 줄.
pub(super) fn one_line(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    size: LogicalPx,
    ink: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        format(theme, egui::FontFamily::Proportional, size, ink),
    );
    job.wrap = TextWrapping::truncate_at_width(width);
    lay(ctx, job)
}

pub(super) fn wrapped(
    ctx: &egui::Context,
    theme: &Theme,
    text: &str,
    size: LogicalPx,
    ink: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        format(theme, egui::FontFamily::Proportional, size, ink),
    );
    job.wrap.max_width = width;
    lay(ctx, job)
}
