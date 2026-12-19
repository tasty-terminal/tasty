//! 플러그인 이름의 첫 글자로 사각 아바타를 그린다.
//! 색은 모든 플러그인이 같은 plugin-avatar-bg·plugin-avatar-border·plugin-avatar-fg를 쓴다.
//! 머리글자 크기는 목록 plugin-avatar-initial-font-size-sm(= font-size-body 13),
//! 상세 plugin-avatar-initial-font-size-lg(= font-size-max 14)이며 굵기는 normal이다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::tokens::{PLUGIN_AVATAR_DETAIL_SIZE, PLUGIN_AVATAR_ROW_SIZE};

/// 아바타가 표시되는 위치에 따라 크기와 글꼴을 함께 선택한다.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PluginAvatarSize {
    /// 목록 행 왼쪽 (디자인 `size={32}`).
    Row,
    /// 상세 identity 블록 왼쪽 (디자인 `size={46}`).
    Detail,
}

impl PluginAvatarSize {
    /// 사각형 한 변.
    #[inline]
    pub fn side(self) -> LogicalPx {
        match self {
            PluginAvatarSize::Row => PLUGIN_AVATAR_ROW_SIZE,
            PluginAvatarSize::Detail => PLUGIN_AVATAR_DETAIL_SIZE,
        }
    }

    /// 목록과 상세 위치에 맞는 글꼴 크기.
    #[inline]
    fn font(self, theme: &Theme) -> LogicalPx {
        match self {
            PluginAvatarSize::Row => theme.plugin_avatar_initial_font_size_sm(),
            PluginAvatarSize::Detail => theme.plugin_avatar_initial_font_size_lg(),
        }
    }
}

/// 이름의 머리글자 한 자를 대문자로. 빈 이름이면 빈 문자열 — 그때는 글리프 없이
/// 배경/보더만 그린다(디자인의 `charAt(0)` 도 빈 문자열을 낸다).
fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default()
}

/// 아바타를 `center` 기준으로 그린다. 행을 painter 로 직접 그리는 자리(목록)용.
pub fn paint_plugin_avatar(
    painter: &egui::Painter,
    theme: &Theme,
    center: egui::Pos2,
    name: &str,
    size: PluginAvatarSize,
) {
    let side = size.side().value();
    let rect = egui::Rect::from_center_size(center, egui::vec2(side, side));
    let radius = theme.corner_radius.value();
    painter.rect(
        rect,
        radius,
        theme.plugin_avatar_bg().to_egui(),
        egui::Stroke::new(
            theme.border_width.value(),
            theme.plugin_avatar_border().to_egui(),
        ),
        egui::StrokeKind::Inside,
    );
    let label = initial(name);
    if label.is_empty() {
        return;
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::monospace(size.font(theme).value()),
        theme.plugin_avatar_fg().to_egui(),
    );
}

/// 아바타 한 칸을 `ui` 에 할당하고 그린다. 상세 identity 처럼 레이아웃에 얹는 자리용.
pub fn plugin_avatar(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    size: PluginAvatarSize,
) -> egui::Response {
    let side = size.side().value();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    paint_plugin_avatar(ui.painter(), theme, rect.center(), name, size);
    resp
}
