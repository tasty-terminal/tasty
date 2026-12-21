//! 명령 팔레트의 검색 필드, 명령 행, 키보드 안내 예제.

use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{MenuItemVariant, menu_item_kbd};

use crate::catalog::icons::{self, MockGlyph};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        palette_card_state(ui, theme, BoxEdge::NORMAL, false);
        palette_card_state(ui, theme, BoxEdge::NORMAL, true);
    });

    spec::stage(ui, theme, StageVariant::Column, |ui| {
        let reason = crate::i18n::t("command_palette.unavailable_no_surface");
        let paint = |ui: &mut egui::Ui, rect: egui::Rect, c: egui::Color32| {
            icons::TERMINAL.image(rect.height(), c).paint_at(ui, rect)
        };
        kit::frame_card_edge(
            ui,
            theme,
            theme.palette_width(),
            kit::raised_fill(theme),
            BoxEdge::NORMAL,
            |ui| {
                let disabled = menu_item_kbd(
                    ui,
                    theme,
                    Some(&paint),
                    "New Terminal",
                    &["Ctrl", "T"],
                    MenuItemVariant::Normal,
                    false,
                    false,
                );
                tasty_ui_widgets::hover_tooltip_toward(
                    ui,
                    theme,
                    &disabled,
                    reason,
                    tasty_ui_widgets::TooltipPlacement::Right,
                );
                row(ui, theme, icons::SETTINGS, "Settings", &["Ctrl", ","], true);
            },
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "frame",
                "palette-width 540 · on-scale (× UI zoom) · surface-raised",
            ),
            ("anchor", "top · overlay-top-offset 88"),
            ("header", "Input · padding space-md · border-bottom"),
            (
                "list",
                "MenuItem · padding space-sm on all four sides · first active · Kbd keycaps",
            ),
            (
                "list cap",
                "palette-list-max-height 320 is the list content · list box = 320 + 2 × space-sm · 11 rows then scroll · on-scale with control-height",
            ),
            (
                "list → footer",
                "no separate gap — the list padding is the gap",
            ),
            ("footer", "mono hints · padding 8×12 · gap 14"),
        ],
        &[
            TokenChip::new("surface-raised", "frame", theme.surface_raised().to_egui()),
            TokenChip::new(
                "surface-active",
                "active row",
                theme.surface_active().to_egui(),
            ),
            TokenChip::without_color("palette-width", "→ size-540 · card width"),
            TokenChip::without_color("palette-list-max-height", "→ size-320 · list content cap"),
            TokenChip::without_color("font-mono", "hints"),
            TokenChip::new("accent-primary", "match", theme.accent_primary().to_egui()),
            TokenChip::new("kbd-bg", "keycap fill", theme.kbd_bg().to_egui()),
        ],
    );

    spec::note(
        ui,
        theme,
        "Keyboard-first: opens under the title bar, first result pre-selected, \
         arrows move and Enter runs. The scrim dismisses on click or Esc.",
    );
}

/// 각 키를 별도 키캡으로 그리도록 단축키를 나누어 전달한다.
fn row(
    ui: &mut egui::Ui,
    theme: &Theme,
    glyph: MockGlyph,
    label: &str,
    keys: &[&str],
    active: bool,
) {
    menu_item_kbd(
        ui,
        theme,
        Some(&|ui, rect, c| glyph.image(rect.height(), c).paint_at(ui, rect)),
        label,
        keys,
        MenuItemVariant::Normal,
        active,
        true,
    );
}

/// 팔레트 카드 한 장. WebView 페이지 위 예제가 불투명 가장자리로 다시 쓴다.
pub fn palette_card(ui: &mut egui::Ui, theme: &Theme, edge: BoxEdge) {
    palette_card_state(ui, theme, edge, false);
}

fn palette_card_state(ui: &mut egui::Ui, theme: &Theme, edge: BoxEdge, focused: bool) {
    palette_card_rows(
        ui,
        theme,
        edge,
        focused,
        "",
        &[
            PaletteRow {
                glyph: icons::TERMINAL,
                label: "New Terminal",
                keys: &["Ctrl", "T"],
            },
            PaletteRow {
                glyph: icons::SPLIT,
                label: "Split Pane Vertical",
                keys: &["Ctrl", "D"],
            },
            PaletteRow {
                glyph: icons::PORT,
                label: "Toggle Theme (Mocha / Latte)",
                keys: &[],
            },
            PaletteRow {
                glyph: icons::SETTINGS,
                label: "Settings",
                keys: &["Ctrl", ","],
            },
        ],
        Some(0),
    );
}

/// 팔레트 카드의 명령 행 하나. `keys`가 비면 키캡을 그리지 않는다.
pub(crate) struct PaletteRow<'a> {
    pub(crate) glyph: MockGlyph,
    pub(crate) label: &'a str,
    pub(crate) keys: &'a [&'a str],
}

/// 검색 필드에 `query`를 넣은 팔레트 카드. `rows`는 그 검색에 남은 행이고 `active`는 강조한 행이다.
pub(crate) fn palette_card_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    edge: BoxEdge,
    focused: bool,
    query: &str,
    rows: &[PaletteRow<'_>],
    active: Option<usize>,
) {
    kit::frame_card_edge(
        ui,
        theme,
        theme.palette_width(),
        kit::raised_fill(theme),
        edge,
        |ui| {
            kit::region_sym(ui, theme.spacing_md, theme.spacing_md, |ui| {
                let mut query = query.to_owned();
                tasty_ui_widgets::Input::new()
                    .ground(tasty_ui_widgets::Ground::Raised)
                    .placeholder(crate::i18n::t("command_palette.placeholder"))
                    .focus_look(focused)
                    .icon(&|ui, rect, color| {
                        icons::SEARCH.image(rect.height(), color).paint_at(ui, rect);
                    })
                    .show(ui, theme, &mut query);
            });
            kit::hsep(ui, theme);

            kit::region_sym(ui, theme.spacing_sm, theme.spacing_sm, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    row(ui, theme, r.glyph, r.label, r.keys, active == Some(i));
                }
            });
            kit::hsep(ui, theme);

            kit::region_sym(ui, theme.spacing_md, theme.spacing_sm, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme.spacing_lg.value();
                    kit::caption(ui, theme, "↑↓ navigate", true);
                    kit::caption(ui, theme, "↵ run", true);
                    kit::caption(ui, theme, "esc close", true);
                });
            });
        },
    );
}
