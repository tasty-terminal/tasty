//! 설정 컨트롤 치수 예제 — 단축키 행의 녹화 버튼·행 간격과 드래그 반전 modifier 행을 Mocha·Latte 로 나란히 둔다.
//!
//! 행은 본체 Keybindings › General 서브탭의 실제 필드와 기본 바인딩이다. 드래그 반전 행은 본체처럼
//! 엔트리 끝 구분선 뒤에 둔다. Category switch modifier 는 본체에서 Workspace 서브탭에 있어 이 무대에
//! 넣지 않는다. 행·슬롯·반전 행 그리기는 바인딩 행 예제와 공유한다.

use tasty_settings::KeybindingSettings;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{SettingsRow, settings_label_column, vspace};

use super::super::settings_pages::settings::{L1Layout, l1_band};
use super::super::settings_pages::settings_keybinding_rows::{drag_flip, drag_flip_row, row};
use super::super::settings_pages::settings_task_pipeline::separator_line;
use crate::catalog::modifier_label;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t;

/// 한 테마 프레임의 폭(시안 표본 480).
const WIDTH: LogicalPx = LogicalPx(480.0);

/// General 서브탭에서 이어진 세 필드(본체 순서) — 바인딩 없음, 둘, 하나.
const FIELDS: [&str; 3] = [
    "open_file_picker",
    "toggle_command_palette",
    "toggle_left_sidebar",
];

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let with_zoom =
        |base: Theme| Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom);
    let themes = [
        ("Mocha", with_zoom(tasty_themes::mocha_fallback())),
        ("Latte", with_zoom(crate::host_shell::latte_theme())),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (i, (label, th)) in themes.iter().enumerate() {
            spec::wrap_item(ui, |ui| {
                ui.push_id(i, |ui| frame(ui, th, label));
            });
        }
    });

    spec::meta(
        ui,
        theme,
        &[
            (
                "record button",
                "kb-record-width 140 × kb-record-height 24 · mono caption · surface-raised · 1px border-default",
            ),
            (
                "add (+)",
                "kb-record-add-width 32 × 24 · border only (kb-record-border) · plus icon sm in text-muted",
            ),
            (
                "hover",
                "record · add · None: border → kb-record-border-hover (border-strong) · fill unchanged",
            ),
            (
                "no binding",
                "one None slot · kb-record-width × 24 · border only · kb-record-empty-fg · click records the first binding · no +",
            ),
            ("in-row gap", "space-xs 4"),
            ("row gap", "kb-row-gap 8 · no divider"),
            (
                "drag flip row",
                "Keybindings › General · last row, alone · space-sm · separator · space-xs above · Select field-width-md · caption · options of this OS, default first",
            ),
            (
                "font combo",
                "SearchableSelect · list max font-combo-list-max-height 300 · search field = list − 2 × font-combo-search-inset 4 · font-combo-* alias select-search-* · trigger = Select: select-height 28, closed select-border, open select-border-focus · switch modifier combos are a plain Select",
            ),
            (
                "captions",
                "Category / Tab / Workspace switch modifier rows: no caption · drag flip keeps its caption",
            ),
            ("open Select", "trigger border select-border-focus"),
        ],
        &[
            TokenChip::without_color("kb-record-width", "→ kb-ie-slot-min-width 140"),
            TokenChip::without_color("kb-record-height", "→ kb-ie-slot-height 24"),
            TokenChip::without_color("kb-record-add-width", "→ size-32"),
            TokenChip::new(
                "kb-record-border",
                "→ border-default",
                theme.kb_record_border().to_egui(),
            ),
            TokenChip::new(
                "kb-record-border-hover",
                "→ border-strong",
                theme.kb_record_border_hover().to_egui(),
            ),
            TokenChip::new(
                "kb-record-empty-fg",
                "→ text-muted",
                theme.kb_record_empty_fg().to_egui(),
            ),
            TokenChip::without_color("kb-row-gap", "→ space-sm 8"),
            TokenChip::without_color(
                "font-combo-list-max-height",
                "→ select-search-list-max-height 300",
            ),
            TokenChip::without_color("font-combo-search-inset", "→ select-search-inset 4"),
            TokenChip::new(
                "select-border-focus",
                "open Select",
                theme.select_border_focus().to_egui(),
            ),
        ],
    );

    spec::note(
        ui,
        theme,
        "Rows are the app's General fields with their default bindings. The Category switch \
         modifier lives in the app's Workspace subtab, so the General stage ends with the drag \
         flip row alone.",
    );
}

/// 한 테마의 General 서브탭 — 바인딩 행, 구분선, 드래그 반전 행.
fn frame(ui: &mut egui::Ui, th: &Theme, label: &str) {
    general_frame(
        ui,
        th,
        &format!("{label} · Keybindings › General"),
        &FIELDS,
        true,
    );
}

/// Keybindings › General 서브탭의 `fields` 행(본체 라벨과 기본 바인딩, 바인딩이 없으면 None 슬롯 하나). `flip`이면
/// 본체처럼 엔트리 끝 구분선 뒤에 드래그 반전 행을 둔다.
pub(crate) fn general_frame(
    ui: &mut egui::Ui,
    th: &Theme,
    caption: &str,
    fields: &[&'static str],
    flip: bool,
) {
    let rows = general_row_data(fields);
    kit::frame_card_flat(ui, th, WIDTH, kit::panel_fill(th), |ui| {
        kit::region_sym(ui, th.spacing_lg, th.spacing_md, |ui| {
            ui.spacing_mut().item_spacing.y = th.kb_row_gap().value();
            ui.label(
                egui::RichText::new(caption)
                    .size(th.font_size_caption.value())
                    .color(th.text_muted().to_egui()),
            );
            general_rows(ui, th, &rows, flip);
        });
    });
}

/// General 서브탭의 행 묶음: 라벨 열은 이 묶음의 모든 행(`flip`이면 드래그 반전 행 포함)으로 잰다. 잰 라벨 열 폭을
/// 돌려준다. 행 사이는 호출자가 정한 세로 간격이다.
pub(crate) fn general_rows(
    ui: &mut egui::Ui,
    th: &Theme,
    rows: &[(String, Vec<String>)],
    flip: bool,
) -> LogicalPx {
    let flip_row = drag_flip_row();
    let measured: Vec<SettingsRow<'_>> = rows
        .iter()
        .map(|(label, _)| SettingsRow::new(label))
        .chain(flip.then_some(flip_row))
        .collect();
    let col = settings_label_column(ui, th, &measured);
    for (i, (label, bindings)) in rows.iter().enumerate() {
        let bindings: Vec<&str> = bindings.iter().map(String::as_str).collect();
        ui.push_id(i, |ui| row(ui, th, col, label, None, &bindings));
    }
    if flip {
        vspace(ui, th.spacing_sm);
        separator_line(ui, th);
        vspace(ui, th.spacing_xs);
        drag_flip(ui, th, col, flip_row);
    }
    col
}

/// 본체 라벨과 기본 바인딩(없으면 빈 목록, 그리면 None 슬롯 하나)으로 만든 General 행.
pub(crate) fn general_row_data(fields: &[&'static str]) -> Vec<(String, Vec<String>)> {
    let defaults = KeybindingSettings::default();
    fields
        .iter()
        .map(|field| {
            let label_key = KeybindingSettings::binding_fields()
                .find(|(id, _)| id == field)
                .map_or(*field, |(_, key)| *key);
            let bindings = defaults
                .get_bindings(field)
                .unwrap_or_default()
                .iter()
                .map(|combo| modifier_label(combo))
                .collect();
            (t(label_key).to_string(), bindings)
        })
        .collect()
}

/// 정본 `KeybindingsCrop`의 높이(primitive `size-320`).
const CROP_H: LogicalPx = LogicalPx(320.0);

/// 정본 `KeybindingsCrop`의 General 행: 정본 키트가 Keybindings › General에 둔 세 행과 바·사이드바 명령 넷.
pub(crate) const CROP_FIELDS: [&str; 7] = [
    "new_workspace",
    "toggle_settings",
    "toggle_command_palette",
    "toggle_top_bar",
    "toggle_bottom_bar",
    "toggle_left_sidebar",
    "toggle_right_sidebar",
];

/// Keybindings L2의 마지막 항목까지 보이는 높이.
const WHOLE_L2_H: LogicalPx = LogicalPx(480.0);

/// Keybindings L2 항목(Windows·Linux). 정본처럼 Import / Export 위에만 구분선이 선다.
const KB_L2: [&str; 12] = [
    "settings.keybindings.subtab.general",
    "settings.keybindings.subtab.workspace",
    "settings.keybindings.subtab.pane",
    "settings.keybindings.subtab.tab",
    "settings.keybindings.subtab.surface",
    "settings.keybindings.subtab.clipboard",
    "settings.keybindings.subtab.zoom",
    "settings.keybindings.subtab.explorer",
    "settings.keybindings.subtab.scripts",
    "settings.keybindings.subtab.preset",
    "settings.keybindings.subtab.plugins",
    "settings.keybindings.subtab.import_export",
];

/// 자른 General 화면에서 그린 사각형. 시험만 읽는다.
#[cfg_attr(not(test), allow(dead_code))] // 이유: 그린 사각형은 시험만 읽고 표본 그리기는 버린다
#[derive(Debug, Clone, Copy)]
pub(crate) struct GeneralCrop {
    /// 자른 칸.
    pub(crate) crop: egui::Rect,
    /// L2 사이드바.
    pub(crate) l2: egui::Rect,
    /// 콘텐츠 열(안쪽 여백 안).
    pub(crate) content: egui::Rect,
    /// 콘텐츠 행 전부로 잰 라벨 열 폭.
    pub(crate) col: LogicalPx,
}

/// 정본 `KeybindingsCrop`: 설정 창(Windows 틀, 그림자 없음)을 Keybindings › General로 열어 위에서 `size-320` 높이로
/// 자른 칸. 칸 폭(`crop_w`)이 창 폭보다 좁으면 오른쪽이 잘린다. L1 띠·L2 목록·콘텐츠는 제품 창의 토큰
/// (`settings-l1-height`, `settings-sidebar-width`, 콘텐츠 여백 `space-lg`, 최대 폭 `settings-content-max-width`)이고
/// 행 라벨 열은 이 화면의 모든 행으로 잰다.
pub(crate) fn keybindings_general_crop(ui: &mut egui::Ui, th: &Theme, crop_w: f32) -> GeneralCrop {
    let l2 = keybindings_l2();
    let mut col = LogicalPx(0.0);
    let (crop, l2, content) = window_crop(ui, th, crop_w, CROP_H, 3, &l2, 0, false, |rows_ui| {
        rows_ui.spacing_mut().item_spacing.y = th.kb_row_gap().value();
        col = general_rows(rows_ui, th, &general_row_data(&CROP_FIELDS), false);
    });
    GeneralCrop {
        crop,
        l2,
        content,
        col,
    }
}

fn keybindings_l2() -> Vec<(&'static str, bool)> {
    KB_L2
        .iter()
        .map(|key| (t(key), *key == "settings.keybindings.subtab.import_export"))
        .collect()
}

/// 설정 창을 Keybindings의 마지막 항목 Import / Export로 연 칸. 콘텐츠는 여백까지 `body`가 그린다.
pub(crate) fn keybindings_share_window(
    ui: &mut egui::Ui,
    th: &Theme,
    crop_w: f32,
    body: impl FnOnce(&mut egui::Ui),
) {
    let (l2, last) = (keybindings_l2(), KB_L2.len() - 1);
    window_crop(ui, th, crop_w, WHOLE_L2_H, 3, &l2, last, true, body);
}

/// 정본 `WindowCrop`의 Bars 높이(primitive `size-480`).
const APPEARANCE_CROP_H: LogicalPx = LogicalPx(480.0);

/// Appearance L2 항목(앱 `build_appearance_sections`의 고정 항목 순서).
const APPEARANCE_L2: [&str; 9] = [
    "settings.appearance.subtab.theme",
    "settings.appearance.subtab.colors",
    "settings.appearance.subtab.general",
    "settings.appearance.subtab.display",
    "settings.appearance.subtab.bars",
    "settings.appearance.subtab.toolbars",
    "settings.appearance.subtab.tasty",
    "settings.appearance.subtab.terminal",
    "settings.appearance.subtab.explorer",
];

/// 정본 `WindowCrop`: 설정 창을 Appearance의 `selected` 섹션으로 열어 위에서 자른 칸. 콘텐츠는 `body`가 그린다.
pub(crate) fn appearance_crop(
    ui: &mut egui::Ui,
    th: &Theme,
    crop_w: f32,
    selected: &str,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    appearance_crop_to(ui, th, crop_w, APPEARANCE_CROP_H, selected, body)
}

/// [`appearance_crop`]를 `crop_h` 높이로 자른다.
pub(crate) fn appearance_crop_to(
    ui: &mut egui::Ui,
    th: &Theme,
    crop_w: f32,
    crop_h: LogicalPx,
    selected: &str,
    body: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    let l2: Vec<(&str, bool)> = APPEARANCE_L2.iter().map(|key| (t(key), false)).collect();
    let at = APPEARANCE_L2
        .iter()
        .position(|key| *key == selected)
        .unwrap_or(0);
    window_crop(ui, th, crop_w, crop_h, 2, &l2, at, false, body).2
}

/// 설정 창(Windows 틀, 그림자 없음)을 L1 `l1_active`·L2 `l2_selected`로 열어 위에서 `crop_h` 높이로 자른 칸. 칸 폭
/// (`crop_w`)이 창 폭보다 좁으면 오른쪽이 잘린다. L2 항목은 (라벨, 그 위에 구분선)이다. `full_bleed`면 콘텐츠에 여백과 최대 폭을 두지 않는다. 돌려주는 값은 (칸, L2, 콘텐츠
/// 열)이다.
#[allow(clippy::too_many_arguments)] // 이유: 자를 높이와 두 단 탭의 선택을 한 번에 받아야 두 표본이 같은 틀을 쓴다
fn window_crop(
    ui: &mut egui::Ui,
    th: &Theme,
    crop_w: f32,
    crop_h: LogicalPx,
    l1_active: usize,
    l2_items: &[(&str, bool)],
    l2_selected: usize,
    full_bleed: bool,
    body: impl FnOnce(&mut egui::Ui),
) -> (egui::Rect, egui::Rect, egui::Rect) {
    let bw = th.border_width.value();
    let window_w = th.settings_window_width.value();
    let (crop, _) = ui.allocate_exact_size(
        egui::vec2(crop_w.min(window_w), crop_h.value()),
        egui::Sense::hover(),
    );
    let window = egui::Rect::from_min_size(
        crop.min,
        egui::vec2(window_w, th.settings_window_height.value()),
    );
    let radius = th.corner_radius.value();
    let clip = crop.intersect(ui.clip_rect());
    let painter = ui.painter_at(crop).with_clip_rect(clip);
    painter.rect_filled(window, radius, th.bg_panel().to_egui());
    let frame_body = window.shrink(bw);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(frame_body)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.set_clip_rect(clip);
    inner.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let tabs = [
        t("settings.tab.general"),
        t("settings.tab.terminal"),
        t("settings.tab.appearance"),
        t("settings.tab.keybindings"),
        t("settings.tab.file_handler"),
        t("settings.tab.misc"),
        t("settings.tab.plugin"),
    ];
    l1_band(
        &mut inner,
        th,
        th.settings_l1_height - th.border_width,
        &L1Layout {
            title: t("settings.window.title"),
            tabs: &tabs,
            active: l1_active,
            tab_pad_x: th.spacing_md,
            divider_margin_l: th.spacing_sm,
        },
    );
    let (line, _) =
        inner.allocate_exact_size(egui::vec2(frame_body.width(), bw), egui::Sense::hover());
    let stroke = egui::Stroke::new(bw, th.separator.to_egui_premultiplied());
    let p = inner.painter();
    p.rect_filled(line, 0.0, th.bg_sidebar().to_egui());
    p.hline(line.x_range(), line.center().y, stroke);

    let mid =
        egui::Rect::from_min_max(egui::pos2(frame_body.left(), line.bottom()), frame_body.max);
    let l2 = egui::Rect::from_min_size(
        mid.min,
        egui::vec2(th.settings_sidebar_width().value(), mid.height()),
    );
    l2_column(&mut inner, th, l2, clip, l2_items, l2_selected);
    let mut content = egui::Rect::from_min_max(egui::pos2(l2.right(), mid.top()), mid.max);
    if !full_bleed {
        content = content.shrink(th.spacing_lg.value());
        let width = content.width().min(th.settings_content_max_width().value());
        content = egui::Rect::from_min_size(content.min, egui::vec2(width, content.height()));
    }
    let mut rows_ui = inner.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    rows_ui.set_clip_rect(clip);
    body(&mut rows_ui);
    painter.rect_stroke(
        window,
        radius,
        egui::Stroke::new(bw, th.border_frame().to_egui()),
        egui::StrokeKind::Inside,
    );
    (crop, l2, content)
}

/// L2 separator — jsx `height: border-width · background: separator · margin: space-sm space-sm`.
fn l2_separator(ui: &mut egui::Ui, theme: &Theme) {
    let m = theme.spacing_sm.value();
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(w, theme.border_width.value() + m * 2.0),
        egui::Sense::hover(),
    );
    ui.painter().hline(
        (rect.left() + m)..=(rect.right() - m),
        rect.center().y,
        egui::Stroke::new(
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );
}

/// L2 한 행 — 본체 `sidebar_row` 와 같은 치수(padding space-xs/space-sm, radius-sm).
fn l2_row(ui: &mut egui::Ui, theme: &Theme, label: &str, active: bool) {
    let h = theme.font_size_body.value() + theme.spacing_xs.value() * 2.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    if active {
        ui.painter().rect_filled(
            rect,
            theme.corner_radius_sm.value(),
            theme.surface_active().to_egui(),
        );
    }
    let fg = if active {
        theme.text_on_active()
    } else {
        theme.text_muted()
    };
    ui.painter().text(
        egui::pos2(rect.left() + theme.spacing_sm.value(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(theme.font_size_body.value()),
        fg.to_egui(),
    );
}

fn l2_column(
    ui: &mut egui::Ui,
    th: &Theme,
    l2: egui::Rect,
    clip: egui::Rect,
    items: &[(&str, bool)],
    selected: usize,
) {
    let bw = th.border_width.value();
    let stroke = egui::Stroke::new(bw, th.separator.to_egui_premultiplied());
    let painter = ui.painter().with_clip_rect(clip);
    painter.rect_filled(l2, 0.0, th.bg_sidebar().to_egui());
    painter.vline(l2.right() - bw / 2.0, l2.y_range(), stroke);
    let mut col = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                l2.min,
                egui::pos2(l2.right() - bw, l2.bottom()),
            ))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    col.set_clip_rect(clip);
    col.spacing_mut().item_spacing = egui::Vec2::ZERO;
    kit::region_sym(&mut col, th.spacing_sm, th.spacing_sm, |ui| {
        let mut filter = String::new();
        tasty_ui_widgets::Input::new()
            .placeholder(t("settings.filter.sections"))
            .icon(&|ui, rect, c| {
                crate::catalog::icons::SEARCH
                    .image(rect.height(), c)
                    .paint_at(ui, rect)
            })
            .show(ui, th, &mut filter);
    });
    kit::hsep(&mut col, th);
    kit::region_sym(&mut col, th.spacing_sm, th.spacing_sm, |ui| {
        for (i, (label, separated)) in items.iter().enumerate() {
            if *separated {
                l2_separator(ui, th);
            }
            l2_row(ui, th, label, i == selected);
        }
    });
}
