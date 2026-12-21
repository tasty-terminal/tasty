//! 사이드바 행을 세 배율로 그려 비교한다. 배율은 길이가 아닌 무차원 값이다.
//! 이 예제의 표시 범위가 본체 전체의 배율 적용 범위를 뜻하지는 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{BadgeVariant, badge};

use crate::catalog::components::chrome::sidebar::with_zoom;
use crate::catalog::spec::{StageVariant, TokenChip, cluster, meta, note, stage};

/// 디자인 `--tasty-ui-scale-{sm,md,lg}` stop 값.
const STOPS: [(&str, f32); 3] = [("sm · 0.85", 0.85), ("md · 1.0", 1.0), ("lg · 1.2", 1.2)];

#[inline]
fn ec(c: impl Into<egui::Color32>) -> egui::Color32 {
    c.into()
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, scale) in STOPS {
            cluster(ui, theme, label, |ui| {
                scaled_sidebar_row(ui, theme, scale);
            });
        }
    });

    meta(
        ui,
        theme,
        &[
            ("stops", "0.85 / 1.0 / 1.2"),
            ("active value", "ui-scale"),
            ("consumed by", "sidebar rows in this example"),
            ("not scaled", "a sidebar's width (its width step)"),
            ("excluded", "surrounding gallery content"),
            ("control", "Appearance › Display"),
        ],
        &[
            TokenChip::without_color("ui-scale-sm", "0.85 · compact"),
            TokenChip::without_color("ui-scale-md", "1.0 · default"),
            TokenChip::without_color("ui-scale-lg", "1.2 · roomy"),
            TokenChip::without_color("ui-scale", "active — the only one read"),
        ],
    );
    note(
        ui,
        theme,
        "이 예제는 같은 사이드바 행의 치수를 배율별로 비교한다. 사이드바의 폭은 배율을 타지 않는다: 폭은 사이드바가 선 변의 폭 단계(narrow · medium · wide, Layouts › Bars and widgets)이고 배율은 그 안에 얼마나 들어가는지만 바꾼다. 본체는 Theme의 배율 정책에 따라 공용 컨트롤에도 배율을 적용하며 제외 항목은 따로 관리한다.",
    );
}

/// 배율이 적용된 사이드바 행 — StatusDot(dot) + 라벨 + count Badge, 모든 치수 × scale.
fn scaled_sidebar_row(ui: &mut egui::Ui, theme: &Theme, scale: f32) {
    egui::Frame::new()
        .fill(ec(theme.bg_sidebar()))
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            ec(theme.separator.to_egui_premultiplied()),
        ))
        .corner_radius(theme.corner_radius_sm.value())
        .inner_margin(egui::Margin {
            left: (theme.spacing_md.value() * scale) as i8,
            right: (theme.spacing_md.value() * scale) as i8,
            top: (theme.spacing_sm.value() * scale) as i8,
            bottom: (theme.spacing_sm.value() * scale) as i8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value() * scale;
                let d = theme.status_dot_size.value() * scale;
                let (r, _) = ui.allocate_exact_size(egui::vec2(d, d), egui::Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), d * 0.5, ec(theme.accent_agent()));
                ui.label(
                    egui::RichText::new("agent · zsh")
                        .size(theme.font_size_body.value() * scale)
                        .color(ec(theme.text_secondary())),
                );
                // 다른 치수는 위에서 직접 배율을 곱하지만 Badge는 Theme에서 크기를 읽으므로 이 배율의 Theme을 준다.
                let scaled = with_zoom(theme, theme.ui_zoom * scale);
                badge(ui, &scaled, "2", BadgeVariant::Primary);
            });
        });
}
