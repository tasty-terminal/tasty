//! `popup.declare`·`popup.show`: 대상 맞춤 판정과, 실제 App 진입부를 거친 오류 응답 코드.
//!
//! App 시험은 창이 없는 App이다. 그래서 대상이 없는 경우(없는 surface, 없는 창, 포커스 창 없음)를 잰다.
//! `App` 을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop` 는 프로세스에 하나뿐이라,
//! App 시험은 `crate::test_support::rerun_alone` 으로 새 프로세스에서 혼자 돈다.

use super::*;
use serde_json::json;

fn decl(kind: &str) -> PopupDecl {
    serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        json!({ "scope_kind": kind, "size": { "width": 10, "height": 10 } }),
    )
    .expect("spec")
    .to_decl()
}

#[test]
fn each_supported_target_matches_its_declaration() {
    assert_eq!(
        match_target(
            "p",
            "c",
            Some(decl("surface")),
            PopupShowTarget::Surface { id: 42 }
        ),
        Ok(ShowTarget::Surface(42))
    );
    assert_eq!(
        match_target(
            "p",
            "c",
            Some(decl("window")),
            PopupShowTarget::Window { id: 3 }
        ),
        Ok(ShowTarget::Window(3))
    );
    assert_eq!(
        match_target(
            "p",
            "c",
            Some(decl("window")),
            PopupShowTarget::FocusedWindow
        ),
        Ok(ShowTarget::FocusedWindow)
    );
}

#[test]
fn an_undeclared_popup_is_refused() {
    let (code, msg) =
        match_target("p", "c", None, PopupShowTarget::Surface { id: 1 }).expect_err("undeclared");
    assert_eq!(code, POPUP_INVALID_PARAMS);
    assert!(msg.contains("'p/c' is not declared"), "{msg}");
}

#[test]
fn the_target_kind_must_match_the_declaration() {
    for (kind, target) in [
        ("surface", PopupShowTarget::FocusedWindow),
        ("surface", PopupShowTarget::Window { id: 1 }),
        ("window", PopupShowTarget::Surface { id: 1 }),
    ] {
        let (code, msg) =
            match_target("p", "c", Some(decl(kind)), target).expect_err("kind mismatch");
        assert_eq!(code, POPUP_INVALID_PARAMS);
        assert!(msg.contains("declared with scope"), "{msg}");
    }
}

#[test]
fn layout_targets_preserve_the_declared_scope_and_node_id() {
    for (kind, target) in [
        ("pane", PopupShowTarget::Pane { id: 1 }),
        ("tab", PopupShowTarget::Tab { id: 1 }),
        ("workspace", PopupShowTarget::Workspace { id: 1 }),
    ] {
        let expected = match kind {
            "workspace" => PopupScopeDecl::Workspace,
            "pane" => PopupScopeDecl::Pane,
            "tab" => PopupScopeDecl::Tab,
            _ => unreachable!(),
        };
        assert_eq!(
            match_target("p", "c", Some(decl(kind)), target),
            Ok(ShowTarget::Layout(expected, 1))
        );
    }
}

const SCOPE_PLUGIN: &str = "com.example.popup-scope";

/// 실행 중인 plugin 하나가 있는 관리자. 열린 인스턴스의 범위 판정만 잰다.
fn scope_manager() -> crate::plugin::PluginManager {
    let mut mgr = crate::plugin::PluginManager::with_registries(
        std::sync::Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        std::sync::Arc::new(crate::file::format::FileFormatRegistry::new()),
        std::sync::Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{SCOPE_PLUGIN}\"\nname = \"Popup scope\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/popup-scope"),
        manifest,
    }]);
    mgr
}

/// `from` 범위로 선언해 연 뒤 `to` 범위로 다시 선언하고, `to` 범위 대상으로 여는 판정을 잰다.
fn reopen_with_other_scope(from: &str, to: &str, to_scope: PopupScopeDecl) {
    let mut mgr = scope_manager();
    let _stub = mgr.attach_caller_stub_for_test(SCOPE_PLUGIN);
    mgr.declare_popup(SCOPE_PLUGIN, "note", decl(from))
        .expect("declare");
    let iid = mgr
        .open_popup_instance(SCOPE_PLUGIN, "note", serde_json::Value::Null)
        .expect("opens");
    let opened_scope = mgr
        .popup_instances()
        .find(|(id, _)| *id == iid)
        .expect("instance")
        .1
        .contribute
        .scope;
    let opened_key = mgr
        .popup_node_key(iid)
        .expect("key after the accepted open");
    // 호스트 진입점처럼 여는 View 트리에 노드를 붙인다. surface 선언이면 그 View 의 포커스 surface 가 대상이다.
    #[cfg(feature = "gui")]
    let view = {
        let (mut state, mut session) = crate::state::tests::test_state();
        let target = (opened_scope == PopupScopeDecl::Surface).then(|| {
            state
                .focused_surface_id(&session.borrow_mut().read())
                .expect("surface")
        });
        crate::plugin_bridge::popup_scope::mount_opened_popup(&mut state, &mut mgr, iid, target);
        let mounted = (
            state.popups.plugin_scope(iid).cloned().expect("mounted"),
            state.popups.plugin_node_key(iid),
        );
        assert_eq!(mounted.1, Some(opened_key), "the View holds the opened key");
        ((state, session), mounted)
    };
    mgr.declare_popup(SCOPE_PLUGIN, "note", decl(to))
        .expect("redeclare");

    let (code, msg) =
        check_open_scope(&mgr, SCOPE_PLUGIN, "note", to_scope).expect_err("other scope");
    assert_eq!(code, POPUP_INVALID_PARAMS);
    assert!(msg.contains("is open with a different scope"), "{msg}");
    let still: Vec<_> = mgr
        .popup_instances()
        .map(|(id, i)| (id, i.contribute.scope))
        .collect();
    assert_eq!(
        still,
        vec![(iid, opened_scope)],
        "the open instance is left as it was"
    );
    assert_eq!(mgr.popup_node_key(iid), Some(opened_key));
    // 거절은 여는 View 의 노드 소속과 범위를 바꾸지 않는다.
    #[cfg(feature = "gui")]
    {
        let ((state, _session), mounted) = view;
        assert_eq!(
            (
                state
                    .popups
                    .plugin_scope(iid)
                    .cloned()
                    .expect("still mounted"),
                state.popups.plugin_node_key(iid),
            ),
            mounted
        );
    }

    // 같은 범위로 다시 여는 것은 지금처럼 그 인스턴스를 돌려준다.
    check_open_scope(&mgr, SCOPE_PLUGIN, "note", opened_scope).expect("same scope");
}

#[test]
fn a_window_popup_reopened_as_surface_is_refused_and_left_open() {
    reopen_with_other_scope("window", "surface", PopupScopeDecl::Surface);
}

#[test]
fn a_surface_popup_reopened_as_window_is_refused_and_left_open() {
    reopen_with_other_scope("surface", "window", PopupScopeDecl::Window);
}

// App 시험이 쓰는 X11 EventLoop 도우미와 GUI App 생성기는 Linux 시험 빌드에만 있다.
#[cfg(target_os = "linux")]
mod app_level {
    use super::*;
    use std::sync::Arc;

    const PLUGIN: &str = "com.example.popup-ipc";

    fn app(event_loop: &winit::event_loop::EventLoop<crate::AppEvent>) -> App {
        let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
        // 창 없는 engine 하나를 둔다. engine이 없으면 plugin 호출이 입장 검사에서 거절되고,
        // 창이 없으므로 포커스 창도 없다.
        let (state, session) = crate::state::tests::two_pane_fixture();
        app.engines.park_for_test(state, session);
        let mut mgr = crate::plugin::PluginManager::with_registries(
            Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
            Arc::new(crate::file::format::FileFormatRegistry::new()),
            Arc::new(crate::file::handler::FileHandlerRegistry::new()),
        );
        let manifest = toml::from_str(&format!(
            "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Popup IPC\"\nversion = \"1.0.0\"\n\
             api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
            crate::plugin::manifest::HOST_API_VERSION
        ))
        .expect("manifest");
        mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
            dir: std::path::PathBuf::from("/nonexistent/popup-ipc"),
            manifest,
        }]);
        app.plugin_manager = Some(mgr);
        app
    }

    /// 호출 하나를 진입부부터 처리하고 그 호출의 회신 (result, error, error_code)를 돌려준다.
    fn call(
        app: &mut App,
        stub: &tasty_host_plugin::manager::CallerStub,
        call_id: u64,
        method: &str,
        params: serde_json::Value,
    ) -> serde_json::Value {
        app.plugin_manager
            .as_mut()
            .expect("manager")
            .queue_plugin_call_for_test(PLUGIN, call_id, method, params);
        app.process_plugin_ipc_calls();
        // plugin 호출은 cap 조회 결과를 기다리며 게이트에 선다. 호스트 루프처럼 결과가 나올 때까지 진행한다.
        // 첫 진행 앞에도 기한을 본다. 기한 뒤 마지막 확인은 advance 없이 게이트만 본다.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut started = false;
        assert!(
            tasty_utils::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |last| {
                if app.gate_queue.is_empty() {
                    return true;
                }
                if !last
                    && (std::mem::replace(&mut started, true)
                        || std::time::Instant::now() < deadline)
                {
                    tasty_utils::time::sleep(std::time::Duration::from_millis(1));
                    app.advance_request_gates(&mut crate::app::ipc::StepTally::default());
                }
                app.gate_queue.is_empty()
            }),
            "{method}: a gated plugin call never finished"
        );
        let replies: Vec<_> = stub
            .drain_requests()
            .into_iter()
            .filter(|(_, p)| p["call_id"] == call_id)
            .collect();
        assert_eq!(replies.len(), 1, "{method}: {replies:?}");
        replies[0].1.clone()
    }

    #[test]
    fn a_parked_plugin_gate_replies_before_the_native_wait_ends() {
        use crate::app::request_gate::Gated;
        use std::time::{Duration, Instant};
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_parked_plugin_gate_replies_before_the_native_wait_ends",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let manager = app.plugin_manager.as_mut().unwrap();
        let stub = manager.attach_caller_stub_for_test(PLUGIN);
        let decl = json!({
            "popup_id":"note", "decl":{"scope_kind":"surface", "size":{"width":10,"height":10}}
        });
        manager.queue_plugin_call_for_test(PLUGIN, 1, "popup.declare", decl);
        manager.queue_plugin_call_for_test(
            PLUGIN,
            2,
            "surface.meta.get",
            json!({"surface_id":101,"key":"missing"}),
        );
        let calls = manager.take_pending_plugin_calls();
        for call in calls {
            let request = App::plugin_call_request(&call);
            app.gate_queue.park(
                Gated::Plugin {
                    call,
                    request,
                    progress: Default::default(),
                },
                false,
            );
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let request = serde_json::from_value(
            json!({"jsonrpc":"2.0","id":3,"method":"surface.list","params":{}}),
        )
        .unwrap();
        app.gate_queue.park(
            Gated::Ipc {
                cmd: crate::ipc::server::IpcCommand::new(request, tx),
                progress: Default::default(),
            },
            false,
        );
        // A window-only call must remain at the head. It cannot delay delivery of
        // a memory response from a call that was already dispatched before it.
        let manager = app.plugin_manager.as_mut().unwrap();
        manager.queue_plugin_call_for_test(PLUGIN, 4, "popup.show", json!({}));
        manager.queue_plugin_call_for_test(
            PLUGIN,
            5,
            "surface.meta.list",
            json!({"surface_id":101}),
        );
        for call in manager.take_pending_plugin_calls() {
            let request = App::plugin_call_request(&call);
            app.gate_queue.park(
                Gated::Plugin {
                    call,
                    request,
                    progress: Default::default(),
                },
                false,
            );
        }

        app.with_native_resources(|_, _| {
            let reply = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("IPC remained behind the plugin gates");
            assert!(
                reply
                    .result
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["id"] == 101)
            );
            let mut replies = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            assert!(
                tasty_utils::test_wait::holds_by_every(deadline, Duration::from_millis(5), |_| {
                    replies.extend(
                        stub.drain_requests()
                            .into_iter()
                            .filter(|(method, _)| {
                                method == tasty_plugin_protocol::METHOD_IPC_RESULT
                            })
                            .map(|(_, params)| params),
                    );
                    replies.len() >= 2
                }),
                "plugin replies during handoff: {replies:?}"
            );
            assert_eq!(replies.len(), 2);
            assert_eq!(
                (replies[0]["call_id"].as_u64(), &replies[0]["result"]),
                (Some(1), &json!({}))
            );
            assert_eq!(
                (replies[1]["call_id"].as_u64(), &replies[1]["result"]),
                (Some(2), &json!({"surface_id":101,"value":null}))
            );
        });
        assert!(app.plugin_calls_resumed);
        assert!(
            matches!(app.gate_queue.front(), Some(Gated::Plugin { call, .. }) if call.call_id == 4)
        );
        let (view, _) = app.engines_mut().first_parked_session().unwrap();
        assert!(
            view.tool_registry
                .is_surface_popup(&format!("{PLUGIN}/note"))
        );
    }

    /// 호출 하나를 게이트 대기열 뒤에 세운다.
    fn park_plugin_call(app: &mut App, call_id: u64, method: &str, params: serde_json::Value) {
        let manager = app.plugin_manager.as_mut().expect("manager");
        manager.queue_plugin_call_for_test(PLUGIN, call_id, method, params);
        for call in manager.take_pending_plugin_calls() {
            let request = App::plugin_call_request(&call);
            app.gate_queue.park(
                crate::app::request_gate::Gated::Plugin {
                    call,
                    request,
                    progress: Default::default(),
                },
                false,
            );
        }
    }

    /// 외부 IPC 명령 하나를 게이트 대기열 뒤에 세우고 그 응답을 받을 쪽을 돌려준다.
    fn park_external(
        app: &mut App,
        method: &str,
    ) -> std::sync::mpsc::Receiver<crate::ipc::protocol::JsonRpcResponse> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let request =
            serde_json::from_value(json!({"jsonrpc":"2.0","id":1,"method":method,"params":{}}))
                .expect("request");
        app.gate_queue.park(
            crate::app::request_gate::Gated::Ipc {
                cmd: crate::ipc::server::IpcCommand::new(request, tx),
                progress: Default::default(),
            },
            false,
        );
        rx
    }

    /// 지금까지 온 `ipc.result` 회신.
    fn drain_results(stub: &tasty_host_plugin::manager::CallerStub) -> Vec<serde_json::Value> {
        stub.drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_IPC_RESULT)
            .map(|(_, params)| params)
            .collect()
    }

    /// 창 스레드가 멈춘 동안 세션 스레드가 호출 하나에 보낸 회신. 뒤에 선 외부 IPC의 응답까지 받으므로
    /// 앞 호출은 그때 이미 끝났다.
    fn replies_while_lent(
        app: &mut App,
        stub: &tasty_host_plugin::manager::CallerStub,
    ) -> Vec<serde_json::Value> {
        let behind = park_external(app, "system.info");
        app.with_native_resources(|_, _| {
            let answer = behind
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the external request stayed behind the plugin call");
            assert!(answer.error.is_none(), "{answer:?}");
            drain_results(stub)
        })
    }

    #[test]
    fn a_plugin_list_at_the_gate_front_does_not_hold_external_ipc() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_plugin_list_at_the_gate_front_does_not_hold_external_ipc",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        park_plugin_call(&mut app, 1, "surface.list", json!({}));
        let replies = replies_while_lent(&mut app, &stub);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0]["call_id"], 1);
        let rows = replies[0]["result"].as_array().expect("surface rows");
        assert!(rows.iter().any(|row| row["id"] == 101), "{rows:?}");
        assert!(app.plugin_calls_resumed);
        assert!(app.gate_queue.is_empty());
    }

    /// 같은 호출의 회신은 창 스레드와 세션 스레드에서 같다. 성공한 호출은 어느 쪽도 감사 기록을 남기지 않는다.
    #[test]
    fn plugin_lists_reply_the_same_on_either_thread() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "plugin_lists_reply_the_same_on_either_thread",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let (state, session) = crate::state::tests::test_state();
        app.engines.park_for_test(state, session);
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        for (call_id, method, params, fails) in [
            (1, "workspace.list", json!({}), false),
            (2, "surface.list", json!({}), false),
            (3, "surface.list", json!({"workspace_id": 1}), false),
            (4, "pane.list", json!({}), false),
            (5, "tree", json!({}), false),
            (6, "tree", json!({"all": true}), false),
            (7, "tree", json!({"all": "yes"}), true),
        ] {
            let window = call(&mut app, &stub, call_id, method, params.clone());
            park_plugin_call(&mut app, call_id, method, params.clone());
            let session = replies_while_lent(&mut app, &stub);
            assert_eq!(session, vec![window.clone()], "{method} {params}");
            if fails {
                assert_eq!(window["error_code"], -32602, "{method} {params}: {window}");
            } else {
                assert!(window["error"].is_null(), "{method} {params}: {window}");
                assert!(!window["result"].is_null(), "{method} {params}: {window}");
            }
        }
        assert_eq!(audit_records(&app), Vec::<serde_json::Value>::new());
    }

    /// 저장된 감사 기록을 시각과 순번을 빼고 돌려준다.
    fn audit_records(app: &App) -> Vec<serde_json::Value> {
        app.services
            .memory_access()
            .run_blocking(0, |mem| {
                crate::store::audit::AuditStore::new(mem, tasty_memory::HOST_OWNER)
                    .list(0, 0)
                    .expect("audit list")
            })
            .expect("writer")
            .into_iter()
            .map(|record| {
                let mut value = serde_json::to_value(record).expect("audit json");
                let fields = value.as_object_mut().expect("audit object");
                fields.remove("ts_ms");
                fields.remove("seq");
                value
            })
            .collect()
    }

    #[test]
    fn a_refused_plugin_list_is_answered_and_audited_the_same_on_either_thread() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_refused_plugin_list_is_answered_and_audited_the_same_on_either_thread",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let manager = app.plugin_manager.as_mut().unwrap();
        let stub = manager.attach_caller_stub_for_test(PLUGIN);
        let agent = crate::ipc::caller::CallerContext::Plugin {
            plugin_id: PLUGIN.into(),
        }
        .agent_id()
        .as_str()
        .to_string();
        let cap = tasty_telemetry::CostCap {
            id: "cap_list_probe".into(),
            agent,
            metric: "ipc_calls".into(),
            threshold: 1.0,
            window: tasty_telemetry::CapWindow::Total,
            action: tasty_telemetry::CapAction::Pause,
            created_at: 0,
            triggered: Some(tasty_telemetry::CapTriggered { at: 0, value: 1.0 }),
        };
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
            })
            .expect("writer")
            .expect("cap stored");

        let window = call(&mut app, &stub, 1, "surface.list", json!({}));
        assert_eq!(window["error_code"], -32007, "{window}");
        park_plugin_call(&mut app, 1, "surface.list", json!({}));
        assert_eq!(replies_while_lent(&mut app, &stub), vec![window]);
        let audited = audit_records(&app);
        assert_eq!(audited.len(), 2, "{audited:?}");
        assert_eq!(audited[0]["method"], "surface.list");
        assert_eq!(audited[0]["decision"], "deny");
        assert_eq!(audited[0], audited[1]);
    }

    /// 저널이 중단되면 대기열의 목록 조회는 두 스레드에서 모두 외부 IPC와 같은 오류를 받는다.
    /// 게이트 판정 전에 거절하므로 사용량을 소비하지 않는다.
    #[test]
    fn a_halted_journal_refuses_queued_plugin_lists_on_either_thread() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_halted_journal_refuses_queued_plugin_lists_on_either_thread",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        app.journal.halt_for_test("injected publication failure");
        for (call_id, method) in [
            (1, "workspace.list"),
            (2, "surface.list"),
            (3, "pane.list"),
            (4, "tree"),
        ] {
            park_plugin_call(&mut app, call_id, method, json!({}));
            app.advance_request_gates(&mut crate::app::ipc::StepTally::default());
            let window = drain_results(&stub);

            park_plugin_call(&mut app, call_id, method, json!({}));
            let behind = park_external(&mut app, method);
            let (external, session) = app.with_native_resources(|_, _| {
                let answer = behind
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .expect("the external request stayed behind the plugin call");
                (answer.error.expect("halted refusal"), drain_results(&stub))
            });
            assert_eq!(external.code, -32000);
            let expected = json!({
                "call_id": call_id,
                "result": null,
                "error": external.message,
                "error_code": external.code,
            });
            assert_eq!(window, vec![expected.clone()], "window thread: {method}");
            assert_eq!(session, vec![expected], "session thread: {method}");
        }
        assert_eq!(app.services.gate().snapshot().judged, 0);
    }

    /// 대기하는 사이 plugin process가 바뀌면 회신하지 않고 버린다. 뒤의 외부 IPC는 막지 않는다.
    #[test]
    fn a_list_from_a_replaced_plugin_process_is_dropped_on_the_session_thread() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_list_from_a_replaced_plugin_process_is_dropped_on_the_session_thread",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let manager = app.plugin_manager.as_mut().unwrap();
        let old = manager.attach_caller_stub_for_test(PLUGIN);
        park_plugin_call(&mut app, 1, "surface.list", json!({}));
        let fresh = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        park_plugin_call(&mut app, 2, "surface.list", json!({}));
        let replies = replies_while_lent(&mut app, &fresh);
        assert_eq!(replies.len(), 1, "{replies:?}");
        assert_eq!(replies[0]["call_id"], 2);
        assert_eq!(drain_results(&old), Vec::<serde_json::Value>::new());
        // 바뀐 process의 호출은 게이트 판정도 받지 않는다. 남은 호출과 외부 요청만 센다.
        assert_eq!(app.services.gate().snapshot().judged, 2);
    }

    #[test]
    fn banner_declarations_bind_to_layout_ids_and_retire_once() {
        use winit::platform::pump_events::EventLoopExtPumpEvents;
        if crate::test_support::rerun_alone(
            module_path!(),
            "banner_declarations_bind_to_layout_ids_and_retire_once",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let mut events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        let mut ran = false;
        #[allow(deprecated)]
        events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
            if ran || !matches!(event, winit::event::Event::Resumed) {
                return;
            }
            ran = true;
            let window = crate::app::auto_attach::test_rig::restore_hidden_window(&mut app, active);
            app.plugin_manager
                .as_mut()
                .unwrap()
                .send_command_invoke(PLUGIN, 1, "show");
            let origin = stub.next_request().unwrap().id;
            let mut ids = Vec::new();
            for (kind, id) in [("workspace", 1), ("pane", 10), ("tab", 102)] {
                let decl = json!({"banner_id":kind,"decl":{"scope_kind":kind}});
                assert_eq!(
                    call(&mut app, &stub, 1, "banner.declare", decl)["result"],
                    json!({})
                );
                let mut open = json!({"banner_id":kind,"target":{"kind":kind,"id":id}});
                let denied = call(&mut app, &stub, 5, "banner.open", open.clone());
                assert!(denied["error"].as_str().unwrap().contains("user input"));
                open["origin_request_id"] = json!(origin);
                let reply = call(&mut app, &stub, 2, "banner.open", open.clone());
                let iid = reply["result"]["instance_id"].as_u64().expect("instance");
                assert_eq!(
                    call(&mut app, &stub, 3, "banner.open", open)["result"]["instance_id"],
                    iid
                );
                ids.push(iid);
            }
            for target in [
                json!({"kind":"view","id":1}),
                json!({"kind":"pane","id":10}),
                json!({"kind":"tab","id":98765}),
            ] {
                assert!(
                    call(
                        &mut app,
                        &stub,
                        4,
                        "banner.open",
                        json!({"banner_id":"tab","target":target,"origin_request_id":origin})
                    )["error"]
                        .is_string()
                );
            }
            app.dispatch_plugin_popup_events();
            assert_eq!(
                app.view.views[&window]
                    .as_main()
                    .unwrap()
                    .state
                    .banners
                    .plugin_instances()
                    .count(),
                3
            );
            let (state, session) = crate::state::tests::test_state();
            app.engines.park_for_test(state, session);
            let other = crate::app::auto_attach::test_rig::restore_hidden_window(&mut app, active);
            let manager = app.plugin_manager.as_mut().unwrap();
            manager.invalidate_banner_for_test(ids[0]);
            manager.invalidate_banner_for_test(u64::MAX);
            app.mark_invalidated_banners_dirty();
            let pending = |id| {
                &app.view.views[&id]
                    .as_main()
                    .unwrap()
                    .state
                    .plugin_mesh_banner_pending_repaint
            };
            assert_eq!(pending(window), &std::collections::HashSet::from([ids[0]]));
            assert!(pending(other).is_empty());

            let (state, _) = crate::state::tests::test_state();
            assert!(app.engines.park(window, state).is_some());
            app.dispatch_plugin_popup_events();
            app.dispatch_plugin_popup_events();
            let mut closed = stub
                .drain_requests()
                .into_iter()
                .filter_map(|(method, p)| {
                    if method != "banner.closed" {
                        return None;
                    }
                    assert_eq!(p["reason"], "scope_gone");
                    p["instance_id"].as_u64()
                })
                .collect::<Vec<_>>();
            closed.sort_unstable();
            assert_eq!(closed, ids);
        });
        assert!(ran);
    }
    #[test]
    fn layout_popups_mount_on_the_requested_node_and_reuse_their_first_instance() {
        use crate::adapters::ui::popup::PopupScope;
        use winit::platform::pump_events::EventLoopExtPumpEvents;
        if crate::test_support::rerun_alone(
            module_path!(),
            "layout_popups_mount_on_the_requested_node_and_reuse_their_first_instance",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let mut events = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&events);
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_caller_stub_for_test(PLUGIN);
        let mut ran = false;
        // 이유: 콜백 안에서만 유효한 ActiveEventLoop로 팝업을 열고 첫 이벤트 처리 결과를 검사한다.
        #[allow(deprecated)]
        events.pump_events(Some(std::time::Duration::ZERO), |event, active| {
            if ran || !matches!(event, winit::event::Event::Resumed) {
                return;
            }
            let window = crate::app::auto_attach::test_rig::restore_hidden_window(&mut app, active);
            // Pane 10 has tabs 101 and 102. Explicitly select 101 before opening on 102.
            {
                let engine = app.engines.window_engine(window).unwrap();
                let main = app
                    .view
                    .views
                    .get_mut(&window)
                    .unwrap()
                    .as_main_mut()
                    .unwrap();
                let pane = engine.find_pane_by_id(10).unwrap();
                main.state
                    .navigation
                    .select_tab(&engine.workspaces(), pane, 101);
            }
            let mut instances = std::collections::BTreeMap::new();
            for (kind, id, second, scope) in [
                ("window", u64::from(window), u64::from(window), PopupScope::Window),
                ("workspace", 1, 1, PopupScope::Workspace(1)),
                ("pane", 10, 20, PopupScope::Pane(10)),
                ("tab", 102, 201, PopupScope::Tab(102)),
            ] {
                let declare = json!({
                    "popup_id": kind,
                    "decl": {"scope_kind": kind, "size": {"width": 10, "height": 10}}
                });
                assert_eq!(
                    call(&mut app, &stub, 1, "popup.declare", declare)["result"],
                    json!({})
                );
                let params = |id| json!({"popup_id": kind, "target": {"kind": kind, "id": id}});
                let opened = call(&mut app, &stub, 2, "popup.show", params(id));
                let instance = opened["result"]["instance_id"]
                    .as_u64()
                    .expect("popup instance");
                instances.insert(kind, instance);
                let reopened = call(&mut app, &stub, 3, "popup.show", params(second));
                assert_eq!(reopened["result"]["instance_id"], instance);
                let state = &app.view.views[&window].as_main().unwrap().state;
                assert_eq!(state.popups.plugin_scope(instance), Some(&scope));
                if kind == "tab" {
                    assert!(!state.popups.plugin_scope_visible(instance));
                    assert_ne!(
                        state.popups.focus(),
                        Some(crate::adapters::ui::popup::focus::PopupNode::Plugin(
                            instance
                        ))
                    );
                }
            }

            let owner = app.engines.of_window(window).unwrap();
            let mut history = crate::state::tests::two_pane_events();
            for (step, (kind, removal)) in [
                ("tab", tasty_core::DomainEvent::TabClosed { id: 102 }),
                ("pane", tasty_core::DomainEvent::PaneClosed { id: 10 }),
                ("workspace", tasty_core::DomainEvent::WorkspaceClosed { id: 1 }),
            ].into_iter().enumerate() {
                history.push(removal);
                let model = crate::state::tests::test_model(history.clone());
                let (_, remaining) = crate::state::tests::test_state_from_model(model);
                let index = remaining.read().tree_snapshot();
                for repeat in 0..2 {
                    app.finish_journal_popup_layouts(vec![crate::app::journal::PopupPublication {
                        engine: owner, batch_id: (step * 2 + repeat + 1) as u64, acknowledged: true, index: index.clone(),
                    }]);
                }
                let closed: Vec<_> = stub.drain_requests().into_iter()
                    .filter_map(|(method, params)| (method == tasty_plugin_protocol::METHOD_POPUP_CLOSED).then_some(params)).collect();
                assert_eq!(closed, [json!({"instance_id":instances.remove(kind).unwrap(), "reason": tasty_plugin_protocol::PopupCloseReason::HostShutdown})], "{kind}");
                let mgr = app.plugin_manager.as_ref().unwrap();
                assert_eq!(mgr.popup_instances().count(), instances.len());
                for (&name, &id) in &instances {
                    assert_eq!(mgr.find_open_popup_instance(PLUGIN, name), Some(id));
                }
            }
            ran = true;
        });
        assert!(ran);
    }

    #[test]
    fn missing_vanished_and_unfocused_targets_are_refused_with_their_codes() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "missing_vanished_and_unfocused_targets_are_refused_with_their_codes",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let event_loop = crate::x11_test_loop::x11_event_loop();
        let mut app = app(&event_loop);
        let stub = app
            .plugin_manager
            .as_mut()
            .expect("manager")
            .attach_caller_stub_for_test(PLUGIN);

        for (id, popup, kind) in [
            (1, "confirm", "surface"),
            (2, "viewer", "window"),
            (3, "panel", "pane"),
            (4, "space", "workspace"),
            (5, "page", "tab"),
        ] {
            let r = call(
                &mut app,
                &stub,
                id,
                "popup.declare",
                json!({ "popup_id": popup, "decl": { "scope_kind": kind, "size": { "width": 360, "height": 150 } } }),
            );
            assert_eq!(r["result"], json!({}), "{r}");
        }

        let cases = [
            (
                json!({ "popup_id": "panel", "target": { "kind": "pane", "id": 999 } }),
                POPUP_TARGET_NOT_FOUND,
                "Pane 999 not found",
            ),
            (
                json!({ "popup_id": "space", "target": { "kind": "workspace", "id": 999 } }),
                POPUP_TARGET_NOT_FOUND,
                "Workspace 999 not found",
            ),
            (
                json!({ "popup_id": "page", "target": { "kind": "tab", "id": 999 } }),
                POPUP_TARGET_NOT_FOUND,
                "Tab 999 not found",
            ),
            (
                json!({ "popup_id": "confirm" }),
                POPUP_INVALID_PARAMS,
                "missing field `target`",
            ),
            (
                json!({ "popup_id": "absent", "target": { "kind": "surface", "id": 1 } }),
                POPUP_INVALID_PARAMS,
                "is not declared",
            ),
            (
                json!({ "popup_id": "confirm", "target": { "kind": "surface", "id": 999 } }),
                POPUP_TARGET_NOT_FOUND,
                "surface 999 not found",
            ),
            (
                json!({ "popup_id": "viewer", "target": { "kind": "window", "id": 12345 } }),
                POPUP_TARGET_NOT_FOUND,
                "window 12345 not found",
            ),
            (
                json!({ "popup_id": "viewer", "target": { "kind": "focused_window" } }),
                POPUP_TARGET_NOT_FOUND,
                "no window is focused",
            ),
        ];
        for (i, (params, code, text)) in cases.into_iter().enumerate() {
            let r = call(&mut app, &stub, 10 + i as u64, "popup.show", params.clone());
            assert!(r["result"].is_null(), "{params}: {r}");
            assert_eq!(r["error_code"], code, "{params}: {r}");
            let msg = r["error"].as_str().unwrap_or_default();
            assert!(msg.contains(text), "{params}: {msg}");
        }
        assert_eq!(
            app.plugin_manager
                .as_ref()
                .expect("manager")
                .popup_instances()
                .count(),
            0,
            "refused requests must not open anything"
        );

        let r = call(
            &mut app,
            &stub,
            30,
            "popup.declare",
            json!({ "popup_id": "Bad_Id", "decl": { "scope_kind": "window", "size": { "width": 1, "height": 1 } } }),
        );
        assert_eq!(r["error_code"], POPUP_INVALID_PARAMS, "{r}");
    }
}

#[test]
fn closing_a_hidden_owner_retires_its_expanded_plugin_descendants_once() {
    use crate::adapters::ui::popup::{PopupCloseReason, PopupScope, PopupState, focus::PopupNode};
    use crate::intent::OpenRequest;
    let mut mgr = scope_manager();
    let stub = mgr.attach_caller_stub_for_test(SCOPE_PLUGIN);
    let (mut state, _session) = crate::state::tests::test_state();
    let hidden = PopupScope::Tab(9000);
    for name in ["outer", "picker"] {
        state.popups.register(PopupState::new(
            name,
            name,
            egui::vec2(40.0, 25.0),
            hidden.clone(),
        ));
    }
    let outer = state.popups.open("outer", hidden.clone()).unwrap();
    let mut mount = |name, parent, state: &mut crate::state::MainViewState| {
        mgr.declare_popup(SCOPE_PLUGIN, name, decl("tab")).unwrap();
        let id = mgr
            .open_targeted_popup_instance(SCOPE_PLUGIN, name, json!({}))
            .unwrap();
        let key = mgr.take_popup_node_key(id).unwrap();
        state.popups.mount_plugin(id, key, &hidden, Some(parent));
        state.popups.expand_plugin(id);
        id
    };
    let parent = mount("parent", PopupNode::Host(outer), &mut state);
    let mut child_request = OpenRequest::new("picker", hidden.clone());
    child_request.parent = Some(PopupNode::Plugin(parent));
    let child = state.popups.open_request(&child_request, true).unwrap();
    let leaf = mount("leaf", PopupNode::Host(child), &mut state);
    assert!(state.popups.plugin_is_expanded(parent) && state.popups.plugin_is_expanded(leaf));
    assert!(!crate::adapters::ui::popup::PopupManager::is_scope_visible(
        &hidden,
        Some(&crate::adapters::ui::LayoutContext::window_only())
    ));
    // intent-exempt: exercise the instance close and callback drain before another draw.
    state
        .popups
        .close_instance(outer, PopupCloseReason::Command);
    assert!(state.popups.instance(child).is_none());
    for id in [parent, leaf] {
        assert!(state.popups.plugin_scope(id).is_none());
        assert!(!state.popups.plugin_is_expanded(id));
    }
    for _ in 0..2 {
        crate::app::dispatch::plugin_popup_events::drain_plugin_popup_events(
            std::iter::once(&mut state),
            Some(&mut mgr),
        );
    }
    let mut closed: Vec<_> = stub
        .drain_requests()
        .into_iter()
        .filter(|(m, _)| m == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
        .map(|(_, p)| {
            assert_eq!(p["reason"], json!(PopupCloseReason::HostShutdown));
            p["instance_id"].as_u64().unwrap()
        })
        .collect();
    closed.sort_unstable();
    assert_eq!(closed, [parent, leaf]);
    for id in [parent, leaf] {
        assert!(mgr.popup_instance(id).is_none());
    }
}
