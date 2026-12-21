//! 헤드리스의 기동 입구(attach 의 전체 기동, `plugin.enable` 요청)로 실제 프로세스를 띄운 뒤, 헤드리스 pump 가 그
//! 기동의 기록을 꺼내 엔진 메모리와 저장을 그 선언에 맞추는지 잰다. 시험 플러그인은 python 실행 파일이라 Unix
//! 에서만 돈다.
#![cfg(unix)]

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_settings::PluginSettingValue;

use super::pump_plugins;
use crate::app::plugins::plugin_settings_conform::test_support::{self as plugin, ID};

struct Fixture {
    app: crate::app::App,
    session: crate::runtime::engine::engine_session::EngineSession,
    state: crate::state::RequestContext,
    dir: PathBuf,
    _home: crate::test_support::IsolatedHome,
}

/// 홈에 시험 플러그인(`n` 0~10)을 둔 헤드리스 App. 매니저는 아직 없고 엔진의 `n` 은 범위 밖 `15.5` 다.
fn fixture(enabled: bool) -> Fixture {
    let guard = crate::test_support::IsolatedHome::new();
    // 시험 빌드의 엔진은 이 스레드에 제 홈을 세운다. 매니저는 그 홈에서 플러그인을 찾는다.
    let mut session =
        crate::runtime::engine::engine_session::EngineSession::new(80, 24, Arc::new(|| {}))
            .expect("engine");
    let (events_tx, _events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
    let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
        .expect("headless app");
    let home = plugin::current_home();
    let dir = plugin::install_in_home(&home, 10, enabled);
    app.services = plugin::services_in(&home);
    session.runtime.waker_factory = Some(Arc::new(tasty_terminal::waker_factory::NoopWakerFactory));
    session.runtime.settings = plugin::settings_with(PluginSettingValue::Number(15.5));
    let state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    Fixture {
        app,
        session,
        state,
        dir,
        _home: guard,
    }
}

impl Fixture {
    fn stored(&self) -> Option<PluginSettingValue> {
        self.session
            .as_ref()
            .read()
            .settings
            .plugin_setting(ID, "n")
            .cloned()
    }

    fn submitted(&self) -> Option<PluginSettingValue> {
        self.app
            .services
            .latest_settings()
            .and_then(|s| s.plugin_setting(ID, "n").cloned())
    }

    /// 헤드리스 루프의 한 바퀴: 끝난 파일 작업을 마무리하고 미룬 답을 보내고, IPC 를 받고, 게이트에 선 요청을 잇고, 플러그인을 pump 한다.
    fn turn(&mut self) {
        self.app.services.poll_file_writer();
        self.app.finish_plugin_files();
        self.app
            .services
            .poll_memory_replies(self.app.plugin_manager.as_mut());
        crate::intent::headless::settle_settings_saves(&mut self.app.services);
        let flow = crate::boot::headless_dispatch::pump_ipc(
            &mut self.app,
            &mut self.state,
            &mut self.session,
        );
        assert!(flow.is_continue());
        let flow = crate::boot::headless_dispatch::advance_request_gates(
            &mut self.app,
            &mut self.state,
            &mut self.session,
        );
        assert!(flow.is_continue());
        pump_plugins(
            &mut self.app,
            &mut self.state,
            &mut self.session.borrow_mut(),
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(manager) = self.app.plugin_manager.as_mut() {
            manager.shutdown_all();
        }
    }
}

/// Given 홈에 켜진 시험 플러그인, When attach 요청이 플러그인 전체를 띄우고 다음 헤드리스 pump, Then 엔진 메모리와
/// 저장에 넣은 설정이 띄운 선언에 맞춘 `10` 이다.
#[test]
fn an_attach_start_is_conformed_by_the_next_pump() {
    let mut fx = fixture(true);
    fx.app
        .stream_inbound_tx
        .send(tasty_ipc::stream_hub::StreamInbound::AttachRequest {
            client_id: 1,
            target_surface_id: u32::MAX,
        })
        .expect("stream inbound");
    crate::boot::headless_stream::handle_stream_ready(
        &mut fx.app,
        &mut fx.state,
        &mut fx.session.borrow_mut(),
    );
    assert!(
        fx.app
            .plugin_manager
            .as_ref()
            .is_some_and(|mgr| mgr.has_start_records()),
        "attach 가 플러그인을 띄우지 않았다"
    );
    pump_plugins(&mut fx.app, &mut fx.state, &mut fx.session.borrow_mut());
    assert_eq!(fx.stored(), Some(PluginSettingValue::Integer(10)));
    assert_eq!(fx.submitted(), Some(PluginSettingValue::Integer(10)));
    assert_eq!(plugin::wait_started_pids(&fx.dir, 1).len(), 1);
}

/// Given 홈에 꺼진 시험 플러그인, When `plugin.enable` 요청이 설정을 쓰고 그 플러그인을 띄운 뒤 헤드리스 루프가 돎,
/// Then 요청이 성공하고 엔진 메모리와 저장에 넣은 설정이 띄운 선언에 맞춘 `10` 이다.
#[test]
fn a_plugin_enable_request_start_is_conformed_by_the_next_pump() {
    let mut fx = fixture(false);
    let server = crate::adapters::test::mock_ipc_server::MockIpcServer::new();
    let injector = tasty_ipc::host_call::HostIpcInjector::new(server.tx_clone(), Arc::new(|| {}));
    fx.app.hub.ipc_server = Some(Box::new(server));
    let call = std::thread::spawn(move || {
        injector.dispatch(
            "plugin.enable",
            serde_json::json!({ "id": ID }),
            Duration::from_secs(30),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    // 기한 뒤 마지막 확인은 루프를 돌리지 않고 답과 메모리만 본다.
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last {
                fx.turn();
            }
            call.is_finished() && fx.stored() == Some(PluginSettingValue::Integer(10))
        }),
        "plugin.enable 의 기동이 맞춰지지 않았다: {:?}",
        fx.stored()
    );
    call.join()
        .expect("enable caller")
        .expect("plugin.enable reply");
    assert_eq!(plugin::wait_started_pids(&fx.dir, 1).len(), 1);
    assert_eq!(fx.submitted(), Some(PluginSettingValue::Integer(10)));
}

/// Given 전체 기동을 거치지 않은 헤드리스와, 항목 이름을 제 언어 파일로 번역한 시험 플러그인(저장값 `n` 은 범위 밖),
/// When `plugin.enable` 요청이 그 플러그인을 띄워 맞춤이 값을 바꿈, Then 바꾼 값 경고의 항목 이름이 키가 아니라
/// 플러그인의 번역이다.
#[test]
fn a_plugin_enable_start_warns_with_the_plugins_translation() {
    crate::i18n::init("en");
    // 언어 카탈로그는 프로세스 전체가 같이 쓰고 플러그인 id 로 나뉜다. 다른 시험과 겹치지 않는 id 와 키를 쓴다.
    const OWN: &str = "com.example.start-conform-i18n";
    const LABEL_KEY: &str = "x.start_conform_i18n_label";
    const LABEL: &str = "Start conform limit";
    let mut fx = fixture(false);
    let dir = plugin::current_home().join_local("plugins").join_local(OWN);
    plugin::write_plugin(&dir, 10);
    let manifest = plugin::manifest(10)
        .replace(&format!("id = \"{ID}\""), &format!("id = \"{OWN}\""))
        .replace(
            "label_key = \"x.n\"",
            &format!("label_key = \"{LABEL_KEY}\""),
        );
    std::fs::write(dir.join_local("tasty-plugin.toml"), manifest).expect("manifest");
    std::fs::create_dir_all(dir.join_local("lang")).expect("lang dir");
    std::fs::write(
        dir.join_local("lang").join_local("en.toml"),
        format!("[x]\nstart_conform_i18n_label = \"{LABEL}\"\n"),
    )
    .expect("en.toml");
    fx.session
        .runtime
        .settings
        .set_plugin_setting(OWN, "n", PluginSettingValue::Number(15.5));
    let stored = |fx: &Fixture| {
        fx.session
            .as_ref()
            .read()
            .settings
            .plugin_setting(OWN, "n")
            .cloned()
    };

    let server = crate::adapters::test::mock_ipc_server::MockIpcServer::new();
    let injector = tasty_ipc::host_call::HostIpcInjector::new(server.tx_clone(), Arc::new(|| {}));
    fx.app.hub.ipc_server = Some(Box::new(server));
    let call = std::thread::spawn(move || {
        injector.dispatch(
            "plugin.enable",
            serde_json::json!({ "id": OWN }),
            Duration::from_secs(30),
        )
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    assert!(
        tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(1), |last| {
            if !last {
                fx.turn();
            }
            call.is_finished() && stored(&fx) == Some(PluginSettingValue::Integer(10))
        }),
        "plugin.enable 의 기동이 맞춰지지 않았다: {:?}",
        stored(&fx)
    );
    call.join()
        .expect("enable caller")
        .expect("plugin.enable reply");

    // 경고는 workspace 가 있는 엔진에 옮겨 본문을 읽는다.
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    fx.app.services.plugin_settings_notices.deliver(&mut engine);
    let bodies: Vec<String> = engine
        .live
        .notifications
        .all()
        .chain(fx.session.as_ref().read().live.notifications.all())
        .map(|n| n.body.clone())
        .collect();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert!(
        bodies[0].contains(LABEL) && !bodies[0].contains(LABEL_KEY),
        "the warning names the item with the plugin's translation: {}",
        bodies[0]
    );
}
