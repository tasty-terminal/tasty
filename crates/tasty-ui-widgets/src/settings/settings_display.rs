//! 설정 창 Appearance › Display(정본 `settings_window.jsx` Display): `UI scale` 머리글, 배율이 무엇을 키우는지 말하는
//! 안내, 배율 카드 셋. 본체 설정 창과 갤러리가 같은 함수를 부른다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

/// UI 배율 선택 카드의 고정 치수.
pub const DISPLAY_CARD_WIDTH: LogicalPx = LogicalPx(96.0);
pub const DISPLAY_CARD_HEIGHT: LogicalPx = LogicalPx(76.0);

/// 배율 카드 하나: 설정 값, 라벨(사전 번역), 배율.
#[derive(Debug, Clone, Copy)]
pub struct ScaleChoice<'a> {
    pub key: &'static str,
    pub label: &'a str,
    pub factor: f32,
}

/// 섹션의 문구(사전 번역).
#[derive(Debug, Clone, Copy)]
pub struct DisplayCopy<'a> {
    /// 머리글(`settings.appearance.ui_scale_label`).
    pub heading: &'a str,
    /// 안내(`settings.appearance.ui_scale_note`).
    pub note: &'a str,
    /// 머리글 글꼴을 고를 언어.
    pub lang: &'a str,
}

/// 섹션을 그린다. 누른 카드의 설정 값을 돌려준다.
pub fn display_section(
    ui: &mut egui::Ui,
    th: &Theme,
    copy: &DisplayCopy<'_>,
    choices: &[ScaleChoice<'_>],
    current: &str,
) -> Option<&'static str> {
    crate::vspace(ui, th.spacing_sm);
    // 정본 `Mono`: font-label micro 대문자.
    ui.label(
        egui::RichText::new(copy.heading.to_uppercase())
            .size(th.font_size_micro.value())
            .family(crate::label_font_family_for(copy.lang))
            .extra_letter_spacing(th.letter_spacing_caps(th.font_size_micro).value())
            .color(th.text_muted()),
    );
    crate::vspace(ui, th.spacing_sm);
    // 정본 `Note`: caption, text-muted, 최대 measure-md.
    ui.scope(|ui| {
        ui.set_max_width(th.measure_md.value().min(ui.available_width()));
        ui.add(
            egui::Label::new(
                egui::RichText::new(copy.note)
                    .size(th.font_size_caption.value())
                    .color(th.text_muted().to_egui()),
            )
            .wrap(),
        );
    });
    crate::vspace(ui, th.spacing_sm);
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = th.spacing_sm.value();
        for choice in choices {
            if display_scale_card(ui, th, choice.key == current, choice.label, choice.factor) {
                picked = Some(choice.key);
            }
        }
    });
    picked
}

/// 한 UI-scale 토글 카드 — surface-raised 배경 + 실제 배율의 "Aa" 프리뷰 + 라벨. 활성 카드는 accent 보더 + 1px
/// ring. 클릭되면 `true`.
pub fn display_scale_card(
    ui: &mut egui::Ui,
    th: &Theme,
    is_active: bool,
    label: &str,
    factor: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(DISPLAY_CARD_WIDTH.value(), DISPLAY_CARD_HEIGHT.value()),
        egui::Sense::click(),
    );

    // 배경 (surface-raised).
    let radius = th.corner_radius.value();
    ui.painter()
        .rect_filled(rect, radius, egui::Color32::from(th.surface_raised()));

    // 보더 / ring.
    if is_active {
        // accent 보더 (내측 1px) + 바깥 1px accent ring.
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(
                th.border_width.value(),
                egui::Color32::from(th.border_focus()),
            ),
            egui::StrokeKind::Inside,
        );
        ui.painter().rect_stroke(
            rect.expand(th.border_width.value()),
            radius,
            egui::Stroke::new(
                th.border_width.value(),
                egui::Color32::from(th.border_focus()),
            ),
            egui::StrokeKind::Outside,
        );
    } else {
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(
                th.border_width.value(),
                egui::Color32::from(th.border_strong()),
            ),
            egui::StrokeKind::Inside,
        );
    }

    let text_color = egui::Color32::from(if is_active {
        th.text_primary()
    } else {
        th.text_muted_raised()
    });

    // "Aa" 프리뷰 — 실제 배율로 스케일된 글리프 샘플 (자연어 아님 → i18n 예외).
    let preview_size = th.font_size_heading.value() * factor;
    ui.painter().text(
        egui::pos2(
            rect.center().x,
            rect.min.y + DISPLAY_CARD_HEIGHT.value() * 0.4,
        ),
        egui::Align2::CENTER_CENTER,
        "Aa",
        egui::FontId::proportional(preview_size),
        text_color,
    );

    // 라벨 (Small / Medium / Large).
    ui.painter().text(
        egui::pos2(
            rect.center().x,
            rect.max.y - DISPLAY_CARD_HEIGHT.value() * 0.2,
        ),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(th.font_size_body.value()),
        text_color,
    );

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    resp.clicked()
}
