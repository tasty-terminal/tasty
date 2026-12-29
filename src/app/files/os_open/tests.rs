//! 끝나지 않는 열기가 메인 루프와 다른 열기를 막지 않고, 결과가 요청한 곳으로 가는지 잰다. 열기는 시험이 쥔
//! 채널에서 멈춘다. App 시험의 조건은 `plugin_popup_ipc_tests.rs` 머리말과 같다.

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::request_runs::{RunState, begin, lookup};
use crate::view::main::role::RoleScope;

const PLUGIN: &str = "com.test.os-open";
const LIMIT: Duration = Duration::from_secs(30);

/// `slow`가 든 주소는 값을 놓을 때까지 끝나지 않고, `bad`가 든 주소는 실패한다.
fn held_opener() -> (mpsc::Sender<()>, impl Fn(&str) -> bool + Send + Sync) {
    let (release, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    (release, move |uri: &str| {
        if uri.contains("slow") {
            assert!(wait.lock().expect("one slow open").recv().is_err());
        }
        !uri.contains("bad")
    })
}

/// 결과를 거두며 조건을 기다린다. 다 거둔 결과의 처리는 제품과 같은 `poll_os_opens`가 한다.
fn poll_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let deadline = Instant::now() + LIMIT;
    loop {
        app.poll_os_opens();
        if done(app) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
}

/// 실제 창 하나와 플러그인 창을 연 App으로 `body`를 부른다. 이 스레드는 창 스레드로 표시한다.
fn with_window(body: impl FnOnce(&mut App, WindowId, &winit::event_loop::ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    crate::i18n::init("en");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    let mut body = Some(body);
    #[allow(deprecated)] // reason: Resumed 한 번의 ActiveEventLoop면 충분하다
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        let Some(body) = body.take() else {
            return;
        };
        let window =
            crate::app::attach::auto_attach::test_rig::restore_hidden_window(&mut app, active);
        tasty_utils::loop_thread::mark();
        body(&mut app, window, active);
    });
    assert!(body.is_none(), "the event loop never resumed");
    app.view.views.clear();
}

fn ask(app: &mut App, window: WindowId, uri: &str, run: Option<u64>) {
    let main = app.view.views.get_mut(&window).expect("the window");
    let main = main.main_in_mut(RoleScope::Workspace).expect("a MainView");
    main.state.pending_os_opens.push(WindowOpen {
        program: None,
        uri: uri.into(),
        failure: Some((format!("failed {uri}"), ToastScope::Window)),
        run,
        picked: Some(HandlerId::new(uri)),
    });
}

fn recent(app: &mut App, window: WindowId) -> Vec<String> {
    let main = app.view.views.get_mut(&window).expect("the window");
    let main = main.main_in_mut(RoleScope::Workspace).expect("a MainView");
    let picks = main.state.file_handler_recent.list();
    picks
        .iter()
        .map(|pick| pick.handler_id.to_string())
        .collect()
}

fn toasts(app: &mut App, window: WindowId) -> Vec<String> {
    let main = app.view.views.get_mut(&window).expect("the window");
    let main = main.main_in_mut(RoleScope::Workspace).expect("a MainView");
    let messages = main.state.toasts.messages();
    messages.into_iter().map(str::to_owned).collect()
}

fn state_of(run: u64) -> String {
    let run = lookup(run, None).expect("the run is kept");
    run["state"].as_str().expect("text").to_owned()
}

/// 끝나지 않는 열기가 있어도 다음 열기의 실패가 요청한 창에 뜨고 실행 기록이 끝난다. 연 핸들러만
/// 최근 선택에 남는다.
#[test]
fn a_stuck_open_holds_back_neither_the_window_nor_the_next_open() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_stuck_open_holds_back_neither_the_window_nor_the_next_open",
    ) {
        return;
    }
    with_window(|app, window, _| {
        let (release, opener) = held_opener();
        app.os_opens.set_opener(opener);
        let [slow, bad] = [(); 2].map(|()| begin("test", None, serde_json::Value::Null));
        ask(app, window, "https://slow", Some(slow));
        ask(app, window, "https://bad", Some(bad));
        poll_until(app, "the failed open never answered", |app| {
            toasts(app, window) == ["failed https://bad"]
        });
        assert_eq!(state_of(bad), RunState::Failed.as_str());
        assert_eq!(state_of(slow), "running");
        assert_eq!(recent(app, window), [""; 0], "a failed open is remembered");
        drop(release);
        poll_until(app, "the slow open never answered", |_| {
            state_of(slow) == RunState::Succeeded.as_str()
        });
        assert_eq!(toasts(app, window), ["failed https://bad"]);
        assert_eq!(recent(app, window), ["https://slow"]);
    });
}

/// 플러그인 창에서 누른 두 가지 열기는 창을 막지 않고 실패만 그 창에 뜬다.
#[test]
fn the_plugins_window_shows_a_failed_open_after_it_ends() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_plugins_window_shows_a_failed_open_after_it_ends",
    ) {
        return;
    }
    with_window(|app, _, active| {
        use crate::plugins_ui::PluginsAction;
        let (release, opener) = held_opener();
        app.os_opens.set_opener(opener);
        app.plugin_manager = Some(manager());
        app.open_plugins_modal(active);
        let window = app.view.active_modal_id().expect("the plugins window");
        fn plugins(app: &mut App, window: WindowId) -> &mut crate::view::PluginsView {
            let view = app.view.views.get_mut(&window).expect("the window");
            view.as_any_mut().downcast_mut().expect("PluginsView")
        }
        plugins(app, window).pending_actions = vec![
            PluginsAction::OpenHomepage {
                url: "https://slow/bad".into(),
            },
            PluginsAction::OpenInstallDir {
                path: "/bad".into(),
            },
        ];
        app.process_plugins_window_actions();
        poll_until(app, "the folder open never answered", |app| {
            plugins(app, window).toasts.len() == 1
        });
        drop(release);
        poll_until(app, "the link open never answered", |app| {
            plugins(app, window).toasts.len() == 2
        });
        let expected = [
            ("toast.open_folder_failed", "/bad"),
            ("toast.open_link_failed", "https://slow/bad"),
        ]
        .map(|(key, target)| crate::terminal_link::open_failure_message(key, target));
        assert_eq!(plugins(app, window).toasts.messages(), expected);
    });
}

fn manager() -> crate::plugin::PluginManager {
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"OS open\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    manager.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: "/nonexistent/os-open".into(),
        manifest,
    }]);
    manager
}

/// 플러그인의 답은 열기가 끝난 뒤에 실제 결과로 온다. 앞 열기가 끝나지 않아도 뒤 열기의 답은 온다.
#[test]
fn a_plugin_is_answered_with_the_result_of_its_own_open() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugin_is_answered_with_the_result_of_its_own_open",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    tasty_utils::loop_thread::mark();
    let (release, opener) = held_opener();
    app.os_opens.set_opener(opener);
    let mut plugins = manager();
    let stub = plugins.attach_caller_stub_for_test(PLUGIN);
    for call_id in 1..=3 {
        plugins.queue_plugin_call_for_test(
            PLUGIN,
            call_id,
            "webview.open_external",
            serde_json::json!({}),
        );
    }
    let calls = plugins.take_pending_plugin_calls();
    assert_eq!(calls.len(), 3);
    app.plugin_manager = Some(plugins);
    for (call, uri) in calls
        .into_iter()
        .zip(["https://slow", "https://bad", "https://ok"])
    {
        app.open_for_plugin(uri.into(), call);
    }
    let mut answers = Vec::new();
    let mut collect = |app: &mut App, count: usize| {
        poll_until(app, "a plugin got no answer", |_| {
            answers.extend(stub.drain_requests().into_iter().map(|(_, reply)| {
                (
                    reply["call_id"].as_u64().expect("call id"),
                    reply["result"]["opened"].as_bool().expect("opened"),
                )
            }));
            answers.len() == count
        });
        answers.sort_unstable();
        answers.clone()
    };
    assert_eq!(collect(&mut app, 2), [(2, false), (3, true)]);
    drop(release);
    assert_eq!(collect(&mut app, 3), [(1, true), (2, false), (3, true)]);
}

/// 상한을 넘은 열기는 기다리지 않고 실패로 끝난다. panic한 열기도 자리를 돌려준다. 끝날 때마다 깨운다.
#[test]
fn the_cap_refuses_at_once_and_every_end_wakes_the_loop() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    let mut opens = OsOpens::new(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    }));
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let held = gate.clone();
    opens.set_opener(move |_| {
        let open = held.0.lock().expect("gate");
        drop(held.1.wait_while(open, |open| !*open).expect("gate"));
        panic!("injected")
    });
    let origin = || Origin::PluginsWindow {
        window: WindowId::from(1),
        failure: String::new(),
    };
    for _ in 0..MAX_RUNNING {
        assert!(opens.start(OpenTarget::Uri("a".into()), origin()).is_ok());
    }
    let refused = opens
        .start(OpenTarget::Uri("a".into()), origin())
        .expect_err("over the cap");
    assert!(!refused.opened);
    *gate.0.lock().expect("gate") = true;
    gate.1.notify_all();
    let deadline = Instant::now() + LIMIT;
    while wakes.load(Ordering::SeqCst) < MAX_RUNNING {
        assert!(Instant::now() < deadline, "an ended open did not wake");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
    // 결과를 처리하기 전이어도 끝난 열기는 자리를 차지하지 않는다.
    assert!(
        opens.start(OpenTarget::Uri("a".into()), origin()).is_ok(),
        "ended opens count"
    );
    while wakes.load(Ordering::SeqCst) <= MAX_RUNNING {
        assert!(Instant::now() < deadline, "the next open did not wake");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
    let done = opens.take_results();
    assert_eq!(done.len(), MAX_RUNNING + 1);
    assert!(done.iter().all(|done| !done.opened));
    assert_eq!(opens.poll_shutdown(), 0);
    assert!(
        opens.start(OpenTarget::Uri("a".into()), origin()).is_err(),
        "after shutdown"
    );
}

/// 창 없이 보관된 세션이 낸 열기도 바로 시작하고 실행 기록을 끝낸다.
#[test]
fn a_session_without_a_window_opens_at_once() {
    if crate::test_support::rerun_alone(module_path!(), "a_session_without_a_window_opens_at_once")
    {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    for _ in 0..2 {
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
    }
    tasty_utils::loop_thread::mark();
    app.os_opens.set_opener(|uri| !uri.contains("bad"));
    let [good, bad] = [(); 2].map(|()| begin("test", None, serde_json::Value::Null));
    let requests = [("https://good", good), ("https://bad", bad)];
    for ((state, _), (uri, run)) in app.engines_mut().parked_sessions().zip(requests) {
        state.pending_os_opens.push(WindowOpen {
            program: None,
            uri: uri.into(),
            failure: None,
            run: Some(run),
            picked: None,
        });
    }
    poll_until(&mut app, "a parked session's open never ended", |_| {
        [good, bad].iter().all(|run| state_of(*run) != "running")
    });
    assert_eq!(state_of(good), RunState::Succeeded.as_str());
    assert_eq!(state_of(bad), RunState::Failed.as_str());
}

/// 창을 누른 회차에 macOS 최소화가 그 창을 없애도 열기는 창을 다시 열 때까지 밀리지 않는다.
#[test]
fn an_open_survives_the_macos_minimize_of_its_window() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_open_survives_the_macos_minimize_of_its_window",
    ) {
        return;
    }
    with_window(|app, window, _| {
        app.os_opens.set_opener(|_| true);
        let run = begin("test", None, serde_json::Value::Null);
        ask(app, window, "https://link", Some(run));
        app.park_all_windows();
        assert!(app.view.views.is_empty());
        poll_until(app, "the open waits for the window", |_| {
            state_of(run) == RunState::Succeeded.as_str()
        });
    });
}

/// 받지 않은 열기와 panic한 열기의 로그에 로그인 주소가 없다. 다른 주소는 지금처럼 남는다.
#[test]
fn a_sign_in_address_is_not_logged_when_its_open_is_refused_or_panics() {
    let name = "a_sign_in_address_is_not_logged_when_its_open_is_refused_or_panics";
    if crate::test_support::rerun_alone(module_path!(), name) {
        return;
    }
    let log = crate::app::hub_account::tests::GlobalLog::install();
    let mut opens = OsOpens::new(Arc::new(|| {}));
    opens.set_opener(|_| panic!("injected"));
    let targets = || {
        let address = PrivateUri::new("https://hub.example.test/authorize?state=SECRET-93");
        [
            OpenTarget::HubSignIn(address),
            OpenTarget::Uri("https://plain.example.test".into()),
        ]
    };
    for target in targets() {
        assert!(opens.start(target, Origin::HubSignIn(1)).is_ok());
    }
    let deadline = Instant::now() + LIMIT;
    while opens.poll_shutdown() != 0 {
        assert!(Instant::now() < deadline, "the opens never ended");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
    for target in targets() {
        assert!(opens.start(target, Origin::HubSignIn(2)).is_err());
    }
    let log = log.text();
    for (what, said) in [("panic", "panicked: "), ("refusal", "not accepted: ")] {
        assert!(
            log.contains(&format!("{said}the Tasty Hub sign-in address")),
            "{what}: {log}"
        );
        assert!(
            log.contains(&format!("{said}https://plain.example.test")),
            "{what}: {log}"
        );
    }
    assert!(
        !log.contains("SECRET") && !log.contains("hub.example"),
        "{log}"
    );
}
