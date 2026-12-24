//! 플러그인 설정 항목 사이 관계 규칙이 어긋났을 때 설정 창이 보이는 것. 어긋난 항목이 든 L1 탭·L2 항목의
//! 표지와, 어긋남이 있는 채 Save 를 눌렀을 때 푸터의 Cancel 왼쪽에 두는 알림. 행 아래 규칙 문장 줄은
//! [`crate::SettingsRow::show_with_lines`] 가 그린다.
//!
//! 표지: alertCircle · `icon-size-xs` · mantle 바탕(L1 띠·L2 사이드바)에서 `accent-danger`, 선택된 L2 항목
//! 위에서 `accent-danger-on-active`. L1 은 라벨 뒤 `space-xs`, L2 는 항목 끝(제목은 표지 앞 `space-sm` 에서
//! 말줄임).
//! 알림: alertCircle `icon-size-sm` `accent-danger` · caption `text-primary` 문장(창 밖 변경 문장은
//! `text-secondary`) · Show(ghost sm). 사이 간격 `space-sm`, 문장은 남은 폭에서 줄을 바꾼다.

use std::sync::Arc;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::controls::button::{Button, ButtonVariant};
use crate::controls::control::ControlSize;

/// L1 탭 라벨 뒤에 표지가 차지하는 폭(앞 간격 `space-xs` 포함).
pub fn relation_mark_width(theme: &Theme) -> f32 {
    theme.spacing_xs.value() + theme.icon_glyph_size_xs.value()
}

/// L2 항목 제목의 최대 폭. `room` 은 제목이 시작하는 자리부터 항목 안쪽 끝까지다. 표지가 있으면 정본 항목의
/// 간격(`space-sm`)과 표지(`icon-size-xs`) 자리를 비운다.
pub fn relation_l2_title_width(theme: &Theme, room: f32, marked: bool) -> f32 {
    if marked {
        room - theme.spacing_sm.value() - theme.icon_glyph_size_xs.value()
    } else {
        room
    }
}

/// 한 줄 제목. `max_width` 를 넘으면 끝을 말줄임(…)한다(정본 L2 제목 `text-overflow: ellipsis`).
pub fn elided_line(
    ui: &egui::Ui,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(0.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// `rect`(아이콘 정사각형)에 표지를 그리고 그 자리에 hover 도움말 `tooltip` 을 단다. `active` 는 선택된
/// L2 항목 위인지다.
pub fn paint_relation_mark(
    ui: &egui::Ui,
    theme: &Theme,
    id: egui::Id,
    rect: egui::Rect,
    active: bool,
    tooltip: &str,
) {
    let color = if active {
        theme.accent_danger_on_active()
    } else {
        theme.accent_danger()
    };
    tasty_icons::ALERT_CIRCLE
        .image(rect.width(), color.to_egui())
        .paint_at(ui, rect);
    ui.interact(rect, id, egui::Sense::hover())
        .on_hover_text(tooltip);
}

/// 푸터 알림의 글. 문장은 호출자가 번역해 넘긴다.
#[derive(Clone, Copy, Debug)]
pub struct SaveBlockedNotice<'a> {
    /// 개수가 든 첫 문장(`settings.relation.save_blocked`).
    pub message: &'a str,
    /// 창 밖에서 바뀐 값이 있을 때 덧붙이는 문장(`settings.relation.save_blocked_outside`).
    pub outside: Option<&'a str>,
    /// 두 문장 사이에 넣는 글자. en·ko 는 빈칸, ja·zh-Hans 는 없음.
    pub joiner: &'a str,
    /// Show 버튼 글(`settings.relation.show`).
    pub show: &'a str,
}

impl SaveBlockedNotice<'_> {
    fn show_button(&self) -> Button<'_> {
        Button::new(self.show)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
    }

    /// `width`에서 아이콘·Show·간격을 뺀 자리에 줄바꿈한 문장.
    fn text(&self, ui: &egui::Ui, theme: &Theme, width: LogicalPx) -> Arc<egui::Galley> {
        let show = self.show_button().desired_width(ui, theme);
        let text = width - theme.icon_glyph_size_sm - show - theme.spacing_sm * 2.0;
        let job = notice_job(theme, self, text.value().max(1.0));
        ui.fonts_mut(|f| f.layout_job(job))
    }
}

/// [`save_blocked_notice`]가 `width`에서 차지할 높이. 알림을 담는 줄의 높이를 그리기 전에 정하려고 잰다.
pub fn save_blocked_notice_height(
    ui: &egui::Ui,
    theme: &Theme,
    notice: &SaveBlockedNotice<'_>,
    width: LogicalPx,
) -> LogicalPx {
    LogicalPx(notice.text(ui, theme, width).size().y)
        .max(LogicalPx(ControlSize::Sm.height(theme)))
        .max(theme.icon_glyph_size_sm)
}

/// 남은 폭에 알림을 그리고 Show 를 눌렀는지 돌려준다.
pub fn save_blocked_notice(
    ui: &mut egui::Ui,
    theme: &Theme,
    notice: &SaveBlockedNotice<'_>,
) -> bool {
    let gap = theme.spacing_sm.value();
    let icon = theme.icon_glyph_size_sm.value();
    let show = notice.show_button();
    let mut clicked = false;
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let galley = notice.text(ui, theme, LogicalPx(ui.available_width()));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(icon, icon), egui::Sense::hover());
        tasty_icons::ALERT_CIRCLE
            .image(icon, theme.accent_danger().to_egui())
            .paint_at(ui, rect);
        let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
        ui.painter()
            .galley(rect.min, galley, theme.text_primary().to_egui());
        clicked = show.show(ui, theme).clicked();
    });
    clicked
}

/// 알림 문장. 첫 문장은 `text-primary`, 창 밖 문장은 사이 글자와 함께 `text-secondary`.
fn notice_job(theme: &Theme, notice: &SaveBlockedNotice<'_>, width: f32) -> egui::text::LayoutJob {
    let caption = theme.font_size_caption.value();
    let format = |color: egui::Color32| egui::TextFormat {
        font_id: egui::FontId::proportional(caption),
        color,
        line_height: Some(caption * theme.line_height_ui),
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(notice.message, 0.0, format(theme.text_primary().to_egui()));
    if let Some(outside) = notice.outside {
        let secondary = format(theme.text_secondary().to_egui());
        job.append(notice.joiner, 0.0, secondary.clone());
        job.append(outside, 0.0, secondary);
    }
    job.wrap.max_width = width;
    job
}

#[cfg(test)]
#[path = "tests/settings_relation_tests.rs"]
mod tests;
