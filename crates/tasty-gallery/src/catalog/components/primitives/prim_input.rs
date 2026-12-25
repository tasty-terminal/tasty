//! 입력 필드의 아이콘·단위·글꼴·오류·비활성·읽기 전용 상태 예제.
//! 편집 내용은 예제마다 별도 버퍼에 보관한다. 비밀 입력칸의 여섯 상태는 Mocha와 Latte로 나란히 둔다.

use std::cell::RefCell;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{Ground, Input, SecretField, SecretInput};

use super::super::primitives::glyph;
use crate::catalog::spec::{
    StageVariant, TokenChip, body_column_width, cluster, column_cluster, meta, stage,
};

thread_local! {
    // 예제 초깃값이 입력 중인 내용을 덮지 않도록 한 번만 초기화한다.
    static BUFS: RefCell<Option<[String; 11]>> = const { RefCell::new(None) };
    static SECRETS: RefCell<Vec<SecretField>> = RefCell::new(secret_fields());
}

const SECRET_DISABLED: &str = "disabled, while the app works";

/// 테마 하나의 비밀 입력칸 예제: 이름과 처음 글자.
const SECRET_STATES: [(&str, &str); 6] = [
    ("hidden", "correct horse"),
    ("shown", "correct horse"),
    ("focused", "correct horse"),
    ("invalid", "short"),
    (SECRET_DISABLED, "correct horse"),
    ("empty", ""),
];

/// 테마마다 [`SECRET_STATES`] 순서로 놓은 칸.
fn secret_fields() -> Vec<SecretField> {
    ["mocha", "latte"]
        .iter()
        .flat_map(|palette| {
            SECRET_STATES.iter().map(move |(state, text)| {
                let mut field =
                    SecretField::new(egui::Id::unique(("gallery_secret", *palette, *state)));
                field.fill(text);
                field.set_shown(*state == "shown");
                field
            })
        })
        .collect()
}

/// 시안 `input-secret`: 테마 상자 둘을 같은 폭으로 나란히 두고, 좁으면 아래로 내린다.
fn secret_states(ui: &mut egui::Ui, theme: &Theme) {
    /// 테마 상자의 최소 폭(시안 `flex: 1 1 size-320`).
    const PANEL_MIN: LogicalPx = LogicalPx(320.0);
    let gap = theme.spacing_md.value();
    // 묶음은 본문 칸 폭을 통째로 받으므로 무대의 여백과 테두리를 뺀다.
    let stage_edges = (theme.spacing_xl.value() + theme.border_width.value()) * 2.0;
    let avail = body_column_width(ui) - stage_edges;
    let side_by_side = avail >= PANEL_MIN.value() * 2.0 + gap;
    let width = if side_by_side {
        (avail - gap) / 2.0
    } else {
        avail
    };
    let layout = if side_by_side {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    let themes = [
        ("Mocha", tasty_themes::mocha_fallback()),
        ("Latte", crate::host_shell::latte_theme()),
    ];
    SECRETS.with_borrow_mut(|fields| {
        ui.with_layout(layout, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
            for ((label, base), fields) in themes.iter().zip(fields.chunks_mut(SECRET_STATES.len()))
            {
                let th =
                    Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom);
                secret_panel(ui, &th, label, width, fields);
            }
        });
    });
}

fn secret_panel(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    width: f32,
    fields: &mut [SecretField],
) {
    let pad = theme.spacing_md.value();
    let caption = |ui: &mut egui::Ui, text: &str| {
        ui.label(
            egui::RichText::new(text)
                .family(crate::fonts::prose_family(ui.ctx()))
                .size(theme.font_size_caption.value())
                .color(theme.text_muted().to_egui()),
        );
    };
    egui::Frame::new()
        .fill(theme.bg_panel().to_egui())
        .corner_radius(theme.corner_radius.value())
        .inner_margin(tasty_ui_widgets::margin_all(theme.spacing_md))
        .show(ui, |ui| {
            ui.set_width(width - pad * 2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                caption(ui, label);
                for ((state, _), field) in SECRET_STATES.iter().zip(fields) {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                        caption(ui, state);
                        SecretInput::new("Show password", "Hide password")
                            .focus_look(*state == "focused")
                            .invalid(*state == "invalid")
                            .enabled(*state != SECRET_DISABLED)
                            .placeholder(if *state == "empty" {
                                "At least 10 characters"
                            } else {
                                ""
                            })
                            .show(ui, theme, field);
                    });
                }
            });
        });
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    // 시안의 클러스터 폭(200 · 160 · 110)을 field-width 토큰(lg · md · color)으로 읽는다.
    let xs = theme.field_width_xs.value();
    let md = theme.field_width_md.value();
    let lg = theme.field_width_lg.value();
    let unit = theme.field_width_color.value();

    BUFS.with(|b| {
        let mut slot = b.borrow_mut();
        let bufs = slot.get_or_insert_with(|| {
            [
                String::new(),
                String::new(),
                "14".to_string(),
                "s_01HXK9".to_string(),
                "bad value".to_string(),
                String::new(),
                "#89b4fa".to_string(),
                "#89b4fa".to_string(),
                String::new(),
                "#89b4fa".to_string(),
                "#89b4fa".to_string(),
            ]
        });
        stage(ui, theme, StageVariant::Column, |ui| {
            cluster(
                ui,
                theme,
                "default · icon · addon — click to focus",
                |ui| {
                    Input::new().placeholder("Workspace name").width(lg).show(
                        ui,
                        theme,
                        &mut bufs[0],
                    );
                    Input::new()
                        .placeholder("Filter…")
                        .width(lg)
                        .icon(&|ui, rect, c| {
                            glyph::SEARCH.image(rect.height(), c).paint_at(ui, rect)
                        })
                        .show(ui, theme, &mut bufs[1]);
                    Input::new()
                        .mono(true)
                        .addon("px")
                        .width(unit)
                        .show(ui, theme, &mut bufs[2]);
                },
            );
            cluster(ui, theme, "mono · invalid · disabled", |ui| {
                Input::new()
                    .mono(true)
                    .width(lg)
                    .show(ui, theme, &mut bufs[3]);
                Input::new()
                    .invalid(true)
                    .width(md)
                    .show(ui, theme, &mut bufs[4]);
                Input::new()
                    .enabled(false)
                    .placeholder("Disabled")
                    .width(md)
                    .show(ui, theme, &mut bufs[5]);
            });
            // 읽기 전용은 disabled와 같은 상자에 값을 text-secondary로 둔다. 포커스·선택·복사가 된다.
            cluster(
                ui,
                theme,
                "readOnly vs disabled — same box, readable value",
                |ui| {
                    Input::new()
                        .mono(true)
                        .read_only(true)
                        .width(xs)
                        .show(ui, theme, &mut bufs[6]);
                    Input::new()
                        .mono(true)
                        .enabled(false)
                        .width(xs)
                        .show(ui, theme, &mut bufs[7]);
                },
            );
            // 시안 ground="raised": surface-raised 위에서는 상자가 bg-panel + border-control-raised로 내려선다.
            cluster(
                ui,
                theme,
                "ground=\"raised\" — on surface-raised, box steps down to bg-panel + border-control-raised",
                |ui| {
                    egui::Frame::new()
                        .fill(theme.surface_raised().to_egui())
                        .corner_radius(theme.corner_radius.value())
                        .inner_margin(egui::Margin::same(theme.spacing_md.value() as i8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
                                Input::new()
                                    .ground(Ground::Raised)
                                    .placeholder("Editable")
                                    .width(md)
                                    .show(ui, theme, &mut bufs[8]);
                                Input::new()
                                    .ground(Ground::Raised)
                                    .mono(true)
                                    .read_only(true)
                                    .width(xs)
                                    .show(ui, theme, &mut bufs[9]);
                                Input::new()
                                    .ground(Ground::Raised)
                                    .mono(true)
                                    .enabled(false)
                                    .width(xs)
                                    .show(ui, theme, &mut bufs[10]);
                            });
                        });
                },
            );
            column_cluster(
                ui,
                theme,
                "SecretInput — hidden · shown · focused · invalid · disabled · empty, Mocha and Latte",
                |ui| secret_states(ui, theme),
            );
        });
    });

    meta(
        ui,
        theme,
        &[
            ("height", "28 control-height"),
            ("border", "1px → focus 2px"),
            ("padding", "0 space-sm"),
            (
                "SecretInput",
                "Input + IconButton md (eye · eyeOff) after it, gap space-xs 4 · one dot per character while hidden · hidden each time it opens, never remembered · the press keeps the text, caret and focus · copy and cut off while hidden",
            ),
        ],
        &[
            TokenChip::new(
                "surface-raised",
                "field fill",
                egui::Color32::from(theme.surface_raised()),
            ),
            TokenChip::new(
                "border-focus",
                "focus ring",
                egui::Color32::from(theme.border_focus()),
            ),
            TokenChip::new(
                "accent-danger",
                "invalid edge",
                egui::Color32::from(theme.accent_danger()),
            ),
            TokenChip::without_color("text-placeholder", "hint"),
            TokenChip::new(
                "input-readonly-fg",
                "read-only value → text-secondary",
                egui::Color32::from(theme.input_readonly_fg()),
            ),
        ],
    );
}
