//! 창 스레드가 멈춘 동안 활성 workspace가 닫힌 뒤의 게이트 감사 기록과 `window.list`.
//! 세션 스레드의 값이 같은 트리를 창 스레드에서 본 값과 같은지 잰다.

use super::app_level::{
    PLUGIN, audit_records, drain_results, finish_gates, manager, park_external_request,
    park_plugin_call,
};
use super::halt_tests::Hold;
use crate::app::App;
use crate::ipc::protocol::JsonRpcResponse;
use crate::runtime::engine::engine_session::{EngineSession, EngineSessionSpec};
use crate::runtime::journaling::journal_product::EngineSelection;
use serde_json::{Value, json};
use std::sync::{Arc, mpsc::Receiver};
use std::time::{Duration, Instant};
use tasty_utils::test_wait::holds_by_every;

pub(super) const LIMIT: Duration = Duration::from_secs(30);
const AGENT: &str = "child:closed-workspace";

/// 저널에 묶인 engine 하나를 보관한 App. 구조 명령이 실제 저널을 거쳐 공개된다.
pub(super) fn app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> App {
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    let mut settings = crate::settings::Settings::default();
    settings.general.shell = "/bin/sh".into();
    settings.general.startup_command = "exec sleep 60".into();
    let mut session = EngineSession::new_with_ids_and_settings(
        EngineSessionSpec {
            cols: 80,
            rows: 24,
            waker: Arc::new(|| {}),
            shared_ids: None,
            layout_slot: Some(1),
            memory: app.services.memory_access().clone(),
            runner_registry: Arc::clone(app.services.tasks.runner_registry()),
        },
        settings,
    )
    .expect("engine");
    app.journal
        .begin_engine(
            &session,
            EngineSelection::Slot {
                slot: 1,
                resume: false,
            },
        )
        .expect("engine opening");
    assert!(
        holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
            app.journal
                .poll_bootstrap(&mut [&mut session], None)
                .expect("bootstrap");
            session.journal_binding.is_some() && app.journal.is_ready(session.id)
        }),
        "the engine never opened"
    );
    let state =
        crate::state::MainViewState::new(&session.read(), app.services.preset_store.clone());
    app.engines.park_for_test(state, session);
    app.plugin_manager = Some(manager());
    app
}

pub(super) fn external(app: &mut App, method: &str, params: Value) -> Receiver<JsonRpcResponse> {
    park_external_request(
        app,
        json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}),
    )
}

/// 창 스레드가 멈춘 동안 외부 요청 하나를 끝까지 처리한다.
pub(super) fn run_while_lent(app: &mut App, method: &str, params: Value) {
    let reply = external(app, method, params);
    let response = app
        .with_native_resources(|_, _| reply.recv_timeout(LIMIT))
        .expect("structural reply");
    assert!(response.error.is_none(), "{method}: {response:?}");
    app.poll_journal_application();
}

pub(super) fn workspace_ids(app: &App) -> Vec<u32> {
    let engines = app.engines();
    let (_, _, engine) = engines.window_pairs().next().expect("window");
    engine
        .core
        .workspaces()
        .into_iter()
        .map(|workspace| workspace.id)
        .collect()
}

/// workspace의 첫 surface가 돌리는 셸의 `/proc` 항목.
fn shell_process(app: &App, workspace: u32) -> std::path::PathBuf {
    let engines = app.engines();
    let (_, _, engine) = engines.window_pairs().next().expect("window");
    let surface = engine
        .core
        .workspaces()
        .into_iter()
        .find(|row| row.id == workspace)
        .expect("workspace")
        .all_surface_ids()[0];
    let pid = engine
        .runtime
        .terminals
        .pty(surface)
        .and_then(|pty| pty.process_id())
        .expect("shell");
    std::path::PathBuf::from(format!("/proc/{pid}"))
}

/// 한 건을 쓰면 다음 요청이 거절되는 Agent 세션과, 이미 한도에 걸린 플러그인을 만든다.
fn limit_callers(app: &App) -> String {
    let plugin = crate::ipc::caller::CallerContext::Plugin {
        plugin_id: PLUGIN.into(),
    }
    .agent_id()
    .as_str()
    .to_string();
    let cap = tasty_telemetry::CostCap {
        id: "cap_closed_workspace".into(),
        agent: plugin,
        metric: "ipc_calls".into(),
        threshold: 1.0,
        window: tasty_telemetry::CapWindow::Total,
        action: tasty_telemetry::CapAction::Pause,
        created_at: 0,
        triggered: Some(tasty_telemetry::CapTriggered { at: 0, value: 1.0 }),
    };
    let now = tasty_utils::time::unix_millis(tasty_utils::time::now_system()).unwrap() as u64;
    app.services
        .rate_limit_set(
            AGENT.into(),
            "ipc_calls".into(),
            1,
            86_400_000,
            Some(1),
            now,
        )
        .expect("limit");
    app.services
        .memory_access()
        .run_blocking(0, move |mem| {
            mem.put(
                tasty_memory::HOST_OWNER,
                &tasty_memory::Scope::Global,
                &tasty_telemetry::cap_key(&cap.id),
                &tasty_memory::MemoryValue::Json(serde_json::to_value(&cap).expect("cap")),
                &tasty_memory::PutOpts::default(),
            )
            .expect("cap stored");
            tasty_ipc::session::SessionStore::new(mem, tasty_memory::HOST_OWNER)
                .issue(
                    AGENT,
                    None,
                    [tasty_plugin_manifest::Permission::SurfaceRead],
                    None,
                    now,
                )
                .map(|(token, _)| token.to_string())
        })
        .expect("writer")
        .expect("session")
}

fn park_agent(app: &mut App, token: &str) -> Receiver<JsonRpcResponse> {
    park_external_request(
        app,
        json!({"jsonrpc":"2.0","id":1,"method":"surface.list","params":{},"session_token":token}),
    )
}

/// A·B·C에서 활성인 B가 닫히면 창 스레드는 다음 형제 C를 고른다.
fn closed_active_workspace(app: &mut App, active: &winit::event_loop::ActiveEventLoop) {
    let window = crate::app::attach::auto_attach::test_rig::restore_hidden_window(app, active);
    for _ in 0..2 {
        run_while_lent(app, "workspace.create", json!({}));
    }
    let ids = workspace_ids(app);
    assert_eq!(ids.len(), 3, "{ids:?}");
    {
        let engines = app.engines_mut();
        let (view, engine) = engines.sessions().next().expect("displayed session");
        assert!(
            view.navigation
                .select_workspace(&engine.core.workspaces(), ids[1])
                || view.navigation.workspace_id(&engine.core.workspaces()) == Some(ids[1])
        );
    }
    let stub = app
        .plugin_manager
        .as_mut()
        .unwrap()
        .attach_caller_stub_for_test(PLUGIN);
    let token = limit_callers(app);
    let allowed = park_agent(app, &token);
    finish_gates(app, "allowed agent request");
    assert!(allowed.try_recv().expect("answered").error.is_none());

    // 닫기는 구조를 먼저 공개하고 셸을 끝낸다. 회신은 그 뒤 writer의 scope 정리를 기다린다. 셸이 끝날
    // 때까지 writer를 잡아 두면 뒤의 판정은 모두 닫힌 트리에서 나온다.
    let shell = shell_process(app, ids[1]);
    assert!(shell.exists(), "{shell:?}");
    let hold = Hold::new(app);
    let closed = external(app, "workspace.close", json!({"id": ids[1]}));
    park_plugin_call(app, 1, "surface.list", json!({}));
    let agent = park_agent(app, &token);
    let listed = external(app, "window.list", json!({}));
    let (session_plugin, session_agent, session_windows) = app.with_native_resources(|_, _| {
        assert!(
            holds_by_every(Instant::now() + LIMIT, Duration::from_millis(1), |_| {
                !shell.exists()
            }),
            "the closed workspace kept its shell"
        );
        assert!(agent.try_recv().is_err(), "judged before the close");
        hold.release();
        let closed = closed.recv_timeout(LIMIT).expect("close reply");
        assert!(closed.error.is_none(), "{closed:?}");
        let agent = agent.recv_timeout(LIMIT).expect("agent reply");
        let windows = listed.recv_timeout(LIMIT).expect("window list");
        (drain_results(&stub), agent, windows.result.expect("rows"))
    });
    assert_eq!(workspace_ids(app), [ids[0], ids[2]]);

    park_plugin_call(app, 1, "surface.list", json!({}));
    let agent = park_agent(app, &token);
    let listed = external(app, "window.list", json!({}));
    finish_gates(app, "window thread requests");
    let window_agent = agent.try_recv().expect("agent reply");
    let window_windows = listed
        .try_recv()
        .expect("window list")
        .result
        .expect("rows");
    assert_eq!(session_plugin, drain_results(&stub));
    assert_eq!(session_plugin[0]["error_code"], -32007);
    for response in [&session_agent, &window_agent] {
        assert_eq!(response.error.as_ref().expect("throttled").code, -32010);
    }

    let row = |windows: &Value| {
        let row = windows
            .as_array()
            .expect("windows")
            .iter()
            .find(|row| row["id"] == u64::from(window))
            .expect("the window row");
        (
            row["active_workspace_id"].clone(),
            row["active_workspace"].clone(),
        )
    };
    assert_eq!(row(&window_windows), (json!(ids[2]), json!(1)));
    assert_eq!(row(&session_windows), row(&window_windows), "window.list");

    let audited: Vec<_> = audit_records(app)
        .into_iter()
        .map(|record| (record["method"].clone(), record["workspace_id"].clone()))
        .collect();
    let expected = (json!("surface.list"), json!(ids[2]));
    assert_eq!(
        audited,
        vec![expected; 4],
        "two records from each thread; workspaces {ids:?}"
    );
}

#[test]
fn a_workspace_closed_during_the_native_wait_leaves_the_same_active_workspace_on_either_thread() {
    use winit::platform::pump_events::EventLoopExtPumpEvents;
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_workspace_closed_during_the_native_wait_leaves_the_same_active_workspace_on_either_thread",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let mut events = crate::x11_test_loop::x11_event_loop();
    let mut app = app(&events);
    let mut ran = false;
    #[allow(deprecated)]
    events.pump_events(Some(Duration::ZERO), |event, active| {
        if ran || !matches!(event, winit::event::Event::Resumed) {
            return;
        }
        ran = true;
        closed_active_workspace(&mut app, active);
    });
    assert!(ran);
}
