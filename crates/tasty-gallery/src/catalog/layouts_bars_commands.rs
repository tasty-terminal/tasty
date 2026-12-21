//! Layouts › Bars and widgets › `bar-toggle-commands`. 정본 `layouts/bars.jsx`의 `BarCommandsSpec`(Stage와 View
//! `bar-toggle-keybindings`·`bar-toggle-copy`·`bar-toggle-what-it-does`·`sidebar-toggle-what-it-does`)을 옮긴다.
//!
//! 명령 이름과 라벨은 본체 키 설정의 필드 표(`KeybindingSettings::label_key_for`)와 `lang/*.toml`에서 읽는다.
//! 팔레트는 본체 팔레트처럼 라벨 끝의 `:`를 뺀 이름이고, 언어별 표는 `t_lang`이 같은 번역 파일을 읽는다. 팔레트
//! 카드는 명령 팔레트 표본(`command_palette.rs`), Keybindings 화면은 설정 창을 Keybindings › General로 열어 위에서
//! 자른 칸(`settings_control_metrics::keybindings_general_crop`, 정본 `KeybindingsCrop`), 창은 메인 창 표본
//! (`layouts_bars_window.rs`)이다.

use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_settings::KeybindingSettings;
use tasty_type_appearance::theme::Theme;

use crate::catalog::components::popups::command_palette::{PaletteRow, palette_card_rows};
use crate::catalog::components::settings_pages::settings_control_metrics::keybindings_general_crop;
use crate::catalog::icons;
use crate::catalog::layouts_bars_band::view;
use crate::catalog::layouts_bars_band::{self as band, Column};
use crate::catalog::layouts_bars_window::{
    Bars, COLLAPSE_H, COLLAPSE_W, Edge, MainWindow, SIDES_OWN, labelled, main_window_with,
    paint_bar, paint_side_column,
};
use crate::catalog::spec::{self, StageVariant};
use crate::i18n::{t, t_lang, translated_languages};
use tasty_bay_layout::BaySide;
use tasty_sidebar::{BayWidget, SidebarScope};
use tasty_type_geometry::length::LogicalPx;

/// 바·사이드바 명령의 키 설정 필드(정본 순서). 정본 `BAR_COMMAND_KEYS`는 이 필드의 라벨 키다.
pub(crate) const BAR_COMMANDS: [&str; 4] = [
    "toggle_top_bar",
    "toggle_bottom_bar",
    "toggle_left_sidebar",
    "toggle_right_sidebar",
];

/// 기본 키가 있는 유일한 명령. 옛 `toggle_sidebar`의 키를 이어받았다.
const KEYED: &str = "toggle_left_sidebar";

/// 정본 팔레트 Stage의 검색어.
const QUERY: &str = "bar";

/// 필드의 라벨 키. 키 설정 표에 없으면 필드 이름이다.
pub(crate) fn label_key(field: &'static str) -> &'static str {
    KeybindingSettings::label_key_for(field).unwrap_or(field)
}

/// 팔레트가 그리는 명령 이름: 현재 언어 라벨에서 끝의 `:`를 뺀다(본체 팔레트의 `label_for`와 같다).
pub(crate) fn palette_name(field: &'static str) -> &'static str {
    t(label_key(field)).trim_end_matches(':')
}

/// 정본 `BAR_COMMAND_LANGS`: en과 번역된 내장 언어.
fn langs() -> impl Iterator<Item = &'static str> {
    std::iter::once("en").chain(translated_languages())
}

/// 정본 팔레트의 Toggle left sidebar 키캡(`Ctrl+Shift+B`).
const KEYED_CAPS: [&str; 3] = ["Ctrl", "Shift", "B"];

/// 정본 Stage: "bar"로 거른 팔레트. 네 명령이 남고 Toggle left sidebar만 키캡이 있으며 첫 행이 강조된다.
fn palette(ui: &mut egui::Ui, th: &Theme) {
    let rows = BAR_COMMANDS.map(|field| PaletteRow {
        glyph: icons::COMMAND,
        label: palette_name(field),
        keys: if field == KEYED { &KEYED_CAPS } else { &[] },
    });
    palette_card_rows(ui, th, BoxEdge::NORMAL, true, QUERY, &rows, Some(0));
}

/// 정본 View `bar-toggle-copy`의 표 한 칸.
struct Cell {
    text: &'static str,
    mono: bool,
}

/// 정본 View `bar-toggle-copy`: 키 열과 언어 열. 칸은 안쪽 여백 `space-xs` × `space-sm`, 아래 1px `separator`, 글자
/// 크기 body, 색 `text-secondary`이고 키 열은 mono다.
fn copy_table(ui: &mut egui::Ui, th: &Theme) {
    let header: Vec<Cell> = std::iter::once("key")
        .chain(langs())
        .map(|text| Cell { text, mono: false })
        .collect();
    let mut rows = vec![header];
    for field in BAR_COMMANDS {
        let key = label_key(field);
        rows.push(
            std::iter::once(Cell {
                text: key,
                mono: true,
            })
            .chain(langs().map(|lang| Cell {
                text: t_lang(lang, key),
                mono: false,
            }))
            .collect(),
        );
    }
    let size = th.font_size_body.value();
    let color = th.text_secondary().to_egui();
    let galleys: Vec<Vec<std::sync::Arc<egui::Galley>>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    let font = if cell.mono {
                        egui::FontId::monospace(size)
                    } else {
                        egui::FontId::proportional(size)
                    };
                    ui.painter()
                        .layout_no_wrap(cell.text.to_owned(), font, color)
                })
                .collect()
        })
        .collect();
    let pad = egui::vec2(th.spacing_sm.value(), th.spacing_xs.value());
    let border = th.border_width.value();
    let columns = galleys.first().map_or(0, Vec::len);
    let widths: Vec<f32> = (0..columns)
        .map(|c| {
            galleys
                .iter()
                .map(|row| row[c].size().x)
                .fold(0.0, f32::max)
                + pad.x * 2.0
        })
        .collect();
    let heights: Vec<f32> = galleys
        .iter()
        .map(|row| row.iter().map(|g| g.size().y).fold(0.0, f32::max) + pad.y * 2.0 + border)
        .collect();
    let (table, _) = ui.allocate_exact_size(
        egui::vec2(widths.iter().sum(), heights.iter().sum()),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(table);
    let stroke = egui::Stroke::new(border, th.separator.to_egui_premultiplied());
    let mut y = table.top();
    for (row, height) in galleys.into_iter().zip(&heights) {
        let mut x = table.left();
        for (galley, width) in row.into_iter().zip(&widths) {
            let cell = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(*width, *height));
            painter.galley(cell.min + pad, galley, color);
            painter.line_segment(
                [
                    egui::pos2(cell.left(), cell.bottom() - border / 2.0),
                    egui::pos2(cell.right(), cell.bottom() - border / 2.0),
                ],
                stroke,
            );
            x += width;
        }
        y += height;
    }
}

/// 정본 View `bar-toggle-what-it-does`의 창 둘: 상단바가 켜져 열린 창, 명령으로 접혀 탭만 남은 창.
fn what_it_does(ui: &mut egui::Ui, th: &Theme) {
    let size = egui::vec2(COLLAPSE_W.value(), COLLAPSE_H.value());
    let win = |top, scopes| MainWindow {
        bars: Bars {
            left: Edge::Open,
            top,
            ..Bars::default()
        },
        corners: SIDES_OWN,
        step: "narrow",
        size,
        title_bar: false,
        scopes,
    };
    labelled(
        ui,
        th,
        "the top bar is on and open",
        &win(
            Edge::Open,
            [
                "gallery.bars.commands.open.left",
                "gallery.bars.commands.open.right",
                "gallery.bars.commands.open.top",
                "gallery.bars.commands.open.bottom",
            ],
        ),
    );
    labelled(
        ui,
        th,
        "the command collapses it, as Collapse does: the reopen tab stays, and the command or the tab opens it again; on is unchanged",
        &win(
            Edge::Collapsed,
            [
                "gallery.bars.commands.collapsed.left",
                "gallery.bars.commands.collapsed.right",
                "gallery.bars.commands.collapsed.top",
                "gallery.bars.commands.collapsed.bottom",
            ],
        ),
    );
}

/// 정본 `SIDEBAR_PAIR`의 오른쪽 사이드바: 앱 항목 도구 모음(Plugins·Settings·Collapse) 하나. 왼쪽은 기본 사이드바다.
fn paint_pair(ui: &mut egui::Ui, th: &Theme, side: BaySide, rect: egui::Rect, scope: &'static str) {
    if side != BaySide::Right {
        paint_bar(ui, th, side, rect, scope);
        return;
    }
    let items = [
        band::plugins(0),
        band::settings(),
        band::collapse(BaySide::Right),
    ];
    let summary = band::summary(band::NONE_UNREAD, false, false);
    paint_side_column(
        ui,
        th,
        rect,
        &Column {
            scope: SidebarScope(scope),
            side,
            width: LogicalPx(rect.width()),
            widgets: &[BayWidget::Toolbar],
            summary: &summary,
            lengths: &[],
            items: Some(&items),
            plugin_alert: 0,
            tools_open: false,
        },
    );
}

/// 정본 View `sidebar-toggle-what-it-does`의 창 둘: 두 사이드바가 켜져 열린 창, Toggle left sidebar로 왼쪽만 접혀
/// 그 탭이 남은 창(오른쪽은 그대로).
fn sidebar_what_it_does(ui: &mut egui::Ui, th: &Theme) {
    let size = egui::vec2(COLLAPSE_W.value(), COLLAPSE_H.value());
    let win = |left, scopes| MainWindow {
        bars: Bars {
            left,
            right: Edge::Open,
            ..Bars::default()
        },
        corners: SIDES_OWN,
        step: "narrow",
        size,
        title_bar: false,
        scopes,
    };
    for (label, left, scopes) in [
        (
            "both sidebars on and open",
            Edge::Open,
            [
                "gallery.bars.commands.pair.left",
                "gallery.bars.commands.pair.right",
                "gallery.bars.commands.pair.top",
                "gallery.bars.commands.pair.bottom",
            ],
        ),
        (
            "Toggle left sidebar collapses the left one, as Collapse does: its reopen tab stays, and the command or the tab opens it again; the right one stays; on is unchanged",
            Edge::Collapsed,
            [
                "gallery.bars.commands.pair_folded.left",
                "gallery.bars.commands.pair_folded.right",
                "gallery.bars.commands.pair_folded.top",
                "gallery.bars.commands.pair_folded.bottom",
            ],
        ),
    ] {
        spec::cluster(ui, th, label, |ui| {
            main_window_with(ui, th, &win(left, scopes), paint_pair);
        });
    }
}

/// 정본 Note: 네 라벨의 네 언어 값, 바 이름(다시 여는 탭의 툴팁), 사이드바 이름(Bars 화면의 변 이름).
fn copy_note() -> String {
    let rows: Vec<String> = BAR_COMMANDS
        .into_iter()
        .map(|field| {
            let key = label_key(field);
            let values: Vec<String> = langs()
                .map(|lang| format!("{lang} “{}”", t_lang(lang, key)))
                .collect();
            format!(
                "{}: {}",
                key.trim_start_matches("settings.keybindings."),
                values.join(" · ")
            )
        })
        .collect();
    format!(
        "Copy — {}. The bar names are the reopen tab's ({}, {}); the sidebar names are the Bars pane's (Left sidebar, Right sidebar).",
        rows.join("; "),
        t("sidebar.show_top_bar_button"),
        t("sidebar.show_bottom_bar_button"),
    )
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Center, |ui| palette(ui, theme));
    view(
        ui,
        theme,
        "bar-toggle-keybindings · Keybindings › General: the four rows, Toggle left sidebar with Ctrl+Shift+B, the other three with no default key (one None slot each)",
        |ui| {
            let width = ui.available_width();
            keybindings_general_crop(ui, theme, width);
        },
    );
    view(
        ui,
        theme,
        "bar-toggle-copy · the labels in en, ko, ja and zh-Hans",
        |ui| copy_table(ui, theme),
    );
    view(
        ui,
        theme,
        "bar-toggle-what-it-does · what the command does to the top bar",
        |ui| what_it_does(ui, theme),
    );
    view(
        ui,
        theme,
        "sidebar-toggle-what-it-does · what Toggle left sidebar does, with both sidebars on: the left one only",
        |ui| sidebar_what_it_does(ui, theme),
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "actions",
                "toggle_top_bar · toggle_bottom_bar · toggle_left_sidebar · toggle_right_sidebar, one per bar",
            ),
            ("sidebars", "one command each · none works both at once"),
            (
                "default key",
                "toggle_left_sidebar: ctrl+shift+b (macOS preset alt+shift+b), from the former toggle_sidebar · the other three: none, in every preset",
            ),
            (
                "Keybindings",
                "General · the label · the key, or one None slot",
            ),
            (
                "palette",
                "the en label less its colon · the keycap of its key, or none · the app's order of commands",
            ),
            (
                "copy",
                "settings.keybindings.toggle_top_bar_label · settings.keybindings.toggle_bottom_bar_label · settings.keybindings.toggle_left_sidebar_label · settings.keybindings.toggle_right_sidebar_label (ui_kits/terminal/bar_commands_copy.js)",
            ),
            (
                "zh-Hans terms",
                "top-bar 顶部栏 · bottom-bar 底部栏 · left-sidebar 左侧边栏 · right-sidebar 右侧边栏 (glossary)",
            ),
            (
                "what it does",
                "collapses an open bar (as Collapse) · the reopen tab stays · the command or the tab opens it again · on unchanged",
            ),
            ("on = false", "the command does nothing"),
        ],
        &[],
    );
    spec::note(ui, theme, &copy_note());
}

#[cfg(test)]
#[path = "tests/layouts_bars_commands_tests.rs"]
mod tests;
