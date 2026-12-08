//! 테마와 무관한 브랜드 색상과 수박·tasty. 워드마크를 그린다.
//! 본체와 갤러리가 같은 함수를 사용하며 크기·배치는 호출자가 Theme 값으로 지정한다.

use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// 수박 과육 (워드마크 `tasty.` 의 `.`, 로고 flesh).
#[allow(clippy::disallowed_methods)] // 모듈 doc 참고 — 브랜드 정체성 색은 의도된 예외.
pub const MELON_FLESH: HexColor = HexColor::from_rgb(0xf2, 0x5d, 0x6b);

/// 본체와 갤러리가 공유하는 로고 PNG. 호스트에 egui_extras 이미지 로더가 설치돼 있어야 한다.
pub const LOGO_PNG: &[u8] = include_bytes!("../../../assets/icons/icon_256.png");
/// 위 PNG 의 egui bytes-loader URI(캐시 키). 본체·갤러리 공통.
pub const LOGO_URI: &str = "bytes://tasty_brand_logo_256.png";

/// 수박 마크와 tasty. 글자를 가로로 배치한다. 호출자가 크기·자간과 정렬 위치를 정한다.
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
            egui::Image::from_bytes(LOGO_URI, LOGO_PNG)
                .fit_to_exact_size(icon_vec)
                .paint_at(ui, icon_rect);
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
            font_id: font.clone(),
            extra_letter_spacing: tracking.value(),
            color: theme.text_primary().into(),
            ..Default::default()
        },
    );
    job.append(
        ".",
        0.0,
        egui::TextFormat {
            font_id: font,
            extra_letter_spacing: tracking.value(),
            color: MELON_FLESH.into(),
            ..Default::default()
        },
    );
    // 전체 가용 폭 대신 내용의 실제 폭만 할당해야 부모의 중앙 정렬을 그대로 사용할 수 있다.
    ui.fonts(|f| f.layout_job(job))
}
