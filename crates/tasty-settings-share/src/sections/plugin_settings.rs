use tasty_account_doc::sections::{PluginSettings, PluginValue};
use tasty_settings::{PluginSettingValue, Settings};

use crate::PluginValues;

pub(crate) fn to_doc(settings: &Settings) -> PluginSettings {
    let value = |value: &PluginSettingValue| match value {
        PluginSettingValue::Bool(v) => PluginValue::Bool(*v),
        PluginSettingValue::Integer(v) => PluginValue::Integer(*v),
        PluginSettingValue::Number(v) => PluginValue::Float(*v),
        PluginSettingValue::Text(v) => PluginValue::String(v.clone()),
    };
    PluginSettings {
        plugins: settings
            .plugin_settings
            .iter()
            .map(|(plugin, values)| {
                let values = values.iter().map(|(key, v)| (key.clone(), value(v)));
                (plugin.clone(), values.collect())
            })
            .collect(),
    }
}

pub(crate) fn from_doc(section: PluginSettings) -> impl Iterator<Item = (String, PluginValues)> {
    let value = |value| match value {
        PluginValue::Bool(v) => PluginSettingValue::Bool(v),
        PluginValue::Integer(v) => PluginSettingValue::Integer(v),
        PluginValue::Float(v) => PluginSettingValue::Number(v),
        PluginValue::String(v) => PluginSettingValue::Text(v),
    };
    section.plugins.into_iter().map(move |(plugin, values)| {
        let values = values.into_iter().map(|(key, v)| (key, value(v)));
        (plugin, values.collect())
    })
}
