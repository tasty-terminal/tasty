//! Toolbars 섹션(정본 `settings_bars.jsx` `ToolbarsPane`·`ToolbarPreview`): Toolbar Select, 미리보기, 항목 행, Add item.
//!
//! 미리보기는 그 도구 모음이 선 바가 그리는 모양 그대로다: 사이드바면 그 폭 단계로 세로, 상·하 바면 가로. UI 배율 1로
//! 그리고 포인터와 키를 받지 않는다(입력을 받지 않는 층). Add item에는 앱 항목만 있다. 앱이 모르는
//! 항목 id는 미리보기와 행 모두 `unknownItem` 글리프로 보이고 행 조작은 저장 목록 위치로 한다.

use std::collections::BTreeMap;

use tasty_settings::{APP_TOOLBAR_ITEMS, BarEdge, BarsSettings};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, IconButton, SettingsRow, TagVariant, TooltipPlacement,
    settings_label_column,
};

use super::menu::{self, MenuEntry, MenuOutcome, MenuPanelProps};
use super::{BarsCopy, edge_name, toolbar_name};
use crate::{ItemLabels, ToolbarItemSpec, WorkAreaSide, app_item_spec, toolbar_item_specs};

/// 섹션이 그리는 놓인 도구 모음과 그 항목.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarsView {
    /// 놓인 도구 모음과 그 변, 번호 순서(꺼진 바에 놓인 것 포함).
    pub places: Vec<(i32, BarEdge)>,
    /// 놓인 도구 모음의 항목 id(저장 목록 그대로, 모르는 id 포함).
    pub items: BTreeMap<i32, Vec<String>>,
    /// 왼쪽·오른쪽 사이드바의 폭 단계 이름.
    pub left_width: String,
    pub right_width: String,
}

impl ToolbarsView {
    /// 설정 값을 해석 함수로 읽은 값.
    pub fn from_settings(bars: &BarsSettings) -> Self {
        let resolved = bars.resolve();
        let places = resolved.placed_toolbars();
        let items = places
            .iter()
            .map(|(n, _)| (*n, resolved.items(*n).to_vec()))
            .collect();
        Self {
            places,
            items,
            left_width: bars.left.width.clone(),
            right_width: bars.right.width.clone(),
        }
    }

    /// 도구 모음 `n`의 항목.
    pub fn items(&self, n: i32) -> &[String] {
        self.items.get(&n).map_or(&[], Vec::as_slice)
    }

    /// 사이드바의 폭 단계 이름.
    fn width(&self, edge: BarEdge) -> &str {
        match edge {
            BarEdge::Right => &self.right_width,
            _ => &self.left_width,
        }
    }

    /// `pick`이 놓인 도구 모음이면 그것, 아니면 첫 번호(정본 `nums.includes(pick) ? pick : nums[0]`).
    pub fn chosen(&self, pick: Option<i32>) -> Option<(i32, BarEdge)> {
        pick.and_then(|n| self.places.iter().find(|(k, _)| *k == n).copied())
            .or_else(|| self.places.first().copied())
    }
}

/// Toolbars 섹션의 창 상태. 초안이 아니다: Cancel·창 닫기가 버리고, 섹션 전환은 메뉴만 버린다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolbarsPaneState {
    /// 고른 도구 모음 번호. 없거나 사라졌으면 첫 번호다.
    pub toolbar: Option<i32>,
    /// Add item 메뉴가 열렸으면 그 안의 활성 항목 위치.
    pub menu: Option<Option<usize>>,
    /// 다음 패스에 Add item에 포커스를 준다.
    pub focus_add: bool,
}

impl ToolbarsPaneState {
    /// 열린 메뉴와 줄 포커스를 버린다. 고른 도구 모음은 남긴다.
    pub fn drop_editing(&mut self) {
        self.menu = None;
        self.focus_add = false;
    }
}

/// 갤러리가 한 상태를 고정으로 그릴 때 주는 값. 기본값이면 본체처럼 입력을 따른다.
#[derive(Debug, Clone, Default)]
pub struct ToolbarsFrame<'a> {
    /// 처음 고른 도구 모음(정본 `toolbar`).
    pub toolbar: Option<i32>,
    /// Add item 메뉴를 열어 둔다.
    pub add_open: bool,
    /// 이유 툴팁을 열어 둘 메뉴 항목의 열쇠.
    pub tip: Option<&'a str>,
    /// Add item에 포커스 모양을 고정한다.
    pub focus_add: bool,
    /// 툴팁(id 전체)을 열어 둘 모르는 항목의 id.
    pub id_tip: Option<&'a str>,
}

impl ToolbarsFrame<'_> {
    fn pinned(&self) -> bool {
        self.toolbar.is_some() || self.add_open || self.focus_add || self.id_tip.is_some()
    }
}

/// 섹션의 입력.
pub struct ToolbarsPaneProps<'a> {
    pub view: &'a ToolbarsView,
    pub copy: BarsCopy<'a>,
    /// 문구 언어(머리글 `font-label`).
    pub lang: &'a str,
    pub frame: ToolbarsFrame<'a>,
}

/// 섹션이 돌려주는 조작. `n`은 그 조작의 도구 모음, `row`는 저장 목록의 위치다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolbarsAction {
    Swap { n: i32, row: usize, with: usize },
    Remove { n: i32, row: usize },
    Add { n: i32, id: &'static str },
}

/// 바가 선 변에서 본 작업 영역 방향.
fn work_area(edge: BarEdge) -> WorkAreaSide {
    match edge {
        BarEdge::Left => WorkAreaSide::Right,
        BarEdge::Right => WorkAreaSide::Left,
        BarEdge::Top => WorkAreaSide::Below,
        BarEdge::Bottom => WorkAreaSide::Above,
    }
}

/// 앱 항목 이름(앱 문구 키).
struct Names {
    tools: String,
    plugins: String,
    accounts: String,
    settings: String,
    collapse: String,
}

impl Names {
    fn new(copy: BarsCopy<'_>) -> Self {
        Self {
            tools: copy("sidebar.tools_button"),
            plugins: copy("button.plugins"),
            accounts: copy("accounts_window.title"),
            settings: copy("button.settings"),
            collapse: copy("sidebar.collapse_button"),
        }
    }

    fn labels(&self) -> ItemLabels<'_> {
        ItemLabels {
            tools: &self.tools,
            plugins: &self.plugins,
            accounts: &self.accounts,
            settings: &self.settings,
            collapse: &self.collapse,
        }
    }
}

/// Add item 항목: 앱 항목 다섯. 이 도구 모음에 이미 있으면 비활성이고 이유를 보인다.
pub(super) fn add_entries(
    copy: BarsCopy<'_>,
    side: BarEdge,
    items: &[String],
) -> Vec<(MenuEntry, &'static str)> {
    let names = Names::new(copy);
    let labels = names.labels();
    APP_TOOLBAR_ITEMS
        .iter()
        .filter_map(|id| {
            let spec = app_item_spec(id, work_area(side), 0, &labels)?;
            let reason = items
                .iter()
                .any(|x| x == id)
                .then(|| copy("settings.toolbars.reason_in_toolbar"));
            Some((
                MenuEntry {
                    key: id.to_string(),
                    label: spec.label.to_string(),
                    icon: Some(spec.icon),
                    dot: false,
                    reason,
                },
                *id,
            ))
        })
        .collect()
}

/// 고른 도구 모음의 Select 항목: "Toolbar N · 바 이름".
pub fn toolbar_options(copy: BarsCopy<'_>, view: &ToolbarsView) -> Vec<String> {
    view.places
        .iter()
        .map(|(n, edge)| format!("{} · {}", toolbar_name(copy, n), edge_name(copy, *edge)))
        .collect()
}

/// `font-label` micro 대문자 머리글(정본 `Mono`).
fn mono_heading(ui: &mut egui::Ui, th: &Theme, lang: &str, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(th.font_size_micro.value())
            .family(tasty_ui_widgets::label_font_family_for(lang))
            .extra_letter_spacing(th.letter_spacing_caps(th.font_size_micro).value())
            .color(th.text_muted()),
    );
}

/// 미리보기의 바 안쪽 크기(UI 배율 1 Theme `one`): 세로는 사이드바 폭 단계 × 항목 길이, 가로는 바 높이 × 내용 폭
/// (최소 `bars-toolbar-preview-min-width`).
fn preview_size(
    ui: &egui::Ui,
    one: &Theme,
    side: BarEdge,
    width_step: &str,
    items: &[ToolbarItemSpec<'_>],
) -> egui::Vec2 {
    if side.down() {
        let width = match width_step {
            "narrow" => one.sidebar_width_narrow(),
            "wide" => one.sidebar_width_wide(),
            _ => one.sidebar_width_medium(),
        };
        let length = if items.is_empty() {
            0.0
        } else {
            crate::widgets::toolbar::spec_length(one, items).value()
        };
        egui::vec2(width.value(), length)
    } else {
        egui::vec2(
            crate::bar::preview_across_width(ui, one, items)
                .max(one.bars_toolbar_preview_min_width().value()),
            one.band_height().value(),
        )
    }
}

/// 미리보기(정본 `ToolbarPreview`): `border-default` 테두리 안의 바 하나에 도구 모음 하나. 그림이라 입력을 받지 않는
/// 층(`interactable(false)`)에 그려 hover·누름·툴팁이 없고, 앵커도 적지 않는다. 섹션 폭보다 넓으면 잘린다.
fn draw_preview(
    ui: &mut egui::Ui,
    th: &Theme,
    side: BarEdge,
    width_step: &str,
    items: &[ToolbarItemSpec<'_>],
) {
    let one = Theme::with_colors_and_zoom(th.to_colors(), th.is_light, 1.0);
    // 입력을 받지 않는 층도 egui 적중 검사에는 든다. 항목 모양을 쉼으로 고정해 hover·누름 바탕을 그리지 않는다.
    let rested: Vec<ToolbarItemSpec<'_>> = items
        .iter()
        .map(|item| ToolbarItemSpec {
            look: Some(item.look.unwrap_or(crate::ItemLook::Rest)),
            ..*item
        })
        .collect();
    let items = rested.as_slice();
    let border = th.border_width.value();
    let inner = preview_size(ui, &one, side, width_step, items);
    let outer = inner + egui::Vec2::splat(border * 2.0);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(outer.x.min(ui.available_width()), outer.y),
        egui::Sense::hover(),
    );
    let radius = th.corner_radius.value();
    ui.painter()
        .rect_filled(rect, radius, one.bg_sidebar().to_egui());
    let bar = egui::Rect::from_min_size(rect.min + egui::Vec2::splat(border), inner);
    let clip = rect.shrink(border).intersect(ui.clip_rect());
    if clip.is_positive() {
        egui::Area::new(ui.scope_id().with("toolbar-preview"))
            .order(egui::Order::Middle)
            .fixed_pos(bar.min)
            .constrain(false)
            .interactable(false)
            .show(ui.ctx(), |area| {
                area.set_clip_rect(clip);
                let layout = if side.down() {
                    egui::Layout::top_down(egui::Align::Min)
                } else {
                    egui::Layout::left_to_right(egui::Align::Center)
                };
                area.scope_builder(egui::UiBuilder::new().max_rect(bar).layout(layout), |ui| {
                    ui.set_min_size(inner);
                    if side.down() {
                        crate::widgets::toolbar::draw_preview(ui, &one, work_area(side), items);
                    } else {
                        crate::bar::draw_preview_across(ui, &one, items);
                    }
                });
            });
    }
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(border, th.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
}

fn icon_button(
    ui: &mut egui::Ui,
    th: &Theme,
    icon: tasty_icons::Icon,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let paint = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        icon.image(r.width(), c).paint_at(ui, r);
    };
    let response = IconButton::new()
        .size(ControlSize::Sm)
        .enabled(enabled)
        .show(ui, th, &paint);
    tasty_ui_widgets::hover_tooltip_toward(ui, th, &response, tip, TooltipPlacement::Top);
    response
}

/// 항목 행 하나(정본 Toolbars 행): 번호, 아이콘, 이름(드롭다운이면 Menu Tag), 위, 아래, 지우기. 앱이 모르는 id는
/// `unknownItem` 글리프와 적힌 그대로의 id(mono, 한 줄, 말줄임)이고 이름의 툴팁이 id 전체다.
#[allow(clippy::too_many_arguments)] // 이유: 행 하나가 정본 행의 칸(번호·항목·개수·도구 모음)을 그대로 받는다
fn draw_item_row(
    ui: &mut egui::Ui,
    th: &Theme,
    copy: BarsCopy<'_>,
    n: i32,
    index: usize,
    count: usize,
    spec: &ToolbarItemSpec<'_>,
    id_tip: bool,
) -> Option<ToolbarsAction> {
    let mut action = None;
    let gap = th.spacing_sm.value();
    let row_h = th.settings_row_min_height().value();
    let icon_w = th.icon_glyph_size_sm.value();
    let button = ControlSize::Sm.height(th);
    let caption = egui::FontId::monospace(th.font_size_caption.value());
    let row = ui.horizontal(|ui| {
        ui.set_min_height(row_h);
        ui.spacing_mut().item_spacing.x = gap;
        let (index_rect, _) = ui.allocate_exact_size(
            egui::vec2(th.spacing_lg.value(), row_h),
            egui::Sense::hover(),
        );
        ui.painter().text(
            egui::pos2(index_rect.left(), index_rect.center().y),
            egui::Align2::LEFT_CENTER,
            (index + 1).to_string(),
            caption,
            th.text_muted().to_egui(),
        );
        let (icon_rect, _) =
            ui.allocate_exact_size(egui::vec2(icon_w, row_h), egui::Sense::hover());
        let glyph = egui::Rect::from_center_size(icon_rect.center(), egui::vec2(icon_w, icon_w));
        spec.icon
            .image(icon_w, th.text_secondary().to_egui())
            .paint_at(ui, glyph);
        let name_w = (ui.available_width() - (gap + button) * 3.0).max(0.0);
        ui.allocate_ui_with_layout(
            egui::vec2(name_w, row_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(name_w, row_h));
                let font = if spec.unknown {
                    egui::FontId::monospace(th.font_size_body.value())
                } else {
                    egui::FontId::proportional(th.font_size_body.value())
                };
                let name = spec.label;
                let ink = th.text_secondary().to_egui();
                let mut job = egui::text::LayoutJob::single_section(
                    name.to_string(),
                    egui::TextFormat::simple(font, ink),
                );
                let tag_room = if spec.dropdown {
                    ui.available_width() / 2.0
                } else {
                    0.0
                };
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    (ui.available_width() - tag_room).max(0.0),
                );
                let galley = ui.painter().layout_job(job);
                let (text_rect, text) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
                ui.painter().galley(text_rect.min, galley, ink);
                if spec.unknown {
                    if id_tip && ui.is_rect_visible(text_rect) {
                        tasty_ui_widgets::Tooltip::new(name)
                            .placement(TooltipPlacement::Top)
                            .id_source(("toolbars-id-tip", n, index))
                            .show(ui, th, text_rect);
                    } else {
                        tasty_ui_widgets::hover_tooltip_toward(
                            ui,
                            th,
                            &text,
                            name,
                            TooltipPlacement::Top,
                        );
                    }
                }
                if spec.dropdown {
                    tasty_ui_widgets::tag(
                        ui,
                        th,
                        &copy("settings.toolbars.kind_menu"),
                        TagVariant::Default,
                        false,
                    );
                }
            },
        );
        if icon_button(
            ui,
            th,
            tasty_icons::CHEVRON_UP,
            &copy("settings.bars.move_up"),
            index > 0,
        )
        .clicked()
        {
            action = Some(ToolbarsAction::Swap {
                n,
                row: index,
                with: index - 1,
            });
        }
        if icon_button(
            ui,
            th,
            tasty_icons::CHEVRON_DOWN,
            &copy("settings.bars.move_down"),
            index + 1 < count,
        )
        .clicked()
        {
            action = Some(ToolbarsAction::Swap {
                n,
                row: index,
                with: index + 1,
            });
        }
        if icon_button(
            ui,
            th,
            tasty_icons::CLOSE,
            &copy("settings.bars.remove"),
            true,
        )
        .clicked()
        {
            action = Some(ToolbarsAction::Remove { n, row: index });
        }
    });
    let rect = row.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - th.border_width.value() / 2.0,
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
    action
}

/// 섹션을 그리고 사용자 조작을 돌려준다. 고른 도구 모음·메뉴는 `state`에 남긴다. 갤러리 프레임(`props.frame`)이
/// 상태를 고정하면 `state`를 읽지도 쓰지도 않는다.
pub fn draw_toolbars_pane(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &ToolbarsPaneProps<'_>,
    state: &mut ToolbarsPaneState,
) -> Vec<ToolbarsAction> {
    let frame = &props.frame;
    let pinned = frame.pinned();
    let copy = props.copy;
    let view = props.view;
    let mut actions = Vec::new();
    ui.spacing_mut().item_spacing.y = th.settings_row_gap().value();
    let pick = if pinned { frame.toolbar } else { state.toolbar };
    let Some((n, side)) = view.chosen(pick) else {
        if !pinned {
            state.drop_editing();
        }
        tasty_ui_widgets::settings_row_caption(ui, th, &copy("settings.toolbars.no_toolbars"));
        return actions;
    };
    let items = view.items(n);
    let add = add_entries(copy, side, items);
    let entries: Vec<MenuEntry> = add.iter().map(|(e, _)| e.clone()).collect();
    let open = if pinned {
        frame.add_open
    } else {
        state.menu.is_some()
    };
    let mut active = if pinned {
        menu::first_enabled(&entries)
    } else {
        state.menu.flatten()
    };
    // 메뉴가 열린 동안 키는 메뉴가 받는다(버튼보다 먼저 읽어 Enter·Space가 버튼을 다시 누르지 않게).
    let mut outcome = if !pinned && open {
        menu::menu_keys(ui, &entries, &mut active)
    } else {
        None
    };

    // Toolbar Select.
    let toolbar_label = copy("settings.toolbars.toolbar");
    let toolbar_row = SettingsRow::new(&toolbar_label);
    let col = settings_label_column(ui, th, [&toolbar_row]);
    let options = toolbar_options(copy, view);
    let option_refs: Vec<&str> = options.iter().map(String::as_str).collect();
    let mut chosen = view.places.iter().position(|(k, _)| *k == n).unwrap_or(0);
    let before = chosen;
    toolbar_row.show(ui, th, col, |ui| {
        tasty_ui_widgets::select(
            ui,
            th,
            "toolbars-toolbar",
            &mut chosen,
            &option_refs,
            th.field_width_lg.value(),
            true,
        );
    });
    if !pinned && chosen != before {
        state.toolbar = view.places.get(chosen).map(|(k, _)| *k);
        state.drop_editing();
    }

    mono_heading(ui, th, props.lang, &copy("settings.toolbars.preview"));
    let names = Names::new(copy);
    let labels = names.labels();
    let specs = toolbar_item_specs(items, work_area(side), 0, &labels);
    draw_preview(ui, th, side, view.width(side), &specs);

    mono_heading(ui, th, props.lang, &copy("settings.toolbars.items"));
    if items.is_empty() {
        tasty_ui_widgets::settings_row_caption(ui, th, &copy("settings.toolbars.no_items"));
    } else {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, (id, spec)) in items.iter().zip(&specs).enumerate() {
                let id_tip = frame.id_tip == Some(id.as_str());
                let action = ui
                    .push_id(("toolbar-item", n, id.as_str()), |ui| {
                        draw_item_row(ui, th, copy, n, i, items.len(), spec, id_tip)
                    })
                    .inner;
                actions.extend(action);
            }
        });
    }

    let plus = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        tasty_icons::PLUS.image(r.width(), c).paint_at(ui, r);
    };
    let chevron = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        tasty_icons::CHEVRON_DOWN
            .image(r.width(), c)
            .paint_at(ui, r);
    };
    let add_label = copy("settings.toolbars.add_item");
    let add_button = |ui: &mut egui::Ui| {
        Button::new(&add_label)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .leading_icon(&plus)
            .trailing_icon(&chevron)
            .request_focus(!pinned && state.focus_add)
            .show(ui, th)
    };
    let add_button = if frame.focus_add {
        tasty_ui_widgets::pinned_focus(ui, add_button)
    } else {
        add_button(ui)
    };
    if !pinned {
        state.focus_add = false;
        let clicked = add_button.clicked();
        if clicked {
            state.menu = if state.menu.is_some() {
                None
            } else {
                Some(None)
            };
        }
        menu::hold_button_focus(
            ui,
            add_button.id,
            state.menu.is_some(),
            clicked && state.menu.is_some(),
        );
    }

    // 키로 닫힘이 정해진 패스에는 그리지 않는다. 그리면 닫힐 패널 틀이 Tab의 포커스를 받는다.
    if open
        && !entries.is_empty()
        && outcome.is_none()
        && (!pinned || ui.is_rect_visible(add_button.rect))
    {
        let panel = MenuPanelProps {
            id: ui.scope_id().with("toolbars-menu"),
            anchor: add_button.rect,
            align_end: false,
            entries: &entries,
            active,
            tip: frame.tip,
            inert: pinned,
        };
        let (picked, entered, panel_rect) = menu::draw_menu_panel(ui, th, &panel);
        if !pinned {
            if entered.is_some() {
                active = entered;
            }
            if let Some(i) = picked {
                outcome = Some(MenuOutcome::Pick(i));
            }
            if outcome.is_none() && menu::pressed_outside(ui, panel_rect, add_button.rect) {
                outcome = Some(MenuOutcome::Close { refocus: false });
            }
        }
    }
    if pinned {
        return actions;
    }
    match outcome {
        Some(MenuOutcome::Pick(i)) => {
            if let Some((_, id)) = add.get(i) {
                actions.push(ToolbarsAction::Add { n, id });
            }
            state.menu = None;
            state.focus_add = true;
        }
        Some(MenuOutcome::Close { refocus }) => {
            state.menu = None;
            state.focus_add = refocus;
        }
        None => {
            if state.menu.is_some() {
                state.menu = Some(active);
            }
        }
    }
    actions
}

#[cfg(test)]
#[path = "tests/toolbars_tests.rs"]
mod tests;
