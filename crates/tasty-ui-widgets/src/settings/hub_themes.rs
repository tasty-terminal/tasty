//! Tasty Hub의 테마를 찾고 받는 영역. 설정 창의 Theme 섹션과 첫 실행 마법사가 같은 함수를 부른다.
//! 검색 칸과 쪽 이동은 결과 위의 한 줄에 있어, 아래 목록이 스피너나 안내로 바뀌어도 움직이지 않는다.
//! 문구·네트워크·파일 작업은 호출자가 맡고 이 함수는 누른 것을 [`HubThemesAction`]으로 돌려준다.

use egui::{Align, Layout, Rect, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

use crate::controls::spinner::{busy_caption, busy_caption_width};
use crate::{
    Button, ButtonVariant, CenterState, ControlSize, IconButton, Input, TagVariant,
    hover_tooltip_above_end, tag, tag_width,
};

const BUTTON: ControlSize = ControlSize::Sm;

/// 영역의 고정 문구.
pub struct HubThemesLabels<'a> {
    pub intro: &'a str,
    pub find: &'a str,
    pub search_placeholder: &'a str,
    pub loading: &'a str,
    pub no_match_title: &'a str,
    pub no_match_hint: &'a str,
    pub empty_title: &'a str,
    pub load_failed: &'a str,
    pub try_again: &'a str,
    pub previous_page: &'a str,
    pub next_page: &'a str,
    pub install: &'a str,
    pub update: &'a str,
    pub remove: &'a str,
    pub installed: &'a str,
    pub in_use: &'a str,
    /// 쓰고 있는 테마의 제거 버튼 tooltip.
    pub in_use_hint: &'a str,
}

/// 검색 칸 아래에 놓이는 것.
pub enum HubThemesContent<'a> {
    Loading,
    /// 검색 결과가 없다.
    NoMatch,
    /// hub에 테마가 하나도 없다.
    Empty,
    Failed {
        reason: &'a str,
    },
    List(&'a [HubThemeRow<'a>]),
}

pub struct HubThemeRow<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub summary: &'a str,
    pub author: &'a str,
    pub version: &'a str,
    /// 받은 버전. `version`과 다르면 업데이트를 보인다.
    pub installed: Option<&'a str>,
    pub in_use: bool,
    /// 진행 중인 작업의 문구. 버튼 자리에 놓인다.
    pub busy: Option<&'a str>,
    pub failed: Option<HubThemeFailure<'a>>,
}

/// 이 행에서 마지막으로 실패한 것.
pub struct HubThemeFailure<'a> {
    /// 제거가 실패했으면 참, 설치나 업데이트면 거짓. 실패한 버튼이 다시 시도가 된다.
    pub removing: bool,
    pub line: &'a str,
}

pub struct HubThemesView<'a> {
    /// 호출한 화면의 구역 제목. 글자 모양은 그 화면의 다른 제목을 따른다.
    pub heading: egui::RichText,
    pub labels: HubThemesLabels<'a>,
    /// `None`이면 아직 찾지 않았다. 제목·찾기 버튼·설명만 보인다.
    pub content: Option<HubThemesContent<'a>>,
    pub page: u32,
    pub pages: u32,
    /// 이 목록에 없는 항목이라도 설치나 제거가 진행 중이다. 한 번에 하나만 하므로 모든 행의 버튼을 끈다.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubThemesAction {
    Find,
    Search,
    Page(u32),
    Retry,
    /// 설치나 업데이트. 값은 항목 id다.
    Install(String),
    Remove(String),
}

/// 영역을 그리고 이번 프레임에 누른 것을 돌려준다. `query`는 검색 칸의 글자다.
pub fn hub_themes(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: HubThemesView<'_>,
    query: &mut String,
) -> Option<HubThemesAction> {
    let focus_search = ui.scope_id().with("hub_themes_focus_search");
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
        let Some(content) = view.content else {
            let found = closed(ui, theme, view.heading, &view.labels);
            if found {
                ui.data_mut(|d| d.insert_temp(focus_search, true));
            }
            return found.then_some(HubThemesAction::Find);
        };
        ui.add(egui::Label::new(view.heading).selectable(false));
        let focus = ui.data_mut(|d| d.remove_temp::<bool>(focus_search)) == Some(true);
        let toolbar = toolbar(
            ui,
            theme,
            &view.labels,
            (view.page, view.pages),
            query,
            focus,
        );
        let labels = &view.labels;
        let shown = match content {
            HubThemesContent::Loading => {
                CenterState::loading(labels.loading).show(ui, theme, None);
                None
            }
            HubThemesContent::NoMatch => {
                CenterState::empty(tasty_icons::SEARCH, labels.no_match_title)
                    .sub_line(Some(labels.no_match_hint))
                    .show(ui, theme, None);
                None
            }
            HubThemesContent::Empty => {
                CenterState::empty(tasty_icons::THEME, labels.empty_title).show(ui, theme, None);
                None
            }
            HubThemesContent::Failed { reason } => CenterState::error(labels.load_failed)
                .sub_line(Some(reason))
                .action(labels.try_again, None)
                .show(ui, theme, None)
                .action_clicked
                .then_some(HubThemesAction::Retry),
            HubThemesContent::List(rows) => list(ui, theme, labels, rows, view.locked),
        };
        toolbar.or(shown)
    })
    .inner
}

/// 찾기 버튼은 제목 줄에 둔다. 마법사의 단계를 열었을 때 스크롤하지 않아도 보인다.
fn closed(
    ui: &mut egui::Ui,
    theme: &Theme,
    heading: egui::RichText,
    labels: &HubThemesLabels<'_>,
) -> bool {
    let search = |ui: &mut egui::Ui, rect: Rect, color: egui::Color32| {
        tasty_icons::SEARCH
            .image(rect.height(), color)
            .paint_at(ui, rect);
    };
    let size = vec2(ui.available_width(), BUTTON.height(theme));
    let clicked = ui
        .allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
            let clicked = Button::new(labels.find)
                .variant(ButtonVariant::Secondary)
                .size(BUTTON)
                .leading_icon(&search)
                .leading_icon_size(theme.icon_glyph_size_xs)
                .show(ui, theme)
                .clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(heading).selectable(false).truncate());
            });
            clicked
        })
        .inner;
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(theme.measure_md.value()));
        ui.label(caption(theme, labels.intro));
    });
    clicked
}

fn toolbar(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    (page, pages): (u32, u32),
    query: &mut String,
    focus: bool,
) -> Option<HubThemesAction> {
    let height = theme
        .input_height()
        .value()
        .max(ControlSize::Md.height(theme));
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let mut action = None;
        if pages > 1 {
            if step(
                ui,
                theme,
                tasty_icons::CHEVRON_RIGHT,
                labels.next_page,
                page < pages,
            ) {
                action = Some(HubThemesAction::Page(page + 1));
            }
            ui.add(
                egui::Label::new(caption(theme, &format!("{page} / {pages}")).monospace())
                    .selectable(false),
            );
            if step(
                ui,
                theme,
                tasty_icons::CHEVRON_LEFT,
                labels.previous_page,
                page > 1,
            ) {
                action = Some(HubThemesAction::Page(page - 1));
            }
            ui.add_space((theme.spacing_sm - theme.spacing_xs).value());
        }
        let icon = |ui: &mut egui::Ui, rect: Rect, color: egui::Color32| {
            tasty_icons::SEARCH
                .image(rect.height(), color)
                .paint_at(ui, rect);
        };
        let field = Input::new()
            .icon(&icon)
            .icon_size(theme.icon_glyph_size_sm)
            .placeholder(labels.search_placeholder)
            .show(ui, theme, query);
        if focus {
            field.request_focus();
        }
        // 한 줄 입력은 Enter에 포커스를 놓는다. 이어서 다시 검색할 수 있게 돌려준다.
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            field.request_focus();
            action = Some(HubThemesAction::Search);
        }
        action
    })
    .inner
}

fn step(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: tasty_icons::Icon,
    label: &str,
    enabled: bool,
) -> bool {
    let response =
        IconButton::new()
            .enabled(enabled)
            .stepper(true)
            .show(ui, theme, &|ui, rect, color| {
                icon.image(rect.height(), color).paint_at(ui, rect);
            });
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), label)
    });
    hover_tooltip_above_end(ui, theme, &response, label);
    response.clicked()
}

fn list(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    rows: &[HubThemeRow<'_>],
    locked: bool,
) -> Option<HubThemesAction> {
    ui.spacing_mut().item_spacing.y = 0.0;
    hub_themes_rule(ui, theme);
    let mut action = None;
    for row in rows {
        let pressed = ui
            .push_id(row.id, |ui| theme_row(ui, theme, labels, row, locked))
            .inner;
        action = action.or(pressed);
        hub_themes_rule(ui, theme);
    }
    action
}

/// 구분선 한 줄. 호출자가 앞 내용과 이 영역 사이에도 쓴다.
pub fn hub_themes_rule(ui: &mut egui::Ui, theme: &Theme) {
    let width = theme.border_width.value();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), width), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme.separator.to_egui_premultiplied());
}

/// 행의 버튼 하나.
struct RowButton<'a> {
    label: &'a str,
    removes: bool,
    enabled: bool,
}

impl RowButton<'_> {
    fn widget(&self) -> Button<'_> {
        Button::new(self.label)
            .variant(if self.removes {
                ButtonVariant::Ghost
            } else {
                ButtonVariant::Secondary
            })
            .size(BUTTON)
            .enabled(self.enabled)
    }
}

fn row_buttons<'a>(
    labels: &HubThemesLabels<'a>,
    row: &HubThemeRow<'_>,
    locked: bool,
) -> Vec<RowButton<'a>> {
    let retry = |removing: bool, label: &'a str| match &row.failed {
        Some(failed) if failed.removing == removing => labels.try_again,
        _ => label,
    };
    let mut buttons = Vec::new();
    if row.installed != Some(row.version) {
        let label = if row.installed.is_some() {
            labels.update
        } else {
            labels.install
        };
        buttons.push(RowButton {
            label: retry(false, label),
            removes: false,
            enabled: !locked,
        });
    }
    if row.installed.is_some() {
        buttons.push(RowButton {
            label: retry(true, labels.remove),
            removes: true,
            enabled: !locked && !row.in_use,
        });
    }
    buttons
}

fn theme_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    row: &HubThemeRow<'_>,
    locked: bool,
) -> Option<HubThemesAction> {
    let gap = theme.spacing_xs.value();
    let spinner = theme.icon_glyph_size_sm.value();
    let buttons = row_buttons(labels, row, locked);
    let actions_w = match row.busy {
        Some(word) => busy_caption_width(ui, theme, word, spinner),
        None => {
            let widths = buttons
                .iter()
                .map(|button| button.widget().desired_width(ui, theme).value())
                .sum::<f32>();
            widths + gap * buttons.len().saturating_sub(1) as f32
        }
    };

    ui.add_space(theme.spacing_sm.value());
    let top = ui.cursor().min;
    let width = ui.available_width();
    let text_w = (width - actions_w - theme.spacing_md.value()).max(0.0);
    let mut text = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(top, vec2(text_w, 0.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    text.spacing_mut().item_spacing.y = theme.label_detail_gap.value();
    row_text(&mut text, theme, labels, row, text_w);
    let height = text.min_rect().height().max(BUTTON.height(theme));
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());

    let mut actions = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(rect.right() - actions_w, rect.top()),
                rect.max,
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    actions.spacing_mut().item_spacing.x = gap;
    let action = match row.busy {
        Some(word) => {
            busy_caption(&mut actions, theme, word, spinner);
            None
        }
        None => row_actions(&mut actions, theme, labels, row, &buttons),
    };
    if let Some(failed) = row.failed.as_ref().filter(|_| row.busy.is_none()) {
        ui.add_space(gap);
        failure(ui, theme, failed.line);
    }
    ui.add_space(theme.spacing_sm.value());
    action
}

fn row_actions(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    row: &HubThemeRow<'_>,
    buttons: &[RowButton<'_>],
) -> Option<HubThemesAction> {
    // 작업이 끝나면 누른 버튼이 다른 버튼으로 바뀐다. 키보드로 눌렀으면 이 행의 버튼에 포커스를 돌려준다.
    let return_focus = ui.scope_id().with("hub_theme_return_focus");
    let mut focus = ui.is_enabled()
        && buttons.iter().any(|button| button.enabled)
        && ui.data_mut(|d| d.remove_temp::<bool>(return_focus)) == Some(true);
    let mut action = None;
    for button in buttons {
        let response = button
            .widget()
            .request_focus(button.enabled && std::mem::take(&mut focus))
            .show(ui, theme);
        if button.removes && row.in_use {
            hover_tooltip_above_end(ui, theme, &response, labels.in_use_hint);
        }
        if response.clicked() {
            if response.has_focus() {
                ui.data_mut(|d| d.insert_temp(return_focus, true));
            }
            let id = row.id.to_owned();
            action = Some(if button.removes {
                HubThemesAction::Remove(id)
            } else {
                HubThemesAction::Install(id)
            });
        }
    }
    action
}

fn row_text(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    row: &HubThemeRow<'_>,
    width: f32,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let state = row.installed.map(|_| {
            if row.in_use {
                labels.in_use
            } else {
                labels.installed
            }
        });
        let tag_w = state.map_or(0.0, |label| {
            let dot = if row.in_use {
                (theme.tag_dot_size() + theme.tag_gap()).value()
            } else {
                0.0
            };
            tag_width(ui, theme, label) + dot + theme.spacing_sm.value()
        });
        let name = egui::RichText::new(row.name)
            .size(theme.font_size_body.value())
            .color(theme.text_primary().to_egui());
        one_line(ui, name, width - tag_w);
        if let Some(label) = state {
            tag(ui, theme, label, TagVariant::Success, row.in_use);
        }
    });
    if !row.summary.is_empty() {
        one_line(ui, caption(theme, row.summary), width);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let version = match row.installed {
            Some(installed) if installed != row.version => {
                format!("{installed} → {}", row.version)
            }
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

/// 한 줄에 두고 넘치면 말줄임한다. 잘린 글자는 hover로 전체를 보인다.
fn one_line(ui: &mut egui::Ui, text: egui::RichText, width: f32) {
    ui.scope(|ui| {
        ui.set_max_width(width.max(0.0));
        ui.add(egui::Label::new(text).selectable(false).truncate());
    });
}

fn text_width(ui: &egui::Ui, text: &egui::RichText) -> f32 {
    egui::WidgetText::from(text.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
}

fn failure(ui: &mut egui::Ui, theme: &Theme, line: &str) {
    let color = theme.accent_danger_raised().to_egui();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        ui.add(tasty_icons::ALERT_CIRCLE.image(theme.icon_glyph_size_sm.value(), color));
        ui.add(egui::Label::new(caption(theme, line).color(color)).wrap());
    });
}

fn caption(theme: &Theme, text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .size(theme.font_size_caption.value())
        .color(theme.text_muted().to_egui())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_install_returns_focus_to_the_same_row() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let labels = HubThemesLabels {
            intro: "intro",
            find: "find",
            search_placeholder: "search_placeholder",
            loading: "loading",
            no_match_title: "no_match_title",
            no_match_hint: "no_match_hint",
            empty_title: "empty_title",
            load_failed: "load_failed",
            try_again: "try_again",
            previous_page: "previous_page",
            next_page: "next_page",
            install: "install",
            update: "update",
            remove: "remove",
            installed: "installed",
            in_use: "in_use",
            in_use_hint: "in_use_hint",
        };
        let mut actions = Vec::new();
        for n in 0..10 {
            let mut raw = egui::RawInput::default();
            if matches!(n, 1..=4 | 8 | 9) {
                raw.events.push(egui::Event::Key {
                    key: if n < 3 {
                        egui::Key::Tab
                    } else {
                        egui::Key::Enter
                    },
                    physical_key: None,
                    pressed: matches!(n, 1 | 3 | 8),
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let rows = ["first", "second"].map(|id| HubThemeRow {
                            id,
                            name: id,
                            version: "1",
                            summary: "",
                            author: "",
                            installed: (id == "first" && n >= 7).then_some("1"),
                            in_use: false,
                            busy: (id == "first" && (4..7).contains(&n)).then_some("busy"),
                            failed: None,
                        });
                        if let Some(action) = list(ui, &theme, &labels, &rows, (4..7).contains(&n))
                        {
                            actions.push(action);
                        }
                    })
                });
            })
            .textures_delta
            .clear();
        }
        assert!(
            matches!(&actions[..],[HubThemesAction::Install(a),HubThemesAction::Remove(b)] if a=="first" && b=="first"),
            "{actions:?}"
        );
    }
}
