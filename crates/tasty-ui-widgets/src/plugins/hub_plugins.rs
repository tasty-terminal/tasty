//! Tasty Hub의 공식 플러그인 목록과, 설치된 플러그인의 업데이트 확인 띠.
//! 틀은 [`crate::hub::hub_list`]가 그리고 여기서는 플러그인 행과 행 안에서 묻는 것을 그린다.
//! 네트워크·OS 인증·파일 작업은 호출자가 맡고 누른 것만 돌려준다.

use std::sync::Arc;

use egui::{Align, Color32, Galley, Layout, Rect, Sense, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

use crate::hub::hub_list::{
    BUTTON, HubListAction, HubListContent, HubListLabels, HubListView, HubPager, HubRowBelow,
    caption, hub_list, hub_row, hub_rule, one_line, text_width,
};
use crate::plugins::auth_status::{
    PluginStatus, plugin_needs_confirm, plugin_status, plugin_status_height, plugin_status_width,
};
use crate::{Button, ButtonVariant, PluginAvatarSize, TagVariant, plugin_avatar, tag, tag_width};

// ── 버전 경고 ────────────────────────────────────────────────

/// 다른 Tasty 판을 대상으로 만든 플러그인을 설치하거나 업데이트하기 전의 질문. 막지 않는다.
#[derive(Clone, Copy)]
pub struct VersionWarningView<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub cancel: &'a str,
    pub go: &'a str,
    /// 상자 없이 그린다. 자기 구분선이 있는 마법사의 고정 띠가 쓴다.
    pub plain: bool,
    /// 질문이 막 열렸으면 참. Cancel에 초기 포커스를 준다.
    pub focus_cancel: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionWarningClick {
    Cancel,
    Go,
}

struct WarningPlan {
    title: Arc<Galley>,
    body: Arc<Galley>,
    pad: egui::Vec2,
    glyph: f32,
    message_h: f32,
}

fn warning_plan(
    ui: &egui::Ui,
    theme: &Theme,
    view: &VersionWarningView<'_>,
    width: f32,
) -> WarningPlan {
    let pad = if view.plain {
        egui::Vec2::ZERO
    } else {
        vec2(theme.spacing_md.value(), theme.spacing_sm.value())
    };
    let inner = (width - pad.x * 2.0).max(0.0);
    let glyph = theme.icon_glyph_size_md.value();
    let title = ui.painter().layout(
        view.title.to_owned(),
        egui::FontId::proportional(theme.font_size_body.value()),
        theme.text_primary().to_egui(),
        (inner - glyph - theme.spacing_sm.value()).max(0.0),
    );
    let body = ui.painter().layout(
        view.body.to_owned(),
        egui::FontId::proportional(theme.font_size_caption.value()),
        theme.text_secondary().to_egui(),
        inner,
    );
    let message_h =
        pad.y * 2.0 + title.size().y.max(glyph) + theme.spacing_xs.value() + body.size().y;
    WarningPlan {
        title,
        body,
        pad,
        glyph,
        message_h,
    }
}

/// 폭 `width`에서 경고와 그 아래 버튼이 차지할 높이.
pub fn version_warning_height(
    ui: &egui::Ui,
    theme: &Theme,
    view: &VersionWarningView<'_>,
    width: f32,
) -> f32 {
    warning_plan(ui, theme, view, width).message_h + theme.spacing_sm.value() + BUTTON.height(theme)
}

/// 경고를 그린다. 버튼은 상자 아래에 있어 호출한 화면의 바탕을 그대로 쓴다. Esc는 질문을 가진 호출자가 맡는다.
pub fn version_warning(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &VersionWarningView<'_>,
) -> Option<VersionWarningClick> {
    let width = ui.available_width();
    let plan = warning_plan(ui, theme, view, width);
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            width,
            plan.message_h + theme.spacing_sm.value() + BUTTON.height(theme),
        ),
        Sense::hover(),
    );
    let message = format!("{} {}", view.title, view.body);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &message));
    if !view.plain {
        ui.painter().rect(
            rect.with_max_y(rect.top() + plan.message_h),
            theme.corner_radius.value(),
            theme.tint_warning_bg().to_egui(),
            egui::Stroke::new(
                theme.border_width.value(),
                theme.tint_warning_border().to_egui(),
            ),
            egui::StrokeKind::Inside,
        );
    }
    let at = rect.min + plan.pad;
    let line = plan.title.size().y.max(plan.glyph);
    tasty_icons::ALERT_TRIANGLE
        .image(plan.glyph, theme.accent_warning_glyph().to_egui())
        .paint_at(
            ui,
            Rect::from_min_size(
                pos2(at.x, at.y + (line - plan.glyph) * 0.5),
                vec2(plan.glyph, plan.glyph),
            ),
        );
    ui.painter().galley(
        pos2(
            at.x + plan.glyph + theme.spacing_sm.value(),
            at.y + (line - plan.title.size().y) * 0.5,
        ),
        plan.title,
        Color32::PLACEHOLDER,
    );
    ui.painter().galley(
        pos2(at.x, at.y + line + theme.spacing_xs.value()),
        plan.body,
        Color32::PLACEHOLDER,
    );
    let area = rect.with_min_y(rect.bottom() - BUTTON.height(theme));
    ask_buttons(
        ui,
        theme,
        area,
        AskButtons {
            cancel: view.cancel,
            go: view.go,
            go_variant: ButtonVariant::Secondary,
            enabled: true,
            focus_cancel: view.focus_cancel,
        },
    )
}

/// 질문의 두 버튼. 진행 쪽은 OS 인증으로 이어지므로 자물쇠를 단다.
struct AskButtons<'a> {
    cancel: &'a str,
    go: &'a str,
    go_variant: ButtonVariant,
    enabled: bool,
    focus_cancel: bool,
}

impl AskButtons<'_> {
    fn width(&self, ui: &egui::Ui, theme: &Theme) -> f32 {
        let cancel = self.cancel_button().desired_width(ui, theme).value();
        let go = self
            .go_button()
            .leading_icon(&lock)
            .desired_width(ui, theme)
            .value();
        cancel + theme.spacing_sm.value() + go
    }
    fn cancel_button(&self) -> Button<'_> {
        Button::new(self.cancel)
            .variant(ButtonVariant::Ghost)
            .size(BUTTON)
            .enabled(self.enabled)
    }
    fn go_button(&self) -> Button<'_> {
        Button::new(self.go)
            .variant(self.go_variant)
            .size(BUTTON)
            .enabled(self.enabled)
    }
}

pub(crate) fn lock(ui: &mut egui::Ui, rect: Rect, color: Color32) {
    tasty_icons::LOCK
        .image(rect.height(), color)
        .paint_at(ui, rect);
}

fn ask_buttons(
    ui: &mut egui::Ui,
    theme: &Theme,
    area: Rect,
    buttons: AskButtons<'_>,
) -> Option<VersionWarningClick> {
    let left = (area.right() - buttons.width(ui, theme)).max(area.left());
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(area.with_min_x(left))
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.spacing_mut().item_spacing.x = theme.spacing_sm.value();
    let cancel = buttons
        .cancel_button()
        .request_focus(buttons.focus_cancel)
        .show(&mut child, theme)
        .clicked();
    let go = buttons
        .go_button()
        .leading_icon(&lock)
        .show(&mut child, theme)
        .clicked();
    if cancel {
        Some(VersionWarningClick::Cancel)
    } else {
        go.then_some(VersionWarningClick::Go)
    }
}

// ── 목록 ─────────────────────────────────────────────────────

/// 목록 틀의 문구에 더해 플러그인 행이 쓰는 문구.
pub struct HubPluginsLabels<'a> {
    pub list: HubListLabels<'a>,
    pub install: &'a str,
    pub update: &'a str,
    pub uninstall: &'a str,
    pub cancel: &'a str,
    pub certified: &'a str,
    pub installed: &'a str,
    pub update_available: &'a str,
}

pub struct HubPluginRow<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub summary: &'a str,
    pub author: &'a str,
    pub version: &'a str,
    pub certified: bool,
    /// 이 컴퓨터에 설치된 버전.
    pub installed: Option<&'a str>,
    /// 설치된 것보다 hub의 버전이 높다.
    pub update: bool,
    pub job: Option<HubPluginJob<'a>>,
}

/// 이 행의 플러그인에 일어나는 일.
pub enum HubPluginJob<'a> {
    /// 도는 중이거나 되지 않고 끝난 설치·업데이트. `running`이면 버튼을 끈다.
    Status {
        status: PluginStatus<'a>,
        running: bool,
    },
    /// 다른 Tasty 판을 대상으로 만든 플러그인이다. 계속할지 묻는다.
    Warning(VersionWarningView<'a>),
    Uninstall(HubPluginUninstall<'a>),
}

pub struct HubPluginUninstall<'a> {
    pub title: &'a str,
    pub note: &'a str,
    pub needs_confirm: &'a str,
    /// 누르기 전에는 `None`.
    pub status: Option<PluginStatus<'a>>,
    pub running: bool,
    pub focus_cancel: bool,
}

pub struct HubPluginsView<'a> {
    pub heading: egui::RichText,
    pub labels: HubPluginsLabels<'a>,
    /// `None`이면 아직 찾지 않았다.
    pub content: Option<HubListContent<'a>>,
    /// `content`가 목록일 때의 행.
    pub rows: &'a [HubPluginRow<'a>],
    pub pager: HubPager,
    /// 이 창의 다른 플러그인이 작업 중이다. 한 번에 하나만 하므로 모든 행의 버튼을 끈다.
    pub locked: bool,
}

/// 누른 것. 값은 항목 id다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubPluginsAction {
    List(HubListAction),
    /// 설치나 업데이트, 또는 되지 않은 것의 다시 시도.
    Go(String),
    /// 버전 경고를 보고도 계속한다.
    Proceed(String),
    /// 제거할지 묻는다.
    AskUninstall(String),
    Uninstall(String),
    Cancel(String),
}

impl From<HubListAction> for HubPluginsAction {
    fn from(action: HubListAction) -> Self {
        Self::List(action)
    }
}

/// 영역을 그리고 이번 프레임에 누른 것을 돌려준다. `query`는 검색 칸의 글자다.
pub fn hub_plugins(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: HubPluginsView<'_>,
    query: &mut String,
) -> Option<HubPluginsAction> {
    let list = HubListView {
        heading: view.heading,
        labels: view.labels.list,
        settings_note: false,
        content: view.content,
        empty_glyph: tasty_icons::PLUG,
        pager: view.pager,
    };
    hub_list(ui, theme, list, query, |ui| {
        let mut action = None;
        for row in view.rows {
            let pressed = ui
                .push_id(row.id, |ui| {
                    plugin_row(ui, theme, &view.labels, row, view.locked)
                })
                .inner;
            action = action.or(pressed);
        }
        action
    })
}

struct RowButton<'a> {
    label: &'a str,
    uninstalls: bool,
    enabled: bool,
}

impl RowButton<'_> {
    fn widget(&self) -> Button<'_> {
        let button = Button::new(self.label).size(BUTTON).enabled(self.enabled);
        if self.uninstalls {
            button.variant(ButtonVariant::Ghost)
        } else {
            button.variant(ButtonVariant::Secondary).leading_icon(&lock)
        }
    }
}

/// 묻는 동안에는 질문의 버튼이 대신하므로 행의 버튼이 없다.
fn row_buttons<'a>(
    labels: &HubPluginsLabels<'a>,
    row: &HubPluginRow<'_>,
    locked: bool,
) -> Vec<RowButton<'a>> {
    let (running, failed) = match &row.job {
        Some(HubPluginJob::Status { running, .. }) => (*running, !*running),
        Some(_) => return Vec::new(),
        None => (false, false),
    };
    let enabled = !locked && !running;
    let mut buttons = Vec::new();
    if row.installed.is_none() || row.update {
        buttons.push(RowButton {
            label: if failed {
                labels.list.try_again
            } else if row.update {
                labels.update
            } else {
                labels.install
            },
            uninstalls: false,
            enabled,
        });
    }
    if row.installed.is_some() {
        buttons.push(RowButton {
            label: labels.uninstall,
            uninstalls: true,
            enabled,
        });
    }
    buttons
}

fn plugin_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubPluginsLabels<'_>,
    row: &HubPluginRow<'_>,
    locked: bool,
) -> Option<HubPluginsAction> {
    // 받는 동안의 진행 표시는 버튼 자리에 놓인다.
    let progress = match &row.job {
        Some(HubPluginJob::Status {
            status: status @ PluginStatus::Progress(_),
            ..
        }) => Some(status),
        _ => None,
    };
    let buttons = row_buttons(labels, row, locked);
    let actions_w = match progress {
        Some(status) => plugin_status_width(ui, theme, status),
        None => {
            let widths: f32 = buttons
                .iter()
                .map(|button| button.widget().desired_width(ui, theme).value())
                .sum();
            widths + theme.spacing_xs.value() * buttons.len().saturating_sub(1) as f32
        }
    };
    let return_focus = ui.scope_id().with("hub_plugin_return_focus");
    let id = || row.id.to_owned();
    let mut below = |ui: &mut egui::Ui| match row.job.as_ref()? {
        HubPluginJob::Status { status, .. } => {
            plugin_status(ui, theme, status, true);
            None
        }
        HubPluginJob::Warning(view) => {
            ui.add_space(theme.spacing_xs.value());
            Some(match version_warning(ui, theme, view)? {
                VersionWarningClick::Cancel => HubPluginsAction::Cancel(id()),
                VersionWarningClick::Go => HubPluginsAction::Proceed(id()),
            })
        }
        HubPluginJob::Uninstall(view) => {
            ui.add_space(theme.spacing_xs.value());
            Some(match uninstall_confirm(ui, theme, labels, view)? {
                VersionWarningClick::Cancel => HubPluginsAction::Cancel(id()),
                VersionWarningClick::Go => HubPluginsAction::Uninstall(id()),
            })
        }
    };
    let below: Option<HubRowBelow<'_, HubPluginsAction>> =
        if row.job.is_some() && progress.is_none() {
            Some(&mut below)
        } else {
            None
        };
    let avatar = |ui: &mut egui::Ui| {
        plugin_avatar(ui, theme, row.name, PluginAvatarSize::Row);
    };
    hub_row(
        ui,
        theme,
        Some((PluginAvatarSize::Row.side().value(), &avatar)),
        actions_w,
        |ui, width| row_text(ui, theme, labels, row, width),
        |ui| match progress {
            Some(status) => {
                plugin_status(ui, theme, status, true);
                None
            }
            None => row_actions(ui, theme, row, &buttons, return_focus),
        },
        below,
    )
}

fn row_actions(
    ui: &mut egui::Ui,
    theme: &Theme,
    row: &HubPluginRow<'_>,
    buttons: &[RowButton<'_>],
    return_focus: egui::Id,
) -> Option<HubPluginsAction> {
    // 작업이나 질문이 끝나면 누른 버튼이 사라졌다가 돌아온다. 키보드로 눌렀으면 그 자리의 버튼에 포커스를 돌려준다.
    let wanted = if ui.is_enabled() && buttons.iter().any(|button| button.enabled) {
        ui.data_mut(|d| d.remove_temp::<bool>(return_focus))
            .map(|uninstalls| {
                buttons
                    .iter()
                    .position(|button| button.uninstalls == uninstalls)
                    .unwrap_or(0)
            })
    } else {
        None
    };
    let mut action = None;
    for (i, button) in buttons.iter().enumerate() {
        let response = button
            .widget()
            .request_focus(wanted == Some(i))
            .show(ui, theme);
        if response.clicked() {
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(return_focus, button.uninstalls));
            }
            let id = row.id.to_owned();
            action = Some(if button.uninstalls {
                HubPluginsAction::AskUninstall(id)
            } else {
                HubPluginsAction::Go(id)
            });
        }
    }
    action
}

fn row_text(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubPluginsLabels<'_>,
    row: &HubPluginRow<'_>,
    width: f32,
) {
    let state = row.installed.map(|_| {
        if row.update {
            (labels.update_available, TagVariant::Info)
        } else {
            (labels.installed, TagVariant::Success)
        }
    });
    let tags: Vec<_> = row
        .certified
        .then_some((labels.certified, TagVariant::Success))
        .into_iter()
        .chain(state)
        .collect();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let tags_w: f32 = tags
            .iter()
            .map(|(label, _)| tag_width(ui, theme, label) + theme.spacing_xs.value())
            .sum();
        let name = egui::RichText::new(row.name)
            .size(theme.font_size_body.value())
            .color(theme.text_primary().to_egui());
        // 이름과 첫 태그 사이는 태그 사이보다 넓다.
        let lead = (theme.spacing_sm - theme.spacing_xs).value();
        one_line(ui, name, width - tags_w - lead);
        if !tags.is_empty() {
            ui.add_space(lead);
        }
        for (label, variant) in tags {
            tag(ui, theme, label, variant, false);
        }
    });
    if !row.summary.is_empty() {
        one_line(ui, caption(theme, row.summary), width);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let version = match row.installed {
            Some(installed) if row.update => format!("{installed} → {}", row.version),
            _ => row.version.to_owned(),
        };
        let separator = caption(theme, " · ");
        let version = caption(theme, &version).monospace();
        let rest = text_width(ui, &separator) + text_width(ui, &version);
        one_line(ui, caption(theme, row.author), width - rest);
        ui.add(egui::Label::new(separator).selectable(false));
        ui.add(egui::Label::new(version).selectable(false));
    });
}

/// 행 안의 제거 확인. 글 열이 좁아지면 버튼이 다음 줄로 내려간다.
fn uninstall_confirm(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubPluginsLabels<'_>,
    view: &HubPluginUninstall<'_>,
) -> Option<VersionWarningClick> {
    let gap = theme.spacing_sm.value();
    let glyph = theme.icon_glyph_size_md.value();
    let buttons = AskButtons {
        cancel: labels.cancel,
        go: labels.uninstall,
        go_variant: ButtonVariant::Danger,
        enabled: !view.running,
        focus_cancel: view.focus_cancel,
    };
    let buttons_w = buttons.width(ui, theme);
    let top = ui.cursor().min;
    let width = ui.available_width();
    let beside = width - glyph - buttons_w - gap * 2.0;
    let wraps = beside < theme.field_width_lg.value();
    let text_w = if wraps { width - glyph - gap } else { beside };
    tasty_icons::ALERT_TRIANGLE
        .image(glyph, theme.accent_attention_raised().to_egui())
        .paint_at(ui, Rect::from_min_size(top, vec2(glyph, glyph)));
    let mut column = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(
                pos2(top.x + glyph + gap, top.y),
                vec2(text_w.max(0.0), 0.0),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    column.spacing_mut().item_spacing.y = theme.spacing_xs.value();
    column.add(
        egui::Label::new(
            egui::RichText::new(view.title)
                .size(theme.font_size_body.value())
                .color(theme.text_primary().to_egui()),
        )
        .selectable(false)
        .wrap(),
    );
    column.add(
        egui::Label::new(caption(theme, view.note))
            .selectable(false)
            .wrap(),
    );
    match &view.status {
        Some(status) => plugin_status(&mut column, theme, status, true),
        None => plugin_needs_confirm(&mut column, theme, view.needs_confirm),
    }
    let text_h = column.min_rect().height();
    let button_h = BUTTON.height(theme);
    let (height, button_y) = if wraps {
        (text_h + gap + button_h, top.y + text_h + gap)
    } else {
        (text_h.max(button_h), top.y)
    };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let area = Rect::from_min_size(pos2(rect.left(), button_y), vec2(width, button_h));
    ask_buttons(ui, theme, area, buttons)
}

// ── 업데이트 확인 ────────────────────────────────────────────

/// 설치된 목록 아래의 띠. 결과가 버튼 위에 놓여 버튼은 움직이지 않는다.
pub struct PluginUpdateCheckView<'a> {
    pub status: Option<PluginStatus<'a>>,
    pub button: &'a str,
    pub enabled: bool,
}

/// 띠가 폭 `width`에서 차지할 높이.
pub fn plugin_update_check_height(
    ui: &egui::Ui,
    theme: &Theme,
    view: &PluginUpdateCheckView<'_>,
    width: f32,
) -> f32 {
    let pad = theme.spacing_sm.value();
    let status = view.status.as_ref().map_or(0.0, |status| {
        plugin_status_height(ui, theme, status, true, width - pad * 2.0) + pad
    });
    theme.border_width.value() + pad * 2.0 + status + BUTTON.height(theme)
}

/// 띠를 그리고 버튼을 눌렀는지 돌려준다.
pub fn plugin_update_check(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: &PluginUpdateCheckView<'_>,
) -> bool {
    let refresh = |ui: &mut egui::Ui, rect: Rect, color: Color32| {
        tasty_icons::REFRESH
            .image(rect.height(), color)
            .paint_at(ui, rect);
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    hub_rule(ui, theme);
    egui::Frame::new()
        .inner_margin(theme.spacing_sm.value())
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            if let Some(status) = &view.status {
                plugin_status(ui, theme, status, true);
            }
            Button::new(view.button)
                .variant(ButtonVariant::Secondary)
                .size(BUTTON)
                .enabled(view.enabled)
                .leading_icon(&refresh)
                .show(ui, theme)
                .clicked()
        })
        .inner
}

#[cfg(test)]
#[path = "tests/hub_plugins_tests.rs"]
mod tests;
