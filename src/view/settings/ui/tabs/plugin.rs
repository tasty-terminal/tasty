use super::choice::{Choice, choice_select};
use crate::i18n::t;
use crate::settings::PluginSettingValue;
use crate::settings::Settings;
use tasty_host_plugin::SettingsPageEntry;
use tasty_plugin_manifest::{
    RelationMismatch, SettingValue, SettingsItemDecl, SettingsPageContribute, judge_relations,
};
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{RowLine, RowLineTone, SettingsRow};

use super::appearance::{draw_plugin_settings_page, find_plugin_settings_entry};

/// Plugin 탭 콘텐츠. L2 사이드바(plugin page 합성·필터·선택)는 settings 셸이
/// 소유하므로 여기서는 활성 `sub_tab` 의 page 콘텐츠만 그린다. `None` 이거나
/// page 가 사라진 경우 안내 메시지만 표시.
pub fn draw_plugin_tab(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    sub_tab: Option<&crate::settings_ui::PluginSubTab>,
    font_families: &mut Option<Vec<String>>,
    preview_fonts: &mut super::font_rows::PreviewFonts,
    settings_pages: &[SettingsPageEntry],
) {
    use crate::settings_ui::PluginSubTab;
    match sub_tab {
        Some(PluginSubTab::Plugin { plugin_id, page_id }) => {
            if let Some(entry) = find_plugin_settings_entry(settings_pages, plugin_id, page_id) {
                draw_plugin_settings_page(
                    ui,
                    settings,
                    font_families,
                    preview_fonts,
                    plugin_id,
                    &entry.page,
                );
            } else {
                ui.label(t("settings.plugin.empty"));
            }
        }
        None => {
            ui.label(t("settings.plugin.empty"));
        }
    }
}

/// 정수 선언 number 항목 → 숫자 칸. 저장값(정수·실수)을 표기 그대로 보이고, 확정한 글자는 정수 경로로
/// 맞춰 정수 변형으로 저장한다. 그리기만으로는 저장값을 바꾸지 않는다.
pub(super) fn draw_plugin_integer(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: tasty_type_geometry::length::LogicalPx,
    plugin_id: &str,
    item: &tasty_plugin_manifest::SettingsItemDecl,
    rule: tasty_plugin_manifest::IntegerRule,
) {
    let tasty_plugin_manifest::SettingsItemDecl::Number {
        label_key,
        storage_key,
        suffix_key,
        ..
    } = item
    else {
        return;
    };
    let default = item.integer_default().unwrap_or_default();
    let (shown, current) = match settings.plugin_setting(plugin_id, storage_key) {
        Some(PluginSettingValue::Integer(i)) => (i.to_string(), Some(*i)),
        Some(PluginSettingValue::Number(n)) => (n.to_string(), None),
        _ => (default.to_string(), Some(default)),
    };
    let th = crate::theme::theme();
    let spec = super::number::NumberSpec {
        min: None,
        max: None,
        step: None,
        decimals: 0,
        suffix: suffix_key.as_deref().map(t),
        suffix_label: false,
        unit: None,
        no_limit: None,
        range_note: None,
        align: egui::Align::RIGHT,
        enabled: true,
    };
    let mut committed = None;
    plugin_setting_row(ui, col, t(label_key), &[], |ui| {
        committed = super::number::declared_integer_field(
            ui,
            &th,
            ("plugin_number", plugin_id, storage_key),
            &spec,
            &rule,
            &shown,
            current,
        );
    });
    if let Some(v) = committed {
        settings.set_plugin_setting(plugin_id, storage_key, PluginSettingValue::Integer(v));
    }
}

/// plugin 설정 한 행. 페이지가 정한 라벨 열과 설정 행 격자를 쓴다. `lines` 는 컨트롤 아래 줄이다.
pub(super) fn plugin_setting_row(
    ui: &mut egui::Ui,
    col: LogicalPx,
    label: &str,
    lines: &[RowLine<'_>],
    control: impl FnOnce(&mut egui::Ui),
) {
    let th = crate::theme::theme();
    ui.add_space(th.spacing_sm.value());
    SettingsRow::new(label).show_with_lines(ui, &th, col, lines, control);
}

/// 한 페이지의 관계 판정 결과. 페이지를 그릴 때 행 루프 앞에서 그 패스의 초안으로 한 번 판정하고 모든
/// 행이 같은 결과를 읽는다. 행이 초안을 바꾸면 다음 패스의 판정에 든다.
pub(super) struct PageRelations {
    broken: Vec<RelationMismatch>,
}

impl PageRelations {
    pub(super) fn judge(
        settings: &Settings,
        plugin_id: &str,
        page: &SettingsPageContribute,
    ) -> Self {
        let stored = crate::plugin_bridge::setting_value::stored_plugin_values(settings, plugin_id);
        Self {
            broken: judge_relations(page, stored),
        }
    }

    /// `item_id` 가 거짓인 require 항목인 규칙의 문장 줄(선언 순서). 문장은 플러그인의 번역이다.
    fn rule_lines(&self, item_id: &str) -> Vec<RowLine<'_>> {
        self.broken
            .iter()
            .filter(|m| m.unmet_items.iter().any(|i| i == item_id))
            .map(|m| RowLine {
                text: t(&m.message_key),
                tone: RowLineTone::Danger,
            })
            .collect()
    }
}

/// 항목의 유효 값: 저장값이 없거나 kind 와 형이 다르면 선언의 `default`, 그 밖에는 저장값 그대로.
/// 관계 판정과 같은 규칙(`SettingsItemDecl::effective_value`)이다.
fn effective(
    settings: &Settings,
    plugin_id: &str,
    item: &SettingsItemDecl,
) -> Option<SettingValue> {
    let stored = settings
        .plugin_setting(plugin_id, storage_key(item))
        .map(crate::plugin_bridge::setting_value::neutral_setting_value);
    item.effective_value(stored.as_ref())
}

fn storage_key(item: &SettingsItemDecl) -> &str {
    match item {
        SettingsItemDecl::FontOverride { storage_key, .. }
        | SettingsItemDecl::Toggle { storage_key, .. }
        | SettingsItemDecl::Select { storage_key, .. }
        | SettingsItemDecl::Number { storage_key, .. } => storage_key,
    }
}

/// `Toggle` → 디자인 Switch (host `tasty_ui_widgets::switch`). bool read/write. 이 항목이 어긋난 규칙의
/// 문장을 행 아래에 둔다.
pub(super) fn draw_plugin_toggle(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    item: &SettingsItemDecl,
    relations: &PageRelations,
) {
    let SettingsItemDecl::Toggle {
        id,
        label_key,
        storage_key,
        ..
    } = item
    else {
        return;
    };
    // toggle 항목의 유효 값은 늘 bool 이다.
    let Some(SettingValue::Bool(cur)) = effective(settings, plugin_id, item) else {
        return;
    };
    let mut val = cur;
    let th = crate::theme::theme();
    plugin_setting_row(ui, col, t(label_key), &relations.rule_lines(id), |ui| {
        tasty_ui_widgets::switch(ui, &th, &mut val, None, true);
    });
    if val != cur {
        settings.set_plugin_setting(plugin_id, storage_key, PluginSettingValue::Bool(val));
        // 관계 표시는 다음 패스의 판정을 따른다. 입력이 없어도 그 패스가 오게 한다.
        ui.ctx().request_repaint();
    }
}

/// `Select` → 디자인 Select. options label_key 를 `t()` 로 표시하고 선택 `value`(String) read/write.
/// 선택지에 없는 값(플러그인이 선택지를 뺀 뒤 남은 저장값 등)은 `choice_select` 규칙대로 보인다.
/// 이 항목이 어긋난 규칙의 문장을 행 아래에 둔다.
pub(super) fn draw_plugin_select(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    item: &SettingsItemDecl,
    relations: &PageRelations,
) {
    let SettingsItemDecl::Select {
        id,
        label_key,
        storage_key,
        options,
        ..
    } = item
    else {
        return;
    };
    // select 항목의 유효 값은 늘 문자열이다.
    let Some(SettingValue::String(mut value)) = effective(settings, plugin_id, item) else {
        return;
    };
    let choices: Vec<Choice<'_>> = options
        .iter()
        .map(|o| Choice {
            value: &o.value,
            label: t(&o.label_key),
        })
        .collect();
    let th = crate::theme::theme();
    let salt = format!("plugin_select_{plugin_id}_{storage_key}");
    let mut changed = false;
    plugin_setting_row(ui, col, t(label_key), &relations.rule_lines(id), |ui| {
        changed = choice_select(ui, &th, &salt, &mut value, &choices, th.field_width_md);
    });
    if changed {
        settings.set_plugin_setting(plugin_id, storage_key, PluginSettingValue::Text(value));
        ui.ctx().request_repaint();
    }
}

/// 정수 선언이 없는 plugin 숫자 설정을 공통 숫자 입력으로 편집한다(정수 선언 항목은 `draw_plugin_integer`).
/// 관계 규칙은 number 를 가리키지 않으므로 규칙 줄이 없다.
pub(super) fn draw_plugin_number(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    item: &SettingsItemDecl,
) {
    let SettingsItemDecl::Number {
        label_key,
        storage_key,
        min,
        max,
        suffix_key,
        ..
    } = item
    else {
        return;
    };
    // number 항목의 유효 값은 늘 수다. 화면에는 f64 로 보인다.
    let cur = match effective(settings, plugin_id, item) {
        Some(SettingValue::Float(f)) => f,
        Some(SettingValue::Integer(i)) => i as f64,
        _ => return,
    };
    let th = crate::theme::theme();
    let suffix = suffix_key.as_deref().map(t);
    let spec = super::number::NumberSpec {
        min: min.map(|v| v.value()),
        max: max.map(|v| v.value()),
        step: None,
        // plugin 이 정수 범위를 선언했는지 알 길이 없으므로 현재 값의 모양을 따른다.
        decimals: usize::from(cur.fract() != 0.0),
        suffix,
        suffix_label: false,
        unit: None,
        no_limit: None,
        range_note: None,
        align: egui::Align::RIGHT,
        enabled: true,
    };

    let mut val = cur;
    let mut committed = false;
    plugin_setting_row(ui, col, t(label_key), &[], |ui| {
        committed = super::number::number_field(
            ui,
            &th,
            ("plugin_number", plugin_id, storage_key),
            &spec,
            &mut val,
        );
    });

    if committed {
        settings.set_plugin_setting(plugin_id, storage_key, PluginSettingValue::Number(val));
    }
}

#[cfg(test)]
mod tests {
    use crate::settings_ui::{PluginSubTab, SettingsUiState};

    #[test]
    fn plugin_sub_tab_default_is_none() {
        let s = SettingsUiState::new();
        assert!(s.plugin_sub_tab.is_none());
    }

    #[test]
    fn plugin_sub_tab_variant_uses_composite_key() {
        // 동일 page_id 라도 plugin_id 가 다르면 다른 variant 로 식별.
        let a = PluginSubTab::Plugin {
            plugin_id: "alpha".into(),
            page_id: "main".into(),
        };
        let b = PluginSubTab::Plugin {
            plugin_id: "beta".into(),
            page_id: "main".into(),
        };
        assert_ne!(a, b);
    }
}

#[cfg(test)]
#[path = "plugin_relation_tests.rs"]
mod relation_tests;
