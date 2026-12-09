use super::choice::{Choice, choice_select};
use crate::i18n::t;
use crate::settings::Settings;
use tasty_host_plugin::SettingsPageEntry;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::SettingsRow;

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
    use crate::settings::PluginSettingValue;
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
    plugin_setting_row(ui, col, t(label_key), |ui| {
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

/// plugin 설정 한 행. 페이지가 정한 라벨 열과 설정 행 격자를 쓴다.
pub(super) fn plugin_setting_row(
    ui: &mut egui::Ui,
    col: LogicalPx,
    label: &str,
    control: impl FnOnce(&mut egui::Ui),
) {
    let th = crate::theme::theme();
    ui.add_space(th.spacing_sm.value());
    SettingsRow::new(label).show(ui, &th, col, control);
}

/// `Toggle` → 디자인 Switch (host `tasty_ui_widgets::switch`). bool read/write.
pub(super) fn draw_plugin_toggle(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    label_key: &str,
    storage_key: &str,
    default: bool,
) {
    let cur = match settings.plugin_setting(plugin_id, storage_key) {
        Some(crate::settings::PluginSettingValue::Bool(b)) => *b,
        _ => default,
    };
    let mut val = cur;
    let th = crate::theme::theme();
    plugin_setting_row(ui, col, t(label_key), |ui| {
        tasty_ui_widgets::switch(ui, &th, &mut val, None, true);
    });
    if val != cur {
        settings.set_plugin_setting(
            plugin_id,
            storage_key,
            crate::settings::PluginSettingValue::Bool(val),
        );
    }
}

/// `Select` → 디자인 Select. options label_key 를 `t()` 로 표시하고 선택 `value`(String) read/write.
/// 선택지에 없는 값(플러그인이 선택지를 뺀 뒤 남은 저장값 등)은 `choice_select` 규칙대로 보인다.
#[allow(clippy::too_many_arguments)] // 이유: 매니페스트 Select 선언의 필드 하나당 인자 하나 — 형제 draw_plugin_* 와 같은 모양
pub(super) fn draw_plugin_select(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    label_key: &str,
    storage_key: &str,
    options: &[tasty_plugin_manifest::SelectOptionDecl],
    default: &str,
) {
    let mut value = match settings.plugin_setting(plugin_id, storage_key) {
        Some(crate::settings::PluginSettingValue::Text(s)) => s.clone(),
        _ => default.to_string(),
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
    plugin_setting_row(ui, col, t(label_key), |ui| {
        changed = choice_select(ui, &th, &salt, &mut value, &choices, th.field_width_md);
    });
    if changed {
        settings.set_plugin_setting(
            plugin_id,
            storage_key,
            crate::settings::PluginSettingValue::Text(value),
        );
    }
}

/// 정수 선언이 없는 plugin 숫자 설정을 공통 숫자 입력으로 편집한다(정수 선언 항목은 `plugin::draw_plugin_integer`).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_plugin_number(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    col: LogicalPx,
    plugin_id: &str,
    label_key: &str,
    storage_key: &str,
    default: f64,
    min: Option<f64>,
    max: Option<f64>,
    suffix_key: Option<&str>,
) {
    let cur = settings
        .plugin_setting(plugin_id, storage_key)
        .and_then(crate::settings::PluginSettingValue::as_number)
        .unwrap_or(default);
    let th = crate::theme::theme();
    let suffix = suffix_key.map(t);
    let spec = super::number::NumberSpec {
        min,
        max,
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
    plugin_setting_row(ui, col, t(label_key), |ui| {
        committed = super::number::number_field(
            ui,
            &th,
            ("plugin_number", plugin_id, storage_key),
            &spec,
            &mut val,
        );
    });

    if committed {
        settings.set_plugin_setting(
            plugin_id,
            storage_key,
            crate::settings::PluginSettingValue::Number(val),
        );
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
