//! 플러그인을 실행하는 시점에 그 플러그인의 저장값을 그 기동의 선언에 맞춘다. 입구는 매니저의 기동 기록
//! (`PluginManager::take_start_records`)이고, 호스트는 매니저 pump 를 부르는 자리마다 pump 직전과 pump 직후
//! (hello 마무리·플러그인 IPC 처리 전)에 기록을 꺼내 이 모듈로 맞춘다. 그래서 플러그인이 처음 읽는 값이 맞춘 값이다.
//!
//! 규칙은 매니페스트 크레이트의 `conform_pages` 하나다. 저장 꼴(`PluginSettingValue`)과 규칙 꼴(`SettingValue`)
//! 사이는 설정 창의 관계 판정과 같은 어댑터(`plugin_bridge::setting_value`)로 옮기고(정수는 f64 를 거치지 않는다),
//! 이 모듈은 바뀐 키만 지금 메모리에 합친다. 설정 전체 사본을
//! 새로 적용하지 않으므로 대기 중인 사용자 설정 작업을 밀어내지 않는다. 파일 쓰기와 변경 이벤트는 기존 writer 와
//! 저장 정산이 맡는다.

use tasty_plugin_manifest::{ConformedSetting, SettingsPageContribute, conform_pages};

use crate::app::file_writer::PluginSettingsAll;
use crate::plugin::manager::PluginStartRecord;
#[cfg(any(feature = "gui", test))]
use crate::plugin_bridge::setting_value::same_stored_value;
use crate::plugin_bridge::setting_value::{plugin_values, stored_setting_value};

/// 한 기동에서 바뀐 저장값.
#[derive(Debug, Clone)]
pub(crate) struct ConformedPlugin {
    pub(crate) plugin_id: String,
    /// 그 기동의 선언. 경고가 항목 이름과 선택지 이름을 찾는다.
    pub(crate) pages: Vec<SettingsPageContribute>,
    pub(crate) changes: Vec<ConformedSetting>,
}

/// 기동 기록마다 그 기동의 선언으로 지금 저장값을 맞춰 바뀐 것이 있는 플러그인만 돌려준다. 값은 바꾸지 않는다.
pub(crate) fn conform_records(
    records: Vec<PluginStartRecord>,
    plugin_settings: &PluginSettingsAll,
) -> Vec<ConformedPlugin> {
    records
        .into_iter()
        .filter_map(|record| {
            let changes = conform_pages(
                &record.settings_pages,
                plugin_values(plugin_settings.get(&record.plugin_id)),
            );
            (!changes.is_empty()).then_some(ConformedPlugin {
                plugin_id: record.plugin_id,
                pages: record.settings_pages,
                changes,
            })
        })
        .collect()
}

/// 바뀐 키를 설정에 합친다.
pub(crate) fn apply(plugin_settings: &mut PluginSettingsAll, conformed: &[ConformedPlugin]) {
    for plugin in conformed {
        let values = plugin_settings.entry(plugin.plugin_id.clone()).or_default();
        for change in &plugin.changes {
            values.insert(
                change.storage_key.clone(),
                stored_setting_value(change.after.clone()),
            );
        }
    }
}

/// 사용자가 바꾼 플러그인 키(플러그인 id, 저장 키). 적용을 기다리는 설정 작업이 접수 때 정해 끝날 때까지 든다.
#[cfg(any(feature = "gui", test))]
pub(crate) type EditedPluginKeys = std::collections::BTreeSet<(String, String)>;

/// 접수 때 설정(`base`)과 비교해 제출 사본(`submitted`)에서 값이 다르거나 새로 생기거나 없어진 플러그인 키.
#[cfg(any(feature = "gui", test))]
pub(crate) fn edited_plugin_keys(
    base: &PluginSettingsAll,
    submitted: &PluginSettingsAll,
) -> EditedPluginKeys {
    let mut edited = EditedPluginKeys::new();
    for (plugin_id, values) in submitted {
        let before = base.get(plugin_id);
        for (key, value) in values {
            let same = before
                .and_then(|b| b.get(key))
                .is_some_and(|b| same_stored_value(b, value));
            if !same {
                edited.insert((plugin_id.clone(), key.clone()));
            }
        }
    }
    for (plugin_id, values) in base {
        let after = submitted.get(plugin_id);
        for key in values.keys() {
            if after.is_none_or(|a| !a.contains_key(key)) {
                edited.insert((plugin_id.clone(), key.clone()));
            }
        }
    }
    edited
}

/// 바뀐 키 가운데 사용자가 바꾸지 않은 키(`edited` 밖)만 합친다. 적용을 기다리는 설정 작업의 사본에 쓴다. 사용자가
/// 접수 때 바꾼 키는 그 뒤 몇 번 맞추든 사용자 값을 둔다. 그런 사본은 GUI 에만 있다.
#[cfg(any(feature = "gui", test))]
pub(crate) fn apply_where_untouched(
    plugin_settings: &mut PluginSettingsAll,
    edited: &EditedPluginKeys,
    conformed: &[ConformedPlugin],
) {
    for plugin in conformed {
        let Some(values) = plugin_settings.get_mut(&plugin.plugin_id) else {
            continue;
        };
        for change in &plugin.changes {
            if edited.contains(&(plugin.plugin_id.clone(), change.storage_key.clone())) {
                continue;
            }
            if let Some(current) = values.get_mut(&change.storage_key) {
                *current = stored_setting_value(change.after.clone());
            }
        }
    }
}

#[cfg(feature = "gui")]
mod gui;
#[cfg(feature = "gui")]
pub(crate) use gui::conform_boot_session;
#[cfg(not(feature = "gui"))]
mod headless;
#[cfg(not(feature = "gui"))]
pub(crate) use headless::conform_headless;

// X11 EventLoop 도우미(`x11_test_loop`)를 쓰므로 그 도우미가 있는 Linux gui 시험 빌드에만 둔다.
#[cfg(all(test, target_os = "linux", feature = "gui"))]
mod gui_tests;
// 쓰는 시험이 있는 빌드에만 둔다: GUI 쪽 호출자는 모두 Linux gui 시험(X11 EventLoop 도우미)이고, headless 쪽
// 호출자는 gui 없는 시험이다. 그 밖의 빌드(macOS·Windows gui 시험)에서는 쓰지 않는다.
#[cfg(all(
    test,
    any(all(target_os = "linux", feature = "gui"), not(feature = "gui"))
))]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
// 기동 입구 시험은 X11 EventLoop 도우미와 실제 프로세스로 뜨는 시험 플러그인을 쓴다.
#[cfg(all(test, target_os = "linux", feature = "gui"))]
mod entry_tests;
