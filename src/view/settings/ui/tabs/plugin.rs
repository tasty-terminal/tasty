use crate::i18n::t;
use crate::settings::Settings;
use tasty_host_plugin::SettingsPageEntry;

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
    super::appearance::plugin_setting_row(ui, col, t(label_key), |ui| {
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
