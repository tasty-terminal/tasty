//! 네이티브 WebView 영역의 경계와 로딩·오류 안내 예제.
//! 갤러리는 웹 페이지를 띄우지 않고 주변 UI만 Theme 값으로 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{HtmlAddressKind, SurfaceFocusEdge, WebviewPageState, webview_page_tile};

use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::{Section, Spec};
use crate::i18n::t;

/// chrome 타일 폭(시안 `HtmlTile` width 220).
const TILE_W: LogicalPx = LogicalPx(220.0);
/// chrome 타일 높이.
const TILE_H: LogicalPx = LogicalPx(150.0);
/// 시안 `html-focus-edge` 주소 띠 표본의 크기(`size-360`, 160).
const BAND_W: LogicalPx = LogicalPx(360.0);
const BAND_H: LogicalPx = LogicalPx(160.0);

/// 시안 `HtmlTile`의 네 상태.
#[derive(Clone, Copy)]
pub(crate) enum TileState {
    Boundary,
    Placeholder,
    Loading,
    Error,
}

pub(crate) const TILE_STATES: [(TileState, &str); 4] = [
    (TileState::Boundary, "boundary"),
    (TileState::Placeholder, "placeholder"),
    (TileState::Loading, "loading"),
    (TileState::Error, "error"),
];

/// Fixed-size specimen using the same page state renderer as the host.
pub(crate) fn state_tile(ui: &mut egui::Ui, theme: &Theme, state: TileState, bed: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(TILE_W.value(), TILE_H.value()),
        egui::Sense::hover(),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let state = match state {
        TileState::Boundary => WebviewPageState::Boundary,
        TileState::Placeholder => WebviewPageState::Empty {
            title: t("webview.no_page"),
        },
        TileState::Loading => WebviewPageState::Loading {
            title: t("webview.loading"),
        },
        TileState::Error => WebviewPageState::Failed {
            title: t("webview.error"),
            caption: Some("https://offline.example"),
        },
    };
    webview_page_tile(&mut child, theme, bed, rect, state, None);
}

pub fn section() -> Section {
    crate::catalog::section(
        "html-chrome",
        "HTML (webview) chrome",
        vec![
            Spec {
                id: "html-chrome",
                title: "HTML (webview) chrome",
                when: Some(
                    "Native overlay · thin chrome · boundary / placeholder / loading / error",
                ),
                draw,
            },
            super::super::viewers::html_display_backend::spec(),
            Spec {
                id: "html-focus-edge",
                title: "HTML — focus edge above the band",
                when: Some("edge → address band → banners → page · nothing else follows focus"),
                draw: draw_focus_edge,
            },
        ],
    )
}

/// 시안 `SurfaceLeaf`: 띠 행과 그 아래 내용. 띠는 두 상태에서 같은 행을 차지한다.
fn leaf(
    ui: &mut egui::Ui,
    theme: &Theme,
    width: f32,
    focused: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    ui.vertical(|ui| {
        // 띠 행과 내용 사이에만 간격을 두지 않는다. 내용의 간격은 원래 값을 쓴다.
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let (row, _) = ui.allocate_exact_size(
            egui::vec2(width, theme.surface_focus_edge_width().value()),
            egui::Sense::hover(),
        );
        ui.spacing_mut().item_spacing.y = spacing;
        SurfaceFocusEdge {
            focused,
            ring: None,
            corner_radius: LogicalPx(0.0),
        }
        .paint(ui.painter(), theme, row);
        body(ui);
    });
}

fn draw_focus_edge(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (state, name) in TILE_STATES {
            for (focused, word) in [(true, "focused"), (false, "unfocused")] {
                spec::cluster(ui, theme, &format!("{name}, {word}"), |ui| {
                    leaf(ui, theme, TILE_W.value(), focused, |ui| {
                        state_tile(ui, theme, state, theme.bg_panel().to_egui());
                    });
                });
            }
        }
        spec::cluster(ui, theme, "band, field editing, focused", |ui| {
            leaf(ui, theme, BAND_W.value(), true, |ui| {
                super::super::viewers::html_address::band_surface(
                    ui,
                    theme,
                    "html-edge-editing",
                    BAND_W,
                    BAND_H,
                    HtmlAddressKind::Local,
                    "~/work/tasty/target/rep",
                    true,
                );
            });
        });
        spec::cluster(ui, theme, "band, unfocused", |ui| {
            leaf(ui, theme, BAND_W.value(), false, |ui| {
                super::super::viewers::html_address::band_surface(
                    ui,
                    theme,
                    "html-edge-idle",
                    BAND_W,
                    BAND_H,
                    HtmlAddressKind::Local,
                    "~/work/tasty/target/report.html",
                    false,
                );
            });
        });
    });
    spec::meta(
        ui,
        theme,
        &[
            ("focus", "surface focus edge only"),
            (
                "band",
                "unchanged by focus, and the address band is not a focus mark",
            ),
            ("banners", "unchanged by focus"),
            (
                "chrome tiles",
                "the 4 states unchanged by focus, below the edge",
            ),
            ("page", "author CSS, never touched"),
        ],
        &[
            TokenChip::new(
                "surface-focus-edge-focused",
                "focused",
                theme.surface_focus_edge_focused().to_egui(),
            ),
            TokenChip::new(
                "surface-focus-edge-unfocused",
                "unfocused",
                theme.surface_focus_edge_unfocused().to_egui(),
            ),
            TokenChip::new(
                "input-border-focus",
                "field ring",
                theme.input_border_focus().to_egui(),
            ),
        ],
    );
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (state, name) in [
            (TileState::Boundary, "boundary — hidden page"),
            (TileState::Placeholder, "placeholder — no URL"),
            (TileState::Loading, "loading"),
            (TileState::Error, "error — load failed"),
        ] {
            spec::cluster(ui, theme, name, |ui| {
                state_tile(ui, theme, state, theme.bg_panel().to_egui());
            });
        }
    });

    spec::meta(
        ui,
        theme,
        &[
            ("kind", "rendering = webview · OS overlay"),
            ("content", "native WebView — token-irrelevant"),
            ("chrome", "tile boundary + state placeholder"),
            (
                "boundary",
                "plain tile only — while an egui overlay hides a loaded page; no glyph, label or URL",
            ),
            ("placeholder", "globe (glyph-dim) + 'No page loaded'"),
            ("loading", "Spinner (ui-widgets)"),
            (
                "error",
                "alertCircle · accent-danger, title · accent-danger-raised",
            ),
            ("frame", "bg-panel · no border"),
        ],
        &[
            TokenChip::new("bg-panel", "tile", theme.bg_panel().to_egui()),
            TokenChip::new(
                "accent-danger",
                "error glyph",
                theme.accent_danger().to_egui(),
            ),
            TokenChip::new(
                "text-muted",
                "placeholder / loading label",
                theme.text_muted().to_egui(),
            ),
            TokenChip::new(
                "glyph-dim",
                "placeholder glyph",
                theme.glyph_dim().to_egui(),
            ),
            TokenChip::new(
                "spinner-indicator",
                "loading",
                theme.spinner_indicator().to_egui(),
            ),
            TokenChip::new(
                "accent-danger-raised",
                "error",
                theme.accent_danger_raised().to_egui(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "An HTML surface mounts a native OS WebView overlay, so the page pixels are not \
         tasty's to theme — only the chrome is. This specimen is deliberately thin: the \
         tile boundary where the overlay attaches, plus the placeholder / loading / error \
         states the host paints before or instead of a live page. The boundary tile is \
         plain: it shows only while a menu, a popup or an overlapping toast card hides a \
         loaded page, so it carries no glyph, label or URL.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::{mocha_latte, paint};

    #[test]
    fn failed_tile_has_no_frame_and_uses_distinct_glyph_and_title_inks() {
        for (_, theme) in mocha_latte() {
            let bg = theme.bg_panel().to_egui();
            let p = paint(|ui| state_tile(ui, &theme, TileState::Error, bg));
            let tile = p
                .shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Rect(r)
                        if r.rect.size() == egui::vec2(TILE_W.value(), TILE_H.value())
                            && r.fill == bg =>
                    {
                        Some(r)
                    }
                    _ => None,
                })
                .expect("page bed");
            assert!(tile.stroke.is_empty());
            assert!(
                p.glyphs
                    .iter()
                    .any(|(_, color)| *color == theme.accent_danger().to_egui())
            );
            assert!(p.texts.iter().any(|text| text.text == t("webview.error")
                && text.color == theme.accent_danger_raised().to_egui()));
        }
    }
}
