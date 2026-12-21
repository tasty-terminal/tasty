//! 창 없는(parked) engine의 attach 미러가 플러그인의 다시 그리기 요청을 같은 회차에 context로 받는지 잰다.
//! about_to_wait가 부르는 회차 함수를 그대로 돌리고, 소유 플러그인 stub이 받은 `surface.set_context`를 센다.
//! `App`을 만드는 데 X11 디스플레이가 필요하고 winit `EventLoop`는 프로세스에 하나뿐이라 새 프로세스에서 혼자 돈다.

use std::sync::Arc;

use tasty_plugin_protocol::protocol::METHOD_SURFACE_SET_CONTEXT;
use winit::window::WindowId;

/// 구독 도구(`make_parked_engine`)가 만드는 surface의 소유 플러그인.
const OWNER: &str = "com.example.demo";
const CLIENT: u32 = 101;
const UNRELATED: u32 = 999;

/// stub이 지금까지 받은 `surface.set_context`의 params.
fn set_contexts(stub: &tasty_host_plugin::manager::CallerStub) -> Vec<serde_json::Value> {
    stub.drain_requests()
        .into_iter()
        .filter(|(method, _)| method == METHOD_SURFACE_SET_CONTEXT)
        .map(|(_, params)| params)
        .collect()
}

/// Given parked engine의 입력 없는 구독(최초 표시는 소비함), When 그 surface의 다시 그리기 요청 둘과
/// 무관한 ID 하나가 쌓인 뒤 회차를 한 번 돌리면, Then 그 surface에 빈 입력 context가 한 번 나가고
/// 무관한 ID에는 나가지 않으며 요청 목록은 비어 있다.
#[test]
fn a_parked_mirror_gets_one_context_in_the_round_of_its_invalidation() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_parked_mirror_gets_one_context_in_the_round_of_its_invalidation",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    let _client = app.stream_hub.register(CLIENT);

    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let (session, sid) =
        crate::plugin_bridge::mesh_forward::tests::make_parked_engine(CLIENT, &app.stream_hub);
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        session.runtime.file_format.clone(),
        session.runtime.file_handler.clone(),
    );
    let owner = manager.attach_caller_stub_for_test(OWNER);
    app.plugin_manager = Some(manager);
    let engine = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("a pending engine is left"));
    let (state, _) = crate::state::tests::test_state();
    let parked = WindowId::from(u64::MAX - 2);
    app.engines
        .attach_window(parked, engine, state.window_focus.clone());
    assert_eq!(app.engines.park(parked, state), Some(engine));

    // 최초 구독의 dirty·전체 texture 표시를 먼저 소비한다.
    app.route_plugin_surface_invalidations();
    assert_eq!(
        set_contexts(&owner).len(),
        1,
        "최초 구독이 context를 보내지 않았다"
    );
    app.route_plugin_surface_invalidations();
    assert!(
        set_contexts(&owner).is_empty(),
        "바뀐 것이 없는데 context를 다시 보냈다"
    );

    let manager = app.plugin_manager.as_mut().expect("manager");
    manager.invalidate_surface_for_test(sid);
    manager.invalidate_surface_for_test(UNRELATED);
    manager.invalidate_surface_for_test(sid);
    app.route_plugin_surface_invalidations();

    let sent = set_contexts(&owner);
    assert_eq!(
        sent.len(),
        1,
        "다시 그리기 요청이 같은 회차의 context 한 번으로 이어지지 않았다: {sent:?}"
    );
    assert_eq!(sent[0]["surface_id"], sid);
    assert_eq!(sent[0]["need_full_textures"], false);
    assert_eq!(sent[0]["raw_input"]["events"], serde_json::json!([]));
    assert!(
        app.plugin_manager
            .as_mut()
            .expect("manager")
            .take_invalidated_surfaces()
            .is_empty(),
        "회차가 다시 그리기 요청을 꺼내지 않았다"
    );
}
