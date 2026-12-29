//! Tasty Hub의 테마를 찾고 받는 영역. 설정 창의 Theme 섹션과 첫 실행 마법사가 같은 함수를 부른다.
//! 틀은 [`crate::hub::hub_list`]가 그리고 여기서는 테마 행만 그린다.
//! 문구·네트워크·파일 작업은 호출자가 맡고 이 함수는 누른 것을 [`HubThemesAction`]으로 돌려준다.

use tasty_type_appearance::theme::Theme;

use crate::controls::spinner::{busy_caption, busy_caption_width};
use crate::hub::hub_list::{
    BUTTON, HubListAction, HubListContent, HubListLabels, HubListView, HubPager, HubRowBelow,
    caption, hub_list, hub_row, one_line, text_width,
};
use crate::plugins::auth_status::{PluginStatus, StatusTone, plugin_status};
use crate::{Button, ButtonVariant, TagVariant, hover_tooltip_above_end, tag, tag_width};

/// 목록 틀의 문구에 더해 테마 행이 쓰는 문구.
pub struct HubThemesLabels<'a> {
    pub list: HubListLabels<'a>,
    pub install: &'a str,
    pub update: &'a str,
    pub remove: &'a str,
    pub installed: &'a str,
    pub in_use: &'a str,
    /// 쓰고 있는 테마의 제거 버튼 tooltip.
    pub in_use_hint: &'a str,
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
    /// 설명을 설정 창의 정보 안내 줄로 그린다. 거짓이면 마법사의 본문 아래에 맞는 caption 이다.
    pub settings_note: bool,
    /// `None`이면 아직 찾지 않았다. 제목·찾기 버튼·설명만 보인다.
    pub content: Option<HubListContent<'a>>,
    /// `content`가 목록일 때의 행.
    pub rows: &'a [HubThemeRow<'a>],
    pub page: u32,
    pub pages: u32,
    /// 이 목록에 없는 항목이라도 설치나 제거가 진행 중이다. 한 번에 하나만 하므로 모든 행의 버튼을 끈다.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubThemesAction {
    List(HubListAction),
    /// 설치나 업데이트. 값은 항목 id다.
    Install(String),
    Remove(String),
}

impl From<HubListAction> for HubThemesAction {
    fn from(action: HubListAction) -> Self {
        Self::List(action)
    }
}

/// 영역을 그리고 이번 프레임에 누른 것을 돌려준다. `query`는 검색 칸의 글자다.
pub fn hub_themes(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: HubThemesView<'_>,
    query: &mut String,
) -> Option<HubThemesAction> {
    let list = HubListView {
        heading: view.heading,
        labels: view.labels.list,
        settings_note: view.settings_note,
        content: view.content,
        empty_glyph: tasty_icons::THEME,
        pager: HubPager::new(view.page, view.pages),
    };
    hub_list(ui, theme, list, query, |ui| {
        rows(ui, theme, &view.labels, view.rows, view.locked)
    })
}

fn rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubThemesLabels<'_>,
    rows: &[HubThemeRow<'_>],
    locked: bool,
) -> Option<HubThemesAction> {
    let mut action = None;
    for row in rows {
        let pressed = ui
            .push_id(row.id, |ui| theme_row(ui, theme, labels, row, locked))
            .inner;
        action = action.or(pressed);
    }
    action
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
        Some(failed) if failed.removing == removing => labels.list.try_again,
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

    let failed = row.failed.as_ref().filter(|_| row.busy.is_none());
    let mut failure = |ui: &mut egui::Ui| {
        if let Some(failed) = failed {
            let status = PluginStatus::Line {
                tone: StatusTone::Danger,
                text: failed.line,
            };
            plugin_status(ui, theme, &status, true);
        }
        None
    };
    let below: Option<HubRowBelow<'_, HubThemesAction>> = if failed.is_some() {
        Some(&mut failure)
    } else {
        None
    };
    hub_row(
        ui,
        theme,
        None,
        actions_w,
        |ui, width| row_text(ui, theme, labels, row, width),
        |ui| match row.busy {
            Some(word) => {
                busy_caption(ui, theme, word, spinner);
                None
            }
            None => row_actions(ui, theme, labels, row, &buttons),
        },
        below,
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_install_returns_focus_to_the_same_row() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let labels = HubThemesLabels {
            list: HubListLabels {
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
            },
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
                        let shown = ["first", "second"].map(|id| HubThemeRow {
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
                        if let Some(action) = rows(ui, &theme, &labels, &shown, (4..7).contains(&n))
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
