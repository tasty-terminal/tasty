//! 헤드리스 pump 가 기동 기록을 꺼내 저장값을 그 기동의 선언에 맞춘 뒤 같은 회차의 플러그인 IPC 를 처리하는지,
//! 맞춘 값이 엔진 메모리와 설정 저장에 같은지 실제 `pump_plugins` 로 잰다. 플러그인은 기동 기록을 쌓은 호출자 stub 이다.

use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};

use serde_json::{Value, json};
use tasty_host_plugin::manager::CallerStub;
use tasty_settings::PluginSettingValue;

use super::pump_plugins;

const PLUGIN: &str = "com.example.headless-conform";
const P53: i64 = 1 << 53;

/// 정수 선언 number `n`(0~10), select `s`, `default` 가 2^53 밖 정수인 `big`, `default` 가 NaN 인 `nan`.
fn package() -> tasty_plugin_manifest::PluginPackage {
    let manifest = format!(
        r#"
manifest_version = 1
id = "{PLUGIN}"
name = "Conform"
version = "1.0.0"
api_version = "1"
[entry]
type = "process"
command = "entry.sh"

[[contributes.settings_pages]]
id = "p"
title_key = "x.p"
category = "plugin"

[[contributes.settings_pages.items]]
kind = "number"
id = "n"
label_key = "x.n"
storage_key = "n"
default = 3
min = 0
max = 10
integer = true

[[contributes.settings_pages.items]]
kind = "select"
id = "s"
label_key = "x.s"
storage_key = "s"
default = "a"
options = [{{ value = "a", label_key = "x.a" }}, {{ value = "b", label_key = "x.b" }}]

[[contributes.settings_pages.items]]
kind = "number"
id = "big"
label_key = "x.big"
storage_key = "big"
default = 9007199254740993
integer = true

[[contributes.settings_pages.items]]
kind = "number"
id = "nan"
label_key = "x.nan"
storage_key = "nan"
default = nan
min = 0.0
"#
    );
    tasty_plugin_manifest::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/headless-conform"),
        manifest: toml::from_str(&manifest).expect("fixture manifest"),
    }
}

struct Fixture {
    app: crate::app::App,
    session: crate::runtime::engine::engine_session::EngineSession,
    state: crate::state::RequestContext,
    saves: crate::app::plugins::plugin_settings_conform::test_support::SaveLog,
    _home: crate::test_support::IsolatedHome,
}

fn fixture() -> Fixture {
    let home = crate::test_support::IsolatedHome::new();
    // 시험 빌드의 엔진은 이 스레드에 제 홈을 세운다. 설정 파일은 그 뒤의 홈에 있다.
    let session =
        crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
            .expect("engine");
    let (events_tx, _events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
    let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
        .expect("headless app");
    let root = tasty_utils::path::tasty_home().expect("isolated home");
    // 설정 저장이 그 홈의 파일에 쓰이게 한다(저장은 홈 override 가 없는 worker 스레드에서 돈다).
    let (services, saves) =
        crate::app::plugins::plugin_settings_conform::test_support::services_logging_in(&root);
    app.services = services;
    app.plugin_manager = Some(crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    ));
    let state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    Fixture {
        app,
        session,
        state,
        saves,
        _home: home,
    }
}

impl Fixture {
    fn manager(&mut self) -> &mut crate::plugin::PluginManager {
        self.app.plugin_manager.as_mut().expect("manager")
    }

    fn store(&mut self, pairs: &[(&str, PluginSettingValue)]) {
        let values: BTreeMap<String, PluginSettingValue> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        self.session
            .borrow_mut()
            .runtime
            .settings
            .plugin_settings
            .insert(PLUGIN.into(), values);
    }

    fn stored(&self, key: &str) -> Option<PluginSettingValue> {
        self.session
            .as_ref()
            .read()
            .settings
            .plugin_setting(PLUGIN, key)
            .cloned()
    }

    /// 마지막으로 저장에 넣은 설정의 값.
    fn submitted(&self, key: &str) -> Option<PluginSettingValue> {
        self.app
            .services
            .latest_settings()
            .and_then(|s| s.plugin_setting(PLUGIN, key).cloned())
    }

    /// 플러그인이 `settings.get_plugin_setting` 을 부른 것처럼 호출을 넣는다.
    fn queue_reads(&mut self, keys: &[&str]) {
        for (i, key) in keys.iter().enumerate() {
            self.manager().queue_plugin_call_for_test(
                PLUGIN,
                i as u64 + 1,
                "settings.get_plugin_setting",
                json!({ "storage_key": key }),
            );
        }
    }

    /// 헤드리스 루프처럼 pump 한 뒤, 요청 게이트에 선 플러그인 호출을 끝까지 진행한다.
    fn pump(&mut self) {
        pump_plugins(
            &mut self.app,
            &mut self.state,
            &mut self.session.borrow_mut(),
        );
        // 첫 진행 앞에도 기한을 본다. 기한 뒤 마지막 확인은 advance 없이 게이트만 본다.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut started = false;
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |last| {
                if self.app.gate_queue.is_empty() {
                    return true;
                }
                if !last
                    && (std::mem::replace(&mut started, true)
                        || std::time::Instant::now() < deadline)
                {
                    tasty_utils::time::sleep(std::time::Duration::from_millis(1));
                    let flow = crate::boot::headless_dispatch::advance_request_gates(
                        &mut self.app,
                        &mut self.state,
                        &mut self.session,
                    );
                    assert!(flow.is_continue());
                }
                self.app.gate_queue.is_empty()
            }),
            "a gated plugin call never finished"
        );
    }
}

impl Fixture {
    /// 헤드리스 루프처럼 끝난 설정 저장을 거두고, 파일에 쓰인 저장의 플러그인 설정 변경을 알린다. 저장소가 저장
    /// `count` 건을 마치고 그 결과가 정산될 때까지 돌고, 저장소가 적은 결과를 돌려준다.
    fn settle_saves(&mut self, count: usize) -> Vec<Result<(), String>> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        // 기한 뒤 마지막 확인은 거두기·알리기 없이 적힌 결과만 본다.
        assert!(
            tasty_utils::test_wait::holds_by_every(
                deadline,
                std::time::Duration::from_millis(1),
                |last| {
                    if !last {
                        self.app.services.poll_file_writer();
                        crate::intent::headless::settle_settings_saves(&mut self.app.services);
                        crate::app::settings::settings_change::plugin_changes::announce_written_plugin_settings(
                            self.app.services.settings_saves_mut(),
                            self.app.plugin_manager.as_mut(),
                        );
                    }
                    self.saves.lock().expect("save log").len() >= count
                        && self.app.services.settings_save_status().pending == 0
                }
            ),
            "settings saves never settled"
        );
        let saves = std::mem::take(&mut *self.saves.lock().expect("save log"));
        let here = tasty_settings::Settings::config_path();
        saves
            .into_iter()
            .map(|(path, saved)| {
                assert_eq!(path, here, "저장이 이 시험의 설정 파일이 아닌 곳에 쓰였다");
                saved
            })
            .collect()
    }

    /// 격리 홈의 설정 파일을 다시 읽은 값.
    fn saved(&self, key: &str) -> Option<PluginSettingValue> {
        tasty_settings::Settings::load()
            .plugin_setting(PLUGIN, key)
            .cloned()
    }
}

/// stub 이 받은 `plugin.settings_changed` 이벤트마다 그 `changed` 묶음.
fn settings_changed(stub: &CallerStub) -> Vec<Value> {
    fn find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
        match value {
            Value::Object(map) => map
                .get(key)
                .or_else(|| map.values().find_map(|v| find(v, key))),
            Value::Array(items) => items.iter().find_map(|v| find(v, key)),
            _ => None,
        }
    }
    stub.drain_requests()
        .into_iter()
        .filter(|(_, params)| params.to_string().contains("plugin.settings_changed"))
        .filter_map(|(_, params)| find(&params, "changed").cloned())
        .collect()
}

/// 회신을 call_id 순서의 `value` 로.
fn read_values(stub: &CallerStub) -> Vec<Value> {
    let mut replies = stub.drain_requests();
    replies.sort_by_key(|(_, params)| params["call_id"].as_u64());
    replies
        .into_iter()
        .map(|(method, params)| {
            assert_eq!(
                method, "ipc.result",
                "플러그인에 회신 밖의 요청이 갔다: {params}"
            );
            params["result"]["value"].clone()
        })
        .collect()
}

/// Given 기동 기록과 같은 회차에 들어온 그 플러그인의 첫 설정 읽기, When 헤드리스 pump, Then 회신은 맞춘 값이고
/// 엔진 메모리와 저장에 넣은 설정이 같은 값이다. 플러그인에는 회신 밖의 요청이 가지 않는다.
#[test]
fn the_first_read_in_the_start_round_sees_the_conformed_values() {
    let mut fx = fixture();
    fx.store(&[
        ("n", PluginSettingValue::Number(15.5)),
        ("s", PluginSettingValue::Text("zzz".into())),
        ("other", PluginSettingValue::Text("kept".into())),
    ]);
    let stub = fx.manager().start_caller_stub_for_test(&package());
    fx.queue_reads(&["n", "s", "other"]);
    fx.pump();

    assert_eq!(
        read_values(&stub),
        vec![json!(10), json!("a"), json!("kept")]
    );
    for (key, want) in [
        ("n", PluginSettingValue::Integer(10)),
        ("s", PluginSettingValue::Text("a".into())),
        ("other", PluginSettingValue::Text("kept".into())),
    ] {
        assert_eq!(fx.stored(key), Some(want.clone()), "엔진 {key}");
        assert_eq!(fx.submitted(key), Some(want), "저장 {key}");
    }
}

/// 빈 엔진에도 기동 회차에 맞춤 경고 한 건을 남긴다. 다음 pump에서 중복되지 않는다.
#[test]
fn the_start_round_posts_one_warning_for_the_replaced_values() {
    crate::i18n::init("en");
    let mut fx = fixture();
    assert!(
        fx.session.borrow_mut().workspace_at(0).is_none(),
        "the fixture engine starts without a workspace"
    );
    fx.store(&[
        ("n", PluginSettingValue::Number(15.5)),
        ("s", PluginSettingValue::Text("zzz".into())),
    ]);
    let _stub = fx.manager().start_caller_stub_for_test(&package());
    fx.pump();
    assert!(!fx.app.services.plugin_settings_notices.has_pending());
    let rows = crate::ipc::handler::observe::notification::handle_notification_list(
        &fx.session.as_ref(),
        json!(1),
    )
    .result
    .unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["source_kind"], "plugin");
    assert_eq!(rows[0]["plugin_id"], PLUGIN);
    assert_eq!(rows[0]["workspace_id"], serde_json::Value::Null);
    assert_eq!(rows[0]["surface_id"], serde_json::Value::Null);
    assert_eq!(rows[0]["body"], "");
    fx.pump();
    fx.pump();
    let titles: Vec<String> = fx
        .session
        .borrow_mut()
        .live
        .notifications
        .all()
        .map(|n| n.title.clone())
        .collect();
    assert_eq!(
        titles,
        [crate::i18n::t_fmt(
            "plugin_notice.settings_changed_title",
            PLUGIN
        )]
    );
}

/// Given 이미 맞는 2^53 밖 정수와 i64 끝값, When 기동 pump, Then 첫 읽기가 그 정확한 정수이고 저장을 넣지 않는다.
#[test]
fn exact_integers_that_already_fit_are_read_back_unchanged() {
    for value in [P53 + 1, i64::MAX, i64::MIN] {
        let mut fx = fixture();
        fx.store(&[("big", PluginSettingValue::Integer(value))]);
        let stub = fx.manager().start_caller_stub_for_test(&package());
        fx.queue_reads(&["big"]);
        fx.pump();
        assert_eq!(read_values(&stub), vec![json!(value)]);
        assert_eq!(fx.stored("big"), Some(PluginSettingValue::Integer(value)));
        assert!(
            fx.app.services.latest_settings().is_none(),
            "바뀐 것이 없는데 저장을 넣었다"
        );
    }
}

/// Given 형이 맞지 않는 저장값, When 기동 pump, Then 2^53 밖 정수 `default` 가 정확히 엔진·저장·첫 읽기에 들어간다.
#[test]
fn a_large_integer_default_replaces_a_mismatched_value_exactly() {
    let mut fx = fixture();
    fx.store(&[("big", PluginSettingValue::Text("x".into()))]);
    let stub = fx.manager().start_caller_stub_for_test(&package());
    fx.queue_reads(&["big"]);
    fx.pump();
    assert_eq!(read_values(&stub), vec![json!(P53 + 1)]);
    assert_eq!(fx.stored("big"), Some(PluginSettingValue::Integer(P53 + 1)));
    assert_eq!(
        fx.submitted("big"),
        Some(PluginSettingValue::Integer(P53 + 1))
    );
    // 맞추기 전 값을 기준으로 둔 저장이 파일에 쓰이면 그 플러그인에 정확한 정수로 변경을 알린다.
    assert_eq!(fx.settle_saves(1), vec![Ok(())]);
    assert_eq!(fx.saved("big"), Some(PluginSettingValue::Integer(P53 + 1)));
    assert_eq!(settings_changed(&stub), vec![json!({ "big": P53 + 1 })]);
}

/// Given NaN 이 `default` 인 항목에 형이 맞지 않는 저장값, When 기동 pump, Then 엔진·저장·파일 값은 NaN 이고 첫 읽기와
/// 변경 이벤트는 JSON null 이다.
#[test]
fn a_nan_default_is_stored_as_nan_and_read_as_null() {
    let mut fx = fixture();
    fx.store(&[("nan", PluginSettingValue::Text("x".into()))]);
    let stub = fx.manager().start_caller_stub_for_test(&package());
    fx.queue_reads(&["nan"]);
    fx.pump();
    assert_eq!(read_values(&stub), vec![Value::Null]);
    assert!(matches!(fx.stored("nan"), Some(PluginSettingValue::Number(v)) if v.is_nan()));
    assert!(matches!(fx.submitted("nan"), Some(PluginSettingValue::Number(v)) if v.is_nan()));
    assert_eq!(fx.settle_saves(1), vec![Ok(())]);
    assert!(matches!(fx.saved("nan"), Some(PluginSettingValue::Number(v)) if v.is_nan()));
    assert_eq!(settings_changed(&stub), vec![json!({ "nan": null })]);
}

/// 같은 플러그인 id 의 `n` 상한만 `max` 로 바꾼 패키지(교체된 새 판).
fn package_with_max(max: i64) -> tasty_plugin_manifest::PluginPackage {
    let mut pkg = package();
    for item in &mut pkg.manifest.contributes.settings_pages[0].items {
        if let tasty_plugin_manifest::SettingsItemDecl::Number { id, max: bound, .. } = item
            && id == "n"
        {
            *bound = Some(max.into());
        }
    }
    pkg
}

/// Given 옛 판(`max=10`)의 기동 기록을 꺼내기 전에 새 판(`max=100`)이 다시 떴고 저장값 `80` 은 새 판에 맞음,
/// When pump, Then 옛 기동의 선언으로 맞추지 않아 `80` 이 남는다.
#[test]
fn a_start_record_of_a_replaced_process_changes_nothing() {
    let mut fx = fixture();
    fx.store(&[("n", PluginSettingValue::Integer(80))]);
    let _old = fx.manager().start_caller_stub_for_test(&package());
    let stub = fx
        .manager()
        .start_caller_stub_for_test(&package_with_max(100));
    fx.queue_reads(&["n"]);
    fx.pump();
    assert_eq!(read_values(&stub), vec![json!(80)]);
    assert_eq!(fx.stored("n"), Some(PluginSettingValue::Integer(80)));
    assert!(fx.app.services.latest_settings().is_none());
}

impl Fixture {
    /// `pairs` 를 설정 파일에 쓰고 다시 읽은 설정(그 파일을 관찰한 설정)을 엔진에 둔다. Tasty 가 시작할 때 파일을
    /// 읽는 것과 같다.
    fn load_from_file(&mut self, pairs: &[(&str, PluginSettingValue)]) {
        self.store(pairs);
        let settings = self.session.as_ref().read().settings.clone();
        settings.save().expect("write settings file");
        self.session.borrow_mut().runtime.settings = tasty_settings::Settings::load();
    }
}

fn config_file() -> String {
    std::fs::read_to_string(tasty_settings::Settings::config_path().expect("config path"))
        .expect("settings file")
}

fn rejected_outside(saved: &[Result<(), String>]) -> bool {
    matches!(saved, [Err(error)] if error.contains("changed outside"))
}

/// Given 엔진이 읽은 뒤 밖에서 바뀐 설정 파일, When 기동 pump, Then 엔진 메모리와 플러그인의 첫 읽기는 맞춘 값이고
/// 파일 쓰기는 거절돼 밖의 편집이 남는다. 같은 관찰을 가진 뒤의 저장도 거절돼 밖의 편집을 덮지 않는다.
#[test]
fn a_file_changed_outside_keeps_its_edit_while_this_run_uses_the_conformed_value() {
    let mut fx = fixture();
    fx.load_from_file(&[("n", PluginSettingValue::Number(15.5))]);
    let outside = format!("# edited outside\n{}", config_file());
    std::fs::write(
        tasty_settings::Settings::config_path().expect("config path"),
        &outside,
    )
    .expect("edit outside");
    let stub = fx.manager().start_caller_stub_for_test(&package());
    fx.queue_reads(&["n"]);
    fx.pump();

    assert_eq!(read_values(&stub), vec![json!(10)]);
    assert_eq!(fx.stored("n"), Some(PluginSettingValue::Integer(10)));
    let saved = fx.settle_saves(1);
    assert!(rejected_outside(&saved), "{saved:?}");
    assert_eq!(config_file(), outside);

    let mut later = fx.session.as_ref().read().settings.clone();
    later.general.startup_command = "later-save".into();
    fx.app.services.submit_settings_save(later, None, None);
    let saved = fx.settle_saves(1);
    assert!(rejected_outside(&saved), "{saved:?}");
    assert_eq!(config_file(), outside);
}

/// Given 다음 시작에서 읽은 파일, When 기동 pump, Then 파일 값이 여전히 어긋나면 다시 맞춰 파일에 쓰고, 밖에서 맞는
/// 값으로 고쳤으면 맞추지 않고 저장도 넣지 않는다.
#[test]
fn the_next_start_conforms_again_only_when_the_file_value_still_does_not_fit() {
    for (in_file, want, writes) in [
        (
            PluginSettingValue::Number(15.5),
            PluginSettingValue::Integer(10),
            true,
        ),
        (
            PluginSettingValue::Integer(5),
            PluginSettingValue::Integer(5),
            false,
        ),
    ] {
        let mut fx = fixture();
        fx.load_from_file(&[("n", in_file.clone())]);
        let _stub = fx.manager().start_caller_stub_for_test(&package());
        fx.pump();
        assert_eq!(fx.stored("n"), Some(want.clone()), "{in_file:?}");
        if writes {
            assert_eq!(fx.settle_saves(1), vec![Ok(())]);
            assert_eq!(fx.saved("n"), Some(want));
        } else {
            assert!(
                fx.app.services.latest_settings().is_none(),
                "맞는 값인데 저장을 넣었다"
            );
            assert_eq!(fx.saved("n"), Some(in_file));
        }
    }
}
