//! 귤색 키캡과 tasty 워드마크를 그린다.
//! 본체와 갤러리가 같은 함수를 사용하며 크기·배치는 호출자가 Theme 값으로 지정한다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 본체와 갤러리가 공유하는 로고 SVG. 호스트에 tasty_icons 전용 텍스처 로더가 설치돼 있어야 한다.
const LOGO_SVG: &[u8] = include_bytes!("../../../assets/icons/tasty-icon.svg");
/// 위 SVG 의 egui bytes-loader URI(캐시 키). 본체·갤러리 공통.
const LOGO_URI: &str = "bytes://tasty_icon_brand_logo.svg";

/// 앱과 갤러리가 같은 SVG를 표시 크기와 화면 배율에 맞춰 그린다.
pub fn logo_image(size: LogicalPx) -> egui::Image<'static> {
    egui::Image::from_bytes(LOGO_URI, LOGO_SVG).fit_to_exact_size(egui::Vec2::splat(size.value()))
}

/// 바의 마크와 글자, 사이 여백을 하나의 포인터 전용 버튼으로 그린다.
pub fn wordmark_button(ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
    let icon = theme.sidebar_logo_size;
    let font = theme.sidebar_wordmark_font_size;
    let tracking = theme.sidebar_wordmark_tracking(font);
    let galley = wordmark_galley(ui, theme, font, tracking);
    let icon_size = egui::Vec2::splat(icon.value());
    let size = wordmark_content_size(icon_size, theme.spacing_sm.value(), &galley);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let hit = rect
        .expand(theme.spacing_xs.value())
        .intersect(ui.clip_rect());
    let response = ui
        .interact(hit, ui.next_auto_id().with("wordmark"), egui::Sense::CLICK)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::paint_icon_button_state(
        ui.painter(),
        theme,
        hit,
        crate::IconButtonState::ghost(response.hovered(), response.is_pointer_button_down_on()),
    );
    // 선택 가능한 Label이 버튼의 글자 부분에서 클릭을 가로채지 않게 직접 그린다.
    let image_rect = egui::Align2::LEFT_CENTER.anchor_size(rect.left_center(), icon_size);
    logo_image(icon).paint_at(ui, image_rect);
    let text = egui::Align2::RIGHT_CENTER.anchor_size(rect.right_center(), galley.size());
    ui.painter()
        .galley(text.min, galley, theme.text_primary().to_egui());
    response
}

/// 귤색 키캡과 tasty 글자를 가로로 배치한다. 호출자가 크기·자간과 정렬 위치를 정한다.
/// 자간은 사이드바가 `sidebar_wordmark_tracking`, 로딩·셸 설정 화면이 `loading_lockup_tracking`이다.
pub fn draw_wordmark(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon_size: LogicalPx,
    font_size: LogicalPx,
    tracking: LogicalPx,
) {
    let icon_vec = egui::vec2(icon_size.value(), icon_size.value());
    let gap = theme.spacing_sm.value();
    let galley = wordmark_galley(ui, theme, font_size, tracking);
    let content = wordmark_content_size(icon_vec, gap, &galley);
    ui.allocate_ui_with_layout(
        content,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // 마크와 글자 사이는 시안 gap `space-sm` 하나뿐이다. 부모의 item_spacing은 더하지 않는다.
            ui.spacing_mut().item_spacing.x = 0.0;
            let (icon_rect, _) = ui.allocate_exact_size(icon_vec, egui::Sense::hover());
            logo_image(icon_size).paint_at(ui, icon_rect);
            ui.add_space(gap);
            ui.label(galley);
        },
    );
}

/// [`draw_wordmark`]가 차지하는 크기. 워드마크를 담는 자리의 길이를 미리 정하는 쪽이 쓴다.
pub fn wordmark_size(
    ui: &egui::Ui,
    theme: &Theme,
    icon_size: LogicalPx,
    font_size: LogicalPx,
    tracking: LogicalPx,
) -> egui::Vec2 {
    let icon_vec = egui::vec2(icon_size.value(), icon_size.value());
    let galley = wordmark_galley(ui, theme, font_size, tracking);
    wordmark_content_size(icon_vec, theme.spacing_sm.value(), &galley)
}

fn wordmark_content_size(icon_vec: egui::Vec2, gap: f32, galley: &egui::Galley) -> egui::Vec2 {
    egui::vec2(
        icon_vec.x + gap + galley.size().x,
        icon_vec.y.max(galley.size().y),
    )
}

fn wordmark_galley(
    ui: &egui::Ui,
    theme: &Theme,
    font_size: LogicalPx,
    tracking: LogicalPx,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::FontId::monospace(font_size.value());
    job.append(
        "tasty",
        0.0,
        egui::TextFormat {
            font_id: font,
            extra_letter_spacing: tracking.value(),
            color: theme.text_primary().into(),
            ..Default::default()
        },
    );
    // 전체 가용 폭 대신 내용의 실제 폭만 할당해야 부모의 중앙 정렬을 그대로 사용할 수 있다.
    ui.fonts_mut(|f| f.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_rasterizes_at_each_display_size_with_the_icon_loader() {
        let ctx = tasty_egui_theme::new_context();
        tasty_icons::install_texture_loader(&ctx);
        for side in [22.0, 64.0, 22.0] {
            let size = egui::Vec2::splat(side);
            let loaded = logo_image(LogicalPx(side)).load_for_size(&ctx, size);
            let Ok(egui::load::TexturePoll::Ready { texture }) = loaded else {
                panic!("brand SVG did not load at {side}px");
            };
            assert_eq!(texture.size, size);
        }
    }
}
