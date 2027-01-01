use super::*;
use serde_json::{Value, json};
use std::sync::{Mutex, mpsc};
use tasty_network_runtime::{Below, Channel, Host, HostError, Target};
use tasty_ui_widgets::network::ConfigureRequest;

struct Here(tempfile::TempDir);
impl Host for Here {
    fn device_id(&self) -> Result<String, String> {
        Ok("here".into())
    }
    fn data_home(&self) -> Option<std::path::PathBuf> {
        Some(self.0.path().into())
    }
    fn version(&self) -> String {
        "1.0.0".into()
    }
    fn call(
        &self,
        method: &str,
        _: Value,
        _: Option<&str>,
        _: Duration,
    ) -> Result<Value, HostError> {
        assert_eq!(method, "agent.budget_list");
        Ok(
            json!({"budget":{},"used":{"cpu_millis":0,"memory_mib":0},"direct":{"cpu_millis":0,"memory_mib":0}}),
        )
    }
}

/// 구성 스레드에서만 읽는다. 창을 닫고 열 때까지 목록을 주지 않는다.
struct Machines(Mutex<mpsc::Receiver<bool>>);
impl Below for Machines {
    fn targets(&self) -> Result<Vec<Target>, String> {
        if self
            .0
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(20))
            .unwrap()
        {
            Ok(vec![])
        } else {
            Err("unreadable".into())
        }
    }
    fn open(&self, _: &str) -> Result<Box<dyn Channel>, String> {
        unreachable!()
    }
    fn this_machine(&self) -> Result<Option<String>, String> {
        Ok(Some("here".into()))
    }
    fn list_this_machine(&self) -> Result<(), String> {
        Ok(())
    }
}

fn with_window(body: impl FnOnce(&mut App, WindowId, &ActiveEventLoop)) {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    let _home = crate::test_support::IsolatedHome::new();
    crate::i18n::init("en");
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    let mut body = Some(body);
    #[allow(deprecated)] // reason: Resumed 한 번의 ActiveEventLoop면 충분하다
    events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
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

fn wait(ready: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < until);
        tasty_utils::time::sleep(Duration::from_millis(5));
    }
}

fn view(app: &mut App) -> &mut NetworkView {
    app.view
        .views
        .get_mut(&app.state.network_view_id.unwrap())
        .unwrap()
        .as_any_mut()
        .downcast_mut()
        .unwrap()
}

fn open_twice(app: &mut App, main: WindowId, active: &ActiveEventLoop) -> WindowId {
    app.open_network_window(active);
    let id = app.state.network_view_id.unwrap();
    app.open_network_window(active);
    assert_eq!(app.state.network_view_id, Some(id));
    assert!(app.view.active_modal().is_none());
    assert!(app.view.views.contains_key(&main));
    assert_eq!(app.view.views.len(), 2);
    id
}

#[test]
fn network_window_is_modeless_and_the_run_outlives_it() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "network_window_is_modeless_and_the_run_outlives_it",
    ) {
        return;
    }
    with_window(|app, main, active| {
        let (tx, rx) = mpsc::channel();
        let service = NetworkNodes::new(
            Here(tempfile::tempdir().unwrap()),
            Arc::new(Machines(Mutex::new(rx))),
        );
        service.apply(&tasty_settings::NetworkSettings {
            role: NetworkRole::Master,
            ..Default::default()
        });
        wait(|| service.show(false).is_ok());
        app.services.network = service.clone();
        let id = open_twice(app, main, active);
        assert!(service.configure_status(None).is_err());
        let request = || {
            Some(ConfigureRequest {
                timeout: 1,
                size: 64,
            })
        };
        view(app).configure = request();
        app.sync_network_window();
        let started = service.configure_status(None).unwrap();
        assert_eq!(started["state"], "running");
        assert_eq!(
            view(app).snapshot.running.as_deref(),
            started["config_id"].as_str()
        );
        view(app).configure = request();
        app.sync_network_window();
        assert!(view(app).configure.is_none());
        assert!(view(app).refused.is_none());
        assert!(service.start_configure(1000, 65536, None).is_err());
        app.request_close_window(id, active);
        assert!(app.network_deadline().is_none());
        assert_eq!(service.configure_status(None).unwrap(), started);
        app.open_network_window(active);
        assert_eq!(
            view(app).snapshot.running.as_deref(),
            started["config_id"].as_str()
        );
        let before = view(app).next_read;
        tx.send(true).unwrap();
        wait(|| service.configure_status(None).unwrap()["state"] == "completed");
        sync(view(app), &service, before - Duration::from_millis(1));
        assert!(view(app).snapshot.running.is_some());
        sync(view(app), &service, before);
        assert!(view(app).snapshot.running.is_none());
        let valid = view(app).snapshot.graph.clone();
        assert_eq!(valid.config_id.as_deref(), started["config_id"].as_str());
        view(app).configure = request();
        app.sync_network_window();
        tx.send(false).unwrap();
        wait(|| service.configure_status(None).unwrap()["state"] == "failed");
        view(app).retry_read = true;
        app.sync_network_window();
        assert!(view(app).snapshot.attempt.is_some());
        assert_eq!(view(app).snapshot.graph, valid);
        app.request_halted_close(app.state.network_view_id.unwrap(), active);
        assert!(app.state.network_view_id.is_none());
        assert!(app.view.views.contains_key(&main));
    });
}
