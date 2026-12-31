//! 첫 실행 마법사의 플러그인 단계: 공식 플러그인을 골라 또는 모두 한 번에 설치한다.
//! 전체에 일어나는 일(버전 경고·받기·OS 인증)은 마법사 판의 고정 띠가 보이고, 여기서는 목록과 행별 상태만 그린다.

use egui::{Align, Layout, Rect, Sense, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

use crate::controls::toggle::{checkbox, checkbox_mixed};
use crate::hub::hub_list::{caption, hub_rule, text_width};
use crate::plugins::auth_status::{PluginStatus, StatusTone, plugin_needs_confirm, plugin_status};
use crate::tokens::{SIZE_120, STRUCT_GAP_2};
use crate::{
    Button, ButtonVariant, CenterState, ControlSize, Ground, Spinner, TagVariant, tag, tag_width,
};

/// 행 왼쪽 표식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupPluginMark {
    /// 고를 수 있다. 작업이 도는 동안에는 고른 그대로 꺼진다.
    Choice {
        checked: bool,
        enabled: bool,
    },
    /// 고른 채로 고정돼 바꿀 수 없다. Tasty에 동봉된 플러그인이다.
    Fixed,
    /// 받는 중이다.
    Running,
    /// 받았거나 설치돼 있다.
    Done,
    /// 설치하지 못했다. 행의 설명 자리에 이유가 놓인다.
    LeftOut,
    None,
}

pub struct SetupPluginRow<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub id_only: bool,
    /// 비었으면 그리지 않는다.
    pub version: &'a str,
    pub tag: Option<&'a str>,
    /// 한 줄 설명. [`SetupPluginMark::LeftOut`]이면 설치하지 못한 이유다.
    pub detail: &'a str,
    /// 대상 Tasty 판이 다르다는 경고.
    pub warning: Option<&'a str>,
    pub mark: SetupPluginMark,
}

/// 목록 위의 전체 선택과 고른 수.
pub struct SetupPluginsAll<'a> {
    pub label: &'a str,
    pub count: &'a str,
    pub checked: bool,
    pub mixed: bool,
}

pub struct SetupGetAll<'a> {
    pub label: &'a str,
    pub note: &'a str,
}

pub enum SetupPluginsContent<'a> {
    Closed {
        intro: &'a str,
        show: &'a str,
        get_all: Option<SetupGetAll<'a>>,
    },
    Loading {
        title: &'a str,
    },
    Empty {
        title: &'a str,
        later: &'a str,
    },
    NothingToGet {
        title: &'a str,
        show: &'a str,
    },
    Unreachable {
        title: &'a str,
        reason: &'a str,
        try_again: &'a str,
        later: &'a str,
    },
    List {
        all: Option<SetupPluginsAll<'a>>,
        rows: &'a [SetupPluginRow<'a>],
    },
}

pub struct SetupPluginsView<'a> {
    pub content: SetupPluginsContent<'a>,
    /// 고른 것이 있으면 OS가 묻는다는 안내.
    pub needs_confirm: Option<&'a str>,
    /// OS 인증이 설치로 이어지지 않았거나 모두 설치됐을 때의 줄.
    pub result: Option<PluginStatus<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupPluginsAction {
    Show,
    GetAll,
    Retry,
    All(bool),
    Select(String, bool),
}

/// 단계의 본문을 그리고 누른 것을 돌려준다.
pub fn setup_plugins(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &SetupPluginsView<'_>,
) -> Option<SetupPluginsAction> {
    let mut action = None;
    match &view.content {
        SetupPluginsContent::Closed {
            intro,
            show,
            get_all,
        } => {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::splat(theme.setup_gap().value());
                ui.label(caption(theme, intro));
                if let Some(get_all) = get_all {
                    ui.label(caption(theme, get_all.note));
                }
                ui.horizontal_wrapped(|ui| {
                    let mut button = |label: &str, icon: tasty_icons::Icon, pressed| {
                        if Button::new(label)
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Sm)
                            .leading_icon(&|ui, rect, color| {
                                icon.image(rect.width(), color).paint_at(ui, rect)
                            })
                            .show(ui, theme)
                            .clicked()
                        {
                            action = Some(pressed);
                        }
                    };
                    button(show, tasty_icons::SEARCH, SetupPluginsAction::Show);
                    if let Some(get_all) = get_all {
                        button(
                            get_all.label,
                            tasty_icons::DOWNLOAD,
                            SetupPluginsAction::GetAll,
                        );
                    }
                });
            });
        }
        SetupPluginsContent::Loading { title } => {
            CenterState::loading(title).show(ui, theme, None);
        }
        SetupPluginsContent::Empty { title, later } => {
            CenterState::empty(tasty_icons::PLUG, title).show(ui, theme, None);
            centered(ui, theme, later);
        }
        SetupPluginsContent::NothingToGet { title, show } => {
            let clicked = CenterState::empty(tasty_icons::PLUG, title)
                .action(show, Some(tasty_icons::SEARCH))
                .show(ui, theme, None)
                .action_clicked;
            action = clicked.then_some(SetupPluginsAction::Show);
        }
        SetupPluginsContent::Unreachable {
            title,
            reason,
            try_again,
            later,
        } => {
            let retry = CenterState::error(title)
                .sub_line(Some(reason))
                .action(try_again, None)
                .show(ui, theme, None)
                .action_clicked;
            action = retry.then_some(SetupPluginsAction::Retry);
            centered(ui, theme, later);
        }
        SetupPluginsContent::List { all, rows } => {
            if let Some(all) = all {
                action = select_all(ui, theme, all);
            }
            let picked = ui
                .scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    hub_rule(ui, theme);
                    let mut picked = None;
                    for row in *rows {
                        let pressed = ui.push_id(row.id, |ui| plugin_row(ui, theme, row)).inner;
                        picked = picked.or(pressed);
                        hub_rule(ui, theme);
                    }
                    picked
                })
                .inner;
            action = action.or(picked);
        }
    }
    if let Some(text) = view.needs_confirm {
        plugin_needs_confirm(ui, theme, text);
    }
    if let Some(result) = &view.result {
        plugin_status(ui, theme, result, false);
    }
    action
}

fn centered(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.vertical_centered(|ui| ui.label(caption(theme, text)));
}

fn select_all(
    ui: &mut egui::Ui,
    theme: &Theme,
    all: &SetupPluginsAll<'_>,
) -> Option<SetupPluginsAction> {
    let mut checked = all.checked;
    let changed = ui
        .horizontal(|ui| {
            let id = ui.scope_id().with("setup_plugins_all");
            let changed = checkbox_mixed(
                ui,
                theme,
                id,
                &mut checked,
                all.mixed,
                all.label,
                true,
                Ground::Panel,
            )
            .changed();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(caption(theme, all.count)).selectable(false));
            });
            changed
        })
        .inner;
    changed.then_some(SetupPluginsAction::All(checked))
}

fn plugin_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    row: &SetupPluginRow<'_>,
) -> Option<SetupPluginsAction> {
    let slot = theme.icon_glyph_size_md.value();
    let gap = theme.spacing_sm.value();
    ui.add_space(theme.setup_gap().value());
    let top = ui.cursor().min;
    let width = ui.available_width();
    let left_out = row.mark == SetupPluginMark::LeftOut;
    let mut column = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(
                pos2(top.x + slot + gap, top.y),
                vec2((width - slot - gap).max(0.0), 0.0),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    column.spacing_mut().item_spacing.y = STRUCT_GAP_2.value();
    let line = name_line(&mut column, theme, row, left_out);
    if (!row.id_only || left_out) && !row.detail.is_empty() {
        let mut detail = caption(theme, row.detail);
        if left_out {
            detail = detail.color(theme.accent_danger_raised().to_egui());
        }
        column.add(egui::Label::new(detail).selectable(false).wrap());
    }
    if let Some(warning) = row.warning.filter(|_| !row.id_only) {
        let status = PluginStatus::Line {
            tone: StatusTone::Warning,
            text: warning,
        };
        plugin_status(&mut column, theme, &status, true);
    }
    let height = column.min_rect().height().max(slot);
    ui.allocate_exact_size(vec2(width, height), Sense::hover());
    // 표식은 이름의 첫 줄에 맞춘다.
    let mark = Rect::from_min_size(
        pos2(
            top.x,
            top.y + ((line - slot) * 0.5).clamp(0.0, STRUCT_GAP_2.value()),
        ),
        vec2(slot, slot),
    );
    let mut slot = ui.new_child(UiBuilder::new().max_rect(mark));
    let action = draw_mark(&mut slot, theme, row, mark);
    ui.add_space(theme.setup_gap().value());
    action
}

/// 이름과 버전, 오른쪽 끝의 태그. 줄의 높이를 돌려준다. 긴 이름은 줄바꿈한다.
fn name_line(ui: &mut egui::Ui, theme: &Theme, row: &SetupPluginRow<'_>, left_out: bool) -> f32 {
    let gap = theme.spacing_sm.value();
    let width = ui.available_width();
    let version = (!row.version.is_empty()).then(|| caption(theme, row.version).monospace());
    let version_w = version.as_ref().map_or(0.0, |it| text_width(ui, it) + gap);
    let label = row.tag.filter(|_| !row.id_only);
    let tag_w = label.map_or(0.0, |label| tag_width(ui, theme, label) + gap);
    let color = if left_out {
        theme.text_secondary()
    } else {
        theme.text_primary()
    };
    let name = if row.id_only {
        egui::RichText::new(row.id).monospace()
    } else {
        egui::RichText::new(row.name)
    }
    .size(theme.font_size_body.value())
    .color(color.to_egui());
    let name_w = text_width(ui, &name).min((width - version_w - tag_w).max(0.0));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.scope(|ui| {
            // 폭을 딱 맞추면 반올림으로 줄이 나뉜다.
            ui.set_max_width(name_w.ceil() + 1.0);
            ui.add(egui::Label::new(name).selectable(false).wrap());
        });
        if let Some(version) = version {
            ui.add(egui::Label::new(version).selectable(false));
        }
        if let Some(label) = label {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                tag(ui, theme, label, TagVariant::Success, false);
            });
        }
    })
    .response
    .rect
    .height()
}

fn draw_mark(
    ui: &mut egui::Ui,
    theme: &Theme,
    row: &SetupPluginRow<'_>,
    rect: Rect,
) -> Option<SetupPluginsAction> {
    let glyph = |ui: &mut egui::Ui, icon: tasty_icons::Icon, color: egui::Color32| {
        icon.image(rect.width(), color).paint_at(ui, rect);
    };
    let choice = |ui: &mut egui::Ui, mut checked: bool, enabled: bool| {
        // 라벨은 옆 글 열에 따로 있어 상자의 접근성 이름만 준다.
        let response = checkbox(ui, theme, &mut checked, "", enabled, Ground::Panel);
        let on = checked;
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::CheckBox,
                enabled && ui.is_enabled(),
                on,
                if row.id_only { row.id } else { row.name },
            )
        });
        response
            .changed()
            .then(|| SetupPluginsAction::Select(row.id.to_owned(), checked))
    };
    match row.mark {
        SetupPluginMark::Choice { checked, enabled } => return choice(ui, checked, enabled),
        SetupPluginMark::Fixed => {
            choice(ui, true, false);
        }
        SetupPluginMark::Running => {
            Spinner::new().size(rect.width()).show(ui, theme);
        }
        SetupPluginMark::Done => glyph(
            ui,
            tasty_icons::CHECK,
            theme.accent_success_raised().to_egui(),
        ),
        SetupPluginMark::LeftOut => glyph(
            ui,
            tasty_icons::ALERT_CIRCLE,
            theme.accent_danger().to_egui(),
        ),
        SetupPluginMark::None => {}
    }
    None
}

/// 마지막 단계 요약의 한 줄.
pub struct SetupSummaryRow<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub mono: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SetupNotInstalled {
    pub name: String,
    pub reason: String,
    pub id_only: bool,
}

/// 마지막 단계의 요약. `later`와 `not_installed`(이름과 이유)는 마지막 줄인 플러그인의 값 아래에 놓인다.
pub struct SetupSummary<'a> {
    pub rows: &'a [SetupSummaryRow<'a>],
    pub later: Option<&'a str>,
    pub not_installed: &'a [SetupNotInstalled],
}

pub fn setup_summary(ui: &mut egui::Ui, theme: &Theme, view: &SetupSummary<'_>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    hub_rule(ui, theme);
    for (i, row) in view.rows.iter().enumerate() {
        let last = i + 1 == view.rows.len();
        ui.add_space(theme.setup_gap().value());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
            let body = |text: &str, color: egui::Color32| {
                egui::RichText::new(text)
                    .size(theme.font_size_body.value())
                    .color(color)
            };
            ui.scope(|ui| {
                ui.set_width(SIZE_120.value());
                let label = body(row.label, theme.text_muted().to_egui());
                ui.add(egui::Label::new(label).selectable(false).wrap());
            });
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = STRUCT_GAP_2.value();
                let mut value = body(row.value, theme.text_primary().to_egui());
                if row.mono {
                    value = value.monospace();
                }
                ui.add(egui::Label::new(value).selectable(false).wrap());
                if last {
                    if let Some(later) = view.later {
                        let later = caption(theme, later);
                        ui.add(egui::Label::new(later).selectable(false).wrap());
                    }
                    not_installed(ui, theme, view.not_installed);
                }
            });
        });
        ui.add_space(theme.setup_gap().value());
        hub_rule(ui, theme);
    }
}

fn not_installed(ui: &mut egui::Ui, theme: &Theme, items: &[SetupNotInstalled]) {
    let glyph = theme.icon_glyph_size_sm.value();
    for item in items {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
            ui.add(tasty_icons::ALERT_CIRCLE.image(glyph, theme.accent_danger().to_egui()));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut name = caption(theme, &item.name).color(theme.text_secondary().to_egui());
                if item.id_only {
                    name = name.monospace();
                }
                ui.add(egui::Label::new(name).selectable(false).wrap());
                let reason =
                    caption(theme, &item.reason).color(theme.accent_danger_raised().to_egui());
                ui.add(egui::Label::new(reason).selectable(false).wrap());
            });
        });
    }
}

#[cfg(test)]
#[path = "tests/setup_wizard_plugins_tests.rs"]
mod tests;
