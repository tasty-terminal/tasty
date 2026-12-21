//! 헤드리스 플러그인 호출의 `surface.meta.*`는 앞단 소유 검사 없이 핸들러로 간다. 닫힌 surface와
//! 발급된 적 없는 surface를 GUI·외부 IPC와 같은 공용 대상 부재 문구로 거절하는지 실제 dispatch로 잰다.
//! writer 결과를 기다리는 회신은 운영 루프처럼 writer 결과를 거둔 뒤 확인한다.

use std::sync::{Arc, mpsc};

use serde_json::json;

use super::dispatch_plugin_ipc_calls_headless;

const CALLER: &str = "com.test.headless-meta-caller";
const METHODS: [&str; 4] = [
    "surface.meta.set",
    "surface.meta.get",
    "surface.meta.unset",
    "surface.meta.list",
];

/// 열린 surface 하나와, 같은 pane의 다른 탭에 열렸다가 닫힌 surface 하나.
const OPEN: u32 = 1_100_001;
const CLOSED: u32 = 1_100_002;
/// 발급된 적 없는 id.
const NEVER: u32 = 1_100_099;

struct Fixture {
    app: crate::app::App,
    session: crate::runtime::engine::engine_session::EngineSession,
    state: crate::state::RequestContext,
    caller: tasty_host_plugin::manager::CallerStub,
    next_call: u64,
    _home: crate::test_support::IsolatedHome,
}

fn model() -> tasty_core::JournalModel {
    use tasty_core::DomainEvent as E;
    let tab = |id: u32, index: usize| E::TabCreated {
        id,
        pane: OPEN,
        index,
        name: "Terminal".into(),
        surface: tasty_core::SurfaceSpec {
            id,
            kind: "terminal".into(),
            data: None,
        },
    };
    crate::state::tests::test_model(vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: OPEN,
            name: "meta".into(),
            category: 0,
            index: 0,
            pane: OPEN,
        },
        tab(OPEN, 0),
        tab(CLOSED, 1),
        E::TabClosed { id: CLOSED },
    ])
}

fn fixture() -> Fixture {
    let home = crate::test_support::IsolatedHome::new();
    let (events_tx, _events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
    let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
        .expect("headless app");
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let caller = manager.attach_caller_stub_for_test(CALLER);
    app.plugin_manager = Some(manager);
    let (_, session) = crate::state::tests::test_state_from_model(model());
    let state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );
    Fixture {
        app,
        session,
        state,
        caller,
        next_call: 1,
        _home: home,
    }
}

impl Fixture {
    /// 호출 하나를 넣고 게이트와 writer 결과를 끝까지 진행해 플러그인에 간 회신을 돌려준다.
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        let call_id = self.next_call;
        self.next_call += 1;
        self.app
            .plugin_manager
            .as_mut()
            .expect("manager")
            .queue_plugin_call_for_test(CALLER, call_id, method, params);
        dispatch_plugin_ipc_calls_headless(
            &mut self.app,
            &mut self.state,
            &mut self.session.borrow_mut(),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut replies = Vec::new();
        assert!(
            tasty_utils::test_wait::holds_by_every(
                deadline,
                std::time::Duration::from_millis(1),
                |_| {
                    self.app.services.poll_memory_writer();
                    self.app
                        .services
                        .poll_memory_replies(self.app.plugin_manager.as_mut());
                    if !self.app.gate_queue.is_empty() {
                        let flow = crate::boot::headless_dispatch::advance_request_gates(
                            &mut self.app,
                            &mut self.state,
                            &mut self.session,
                        );
                        assert!(flow.is_continue());
                    }
                    replies.extend(self.caller.drain_requests());
                    !replies.is_empty()
                }
            ),
            "{method}: the plugin got no reply"
        );
        assert_eq!(replies.len(), 1, "{method}: {replies:?}");
        let reply = replies.remove(0).1;
        assert_eq!(reply["call_id"], call_id, "{method}: {reply}");
        reply
    }
}

fn params(surface: u32) -> serde_json::Value {
    json!({ "surface_id": surface, "key": "role", "value": "late" })
}

/// Given 닫힌 surface와 발급된 적 없는 id, When 플러그인이 네 meta 메서드를 부르면,
/// Then 모두 -32602 공용 대상 부재 문구다. 열린 surface는 지금처럼 처리된다.
/// 헤드리스 App은 writer가 저장소를 소유해 시험이 직접 읽을 수 없다. 거절이 저장소를 바꾸지 않는지는
/// 같은 진입점을 직접 부르는 `handler::meta` 시험이 잰다.
#[test]
fn a_plugin_meta_call_on_a_surface_that_is_not_open_is_refused() {
    let mut fx = fixture();
    assert!(fx.session.as_ref().read().has_surface(OPEN));
    assert!(!fx.session.as_ref().read().has_surface(CLOSED));

    for surface in [CLOSED, NEVER] {
        for method in METHODS {
            let reply = fx.call(method, params(surface));
            assert_eq!(reply["error_code"], -32602, "{method} {surface}: {reply}");
            assert_eq!(
                reply["error"],
                tasty_utils::target::unowned_target_message("surface", u64::from(surface), method),
                "{method} {surface}: {reply}"
            );
        }
    }

    let set = fx.call("surface.meta.set", params(OPEN));
    assert_eq!(set["result"]["ok"], true, "{set}");
    let get = fx.call("surface.meta.get", params(OPEN));
    assert_eq!(get["result"]["value"], "late", "{get}");
    let list = fx.call("surface.meta.list", params(OPEN));
    assert_eq!(list["result"]["data"]["role"], "late", "{list}");
    let unset = fx.call("surface.meta.unset", params(OPEN));
    assert_eq!(unset["result"]["ok"], true, "{unset}");
    let gone = fx.call("surface.meta.get", params(OPEN));
    assert!(gone["error"].is_null(), "{gone}");
    assert_eq!(
        gone["result"],
        json!({ "value": null, "surface_id": OPEN }),
        "{gone}"
    );
}
