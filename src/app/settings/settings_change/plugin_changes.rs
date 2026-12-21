//! 설정 파일 쓰기에 성공한 저장으로 바뀐 플러그인 설정을 그 플러그인에만 알린다(`plugin.settings_changed`).
//!
//! 쓰기에 성공한 저장을 revision 순서로 마지막으로 알린 기준과 비교해, 설정이 바뀐 플러그인에만 한 번
//! 보낸다. 실패·대체된 저장은 기록이 없어 알리지 않는다. 받을 프로세스가 없으면 보내지 않고 기준만
//! 옮긴다(플러그인은 시작할 때 현재 값을 읽는다). GUI 는 `App::settle_settings_saves`, headless 는 메인
//! 루프가 부른다. 종료 단계의 결과 회수는 부르지 않는다.

use std::collections::{BTreeMap, BTreeSet};

use tasty_host_plugin::manager::HostEventDelivery;
use tasty_plugin_protocol::events::payloads::PluginSettingsChanged;
use tasty_settings::PluginSettingValue;

use crate::app::files::file_writer::{PluginSettingsAll, SettingsSaves};
use crate::plugin::PluginManager;

/// owner unicast 이벤트 키.
pub(crate) const PLUGIN_SETTINGS_CHANGED: &str = "plugin.settings_changed";

/// 한 플러그인 설정의 바뀐 키·지운 키. 같으면 `None`.
pub(crate) fn plugin_change(
    before: Option<&BTreeMap<String, PluginSettingValue>>,
    after: Option<&BTreeMap<String, PluginSettingValue>>,
) -> Option<PluginSettingsChanged> {
    let empty = BTreeMap::new();
    let before = before.unwrap_or(&empty);
    let after = after.unwrap_or(&empty);
    let changed: BTreeMap<String, serde_json::Value> = after
        .iter()
        .filter(|(k, v)| before.get(*k) != Some(*v))
        .map(|(k, v)| {
            let value = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
            (k.clone(), value)
        })
        .collect();
    let removed: Vec<String> = before
        .keys()
        .filter(|k| !after.contains_key(*k))
        .cloned()
        .collect();
    (!changed.is_empty() || !removed.is_empty())
        .then_some(PluginSettingsChanged { changed, removed })
}

/// 두 설정에서 설정이 바뀐 플러그인과 그 변경.
pub(crate) fn plugin_changes(
    before: &PluginSettingsAll,
    after: &PluginSettingsAll,
) -> Vec<(String, PluginSettingsChanged)> {
    let ids: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    ids.into_iter()
        .filter_map(|id| plugin_change(before.get(id), after.get(id)).map(|c| (id.clone(), c)))
        .collect()
}

/// 쓰기에 성공한 저장을 revision 순서로 기준과 비교해 바뀐 플러그인에 보낸다. 송신 큐에 넣은 플러그인
/// id 를 보낸 순서대로 돌려준다. 기준이 아직 없으면 첫 기록을 기준으로 삼고 보내지 않는다.
pub(crate) fn announce_written_plugin_settings(
    saves: &mut SettingsSaves,
    mut manager: Option<&mut PluginManager>,
) -> Vec<String> {
    let mut sent = Vec::new();
    for written in saves.take_written() {
        let changes = match saves.plugin_baseline() {
            // 순서 보류로 생기지 않지만, 이미 알린 기준보다 앞선 기록은 버린다.
            Some(base) if written.revision <= base.revision => continue,
            Some(base) => plugin_changes(&base.plugin_settings, &written.plugin_settings),
            None => Vec::new(),
        };
        for (plugin_id, change) in changes {
            let delivery = manager
                .as_deref_mut()
                .map_or(HostEventDelivery::Unreachable, |m| {
                    m.try_emit_host_event_to_plugin(
                        &plugin_id,
                        PLUGIN_SETTINGS_CHANGED,
                        &change,
                        tasty_plugin_protocol::EventScope::System,
                    )
                });
            match delivery {
                HostEventDelivery::Queued => sent.push(plugin_id),
                other => tracing::debug!(
                    plugin_id,
                    revision = written.revision,
                    ?other,
                    "plugin settings change was not delivered; the plugin reads its settings when it starts"
                ),
            }
        }
        saves.set_plugin_baseline(written);
    }
    sent
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::app::files::file_writer::WrittenSettings;

    struct Memory;
    impl tasty_settings::SettingsStorage for Memory {
        fn load(&self) -> tasty_settings::Settings {
            tasty_settings::Settings::default()
        }
        fn save(&self, _settings: &tasty_settings::Settings) -> anyhow::Result<()> {
            Ok(())
        }
    }

    const A: &str = "com.example.a";
    const B: &str = "com.example.b";

    fn text(v: &str) -> PluginSettingValue {
        PluginSettingValue::Text(v.to_string())
    }

    fn all(entries: &[(&str, &str, &str)]) -> PluginSettingsAll {
        let mut out = PluginSettingsAll::new();
        for (id, key, value) in entries {
            out.entry(id.to_string())
                .or_default()
                .insert(key.to_string(), text(value));
        }
        out
    }

    fn saves_with(baseline: PluginSettingsAll) -> SettingsSaves {
        let mut saves = SettingsSaves::new(None, Arc::new(Memory));
        saves.seed_plugin_baseline(&baseline);
        saves
    }

    fn save(saves: &mut SettingsSaves, plugin_settings: PluginSettingsAll) {
        let settings = tasty_settings::Settings {
            plugin_settings,
            ..Default::default()
        };
        saves.submit(settings, None, None);
    }

    /// A·B 가 함께 실행 중인 매니저와 두 stub 의 수신단.
    fn running(ids: &[&str]) -> (PluginManager, Vec<tasty_host_plugin::manager::CallerStub>) {
        let mut manager = PluginManager::with_registries(
            Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            Arc::new(crate::file::format::FileFormatRegistry::new()),
            Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let stubs = ids
            .iter()
            .map(|id| manager.attach_caller_stub_for_test(id))
            .collect();
        (manager, stubs)
    }

    /// 정수 변형 값의 변경은 JSON 정수로 나가고 2^53 밖·i64 양 끝도 그대로다. 값이 같아도 꼴이 실수에서
    /// 정수로 바뀌면 플러그인이 읽는 JSON 이 달라지므로 변경으로 알린다.
    #[test]
    fn an_integer_change_goes_out_as_a_json_integer() {
        let one = |v: PluginSettingValue| BTreeMap::from([("n".to_string(), v)]);
        for stored in [12, 9_007_199_254_740_993, i64::MAX, i64::MIN] {
            let change = plugin_change(None, Some(&one(PluginSettingValue::Integer(stored))))
                .expect("a new key");
            let wire = serde_json::to_string(&change.changed["n"]).unwrap();
            assert_eq!(wire, stored.to_string());
        }
        let same = one(PluginSettingValue::Integer(12));
        assert!(plugin_change(Some(&same), Some(&same.clone())).is_none());
        let reshaped = plugin_change(Some(&one(PluginSettingValue::Number(12.0))), Some(&same))
            .expect("the JSON form changed");
        assert_eq!(serde_json::to_string(&reshaped.changed["n"]).unwrap(), "12");
    }

    #[test]
    fn only_the_plugin_whose_settings_changed_is_listed() {
        let before = all(&[(A, "mode", "slow"), (B, "path", "/bin")]);
        let after = all(&[(A, "mode", "fast"), (B, "path", "/bin")]);
        let changes = plugin_changes(&before, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, A);
        assert_eq!(
            changes[0].1,
            PluginSettingsChanged {
                changed: [("mode".to_string(), serde_json::json!("fast"))].into(),
                removed: vec![],
            }
        );
        assert!(plugin_changes(&before, &before.clone()).is_empty());
    }

    #[test]
    fn removed_keys_and_a_removed_plugin_are_changes() {
        let before = all(&[(A, "mode", "slow"), (A, "path", "/bin"), (B, "path", "/b")]);
        let after = all(&[(A, "mode", "slow")]);
        let changes = plugin_changes(&before, &after);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].1.removed, vec!["path".to_string()]);
        assert!(changes[0].1.changed.is_empty());
        assert_eq!(changes[1].0, B);
        assert_eq!(changes[1].1.removed, vec!["path".to_string()]);
    }

    #[test]
    fn a_written_change_reaches_only_its_plugin_once() {
        let (mut manager, _stubs) = running(&[A, B]);
        let mut saves = saves_with(all(&[(A, "mode", "slow"), (B, "path", "/bin")]));
        save(&mut saves, all(&[(A, "mode", "fast"), (B, "path", "/bin")]));
        assert_eq!(
            announce_written_plugin_settings(&mut saves, Some(&mut manager)),
            vec![A.to_string()]
        );
        // 같은 값을 다시 저장하면 알리지 않는다.
        save(&mut saves, all(&[(A, "mode", "fast"), (B, "path", "/bin")]));
        assert!(announce_written_plugin_settings(&mut saves, Some(&mut manager)).is_empty());
    }

    #[test]
    fn every_written_revision_is_compared_in_order() {
        let (mut manager, _stubs) = running(&[A]);
        let mut saves = saves_with(all(&[(A, "mode", "a")]));
        // A → B → A 가 한 회차에 거둬져도 두 번 알린다.
        save(&mut saves, all(&[(A, "mode", "b")]));
        save(&mut saves, all(&[(A, "mode", "a")]));
        assert_eq!(
            announce_written_plugin_settings(&mut saves, Some(&mut manager)),
            vec![A.to_string(), A.to_string()]
        );
    }

    #[test]
    fn a_record_older_than_the_baseline_is_dropped() {
        let (mut manager, _stubs) = running(&[A]);
        let mut saves = saves_with(all(&[(A, "mode", "a")]));
        save(&mut saves, all(&[(A, "mode", "b")]));
        saves.set_plugin_baseline(WrittenSettings {
            revision: 5,
            plugin_settings: all(&[(A, "mode", "a")]),
        });
        assert!(announce_written_plugin_settings(&mut saves, Some(&mut manager)).is_empty());
        assert_eq!(saves.plugin_baseline().map(|b| b.revision), Some(5));
    }

    #[test]
    fn without_a_running_plugin_only_the_baseline_moves() {
        let mut saves = saves_with(all(&[(A, "mode", "a")]));
        save(&mut saves, all(&[(A, "mode", "b")]));
        // 매니저가 없거나(부팅 전) 프로세스가 없으면(종료 요청 뒤·미실행) 보내지 않는다.
        assert!(announce_written_plugin_settings(&mut saves, None).is_empty());
        let (mut manager, _stubs) = running(&[]);
        save(&mut saves, all(&[(A, "mode", "c")]));
        assert!(announce_written_plugin_settings(&mut saves, Some(&mut manager)).is_empty());
        let base = saves.plugin_baseline().expect("baseline");
        assert_eq!(base.revision, 2);
        assert_eq!(base.plugin_settings, all(&[(A, "mode", "c")]));
        // 대조: 같은 기록을 실행 중인 대상과 거두면 보낸다.
        let (mut manager, _stubs) = running(&[A]);
        save(&mut saves, all(&[(A, "mode", "d")]));
        assert_eq!(
            announce_written_plugin_settings(&mut saves, Some(&mut manager)),
            vec![A.to_string()]
        );
    }

    #[test]
    fn a_failed_write_sends_nothing_and_the_next_success_sends_once() {
        struct FailOnce(std::sync::Mutex<bool>);
        impl tasty_settings::SettingsStorage for FailOnce {
            fn load(&self) -> tasty_settings::Settings {
                tasty_settings::Settings::default()
            }
            fn save(&self, _settings: &tasty_settings::Settings) -> anyhow::Result<()> {
                if std::mem::take(&mut *self.0.lock().unwrap()) {
                    anyhow::bail!("disk full");
                }
                Ok(())
            }
        }
        let (mut manager, _stubs) = running(&[A]);
        let mut saves = SettingsSaves::new(None, Arc::new(FailOnce(true.into())));
        saves.seed_plugin_baseline(&all(&[(A, "mode", "a")]));
        save(&mut saves, all(&[(A, "mode", "b")]));
        assert!(announce_written_plugin_settings(&mut saves, Some(&mut manager)).is_empty());
        save(&mut saves, all(&[(A, "mode", "b")]));
        assert_eq!(
            announce_written_plugin_settings(&mut saves, Some(&mut manager)),
            vec![A.to_string()]
        );
    }
}
