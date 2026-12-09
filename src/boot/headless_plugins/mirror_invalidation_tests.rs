//! 헤드리스 pump가 플러그인의 다시 그리기 요청을 attach 미러의 context로 옮기고, 창이 없어 쓸 데가 없는
//! popup·banner 요청은 비우는지 실제 `pump_plugins`로 잰다. 소유 플러그인 stub이 받은
//! `surface.set_context`를 센다.

use std::sync::{Arc, mpsc};

use tasty_plugin_protocol::protocol::METHOD_SURFACE_SET_CONTEXT;

use super::pump_plugins;

/// 구독 도구(`make_parked_engine`)가 만드는 surface의 소유 플러그인.
const OWNER: &str = "com.example.demo";
const CLIENT: u32 = 303;
const UNRELATED: u32 = 999;

/// stub이 지금까지 받은 `surface.set_context`의 params.
fn set_contexts(stub: &tasty_host_plugin::manager::CallerStub) -> Vec<serde_json::Value> {
    stub.drain_requests()
        .into_iter()
        .filter(|(method, _)| method == METHOD_SURFACE_SET_CONTEXT)
        .map(|(_, params)| params)
        .collect()
}

/// Given 헤드리스 엔진의 입력 없는 구독(최초 표시는 소비함), When 그 surface의 다시 그리기 요청 둘과
/// 무관한 ID, popup·banner 요청이 쌓인 뒤 pump하면, Then 그 surface에 빈 입력 context가 한 번 나가고
/// 무관한 ID에는 나가지 않으며 세 요청 목록은 모두 비어 있다.
#[test]
fn a_headless_pump_turns_an_invalidation_into_one_mirror_context() {
    let _home = crate::test_support::IsolatedHome::new();
    let (events_tx, _events) = mpsc::channel();
    let waker = crate::adapters::production::headless_waker::HeadlessWaker::new(events_tx);
    let mut app = crate::app::App::new_headless(waker.journal_waker(), None, None, None)
        .expect("headless app");
    let _client = app.stream_hub.register(CLIENT);
    let (mut session, sid) =
        crate::plugin_bridge::mesh_forward::tests::make_parked_engine(CLIENT, &app.stream_hub);
    let mut manager = crate::plugin::PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        session.runtime.file_format.clone(),
        session.runtime.file_handler.clone(),
    );
    let owner = manager.attach_caller_stub_for_test(OWNER);
    app.plugin_manager = Some(manager);
    let mut state = crate::state::RequestContext::new(
        &session.as_ref().read(),
        app.services.preset_store.clone(),
    );

    // 최초 구독의 dirty·전체 texture 표시를 먼저 소비한다.
    pump_plugins(&mut app, &mut state, &mut session.borrow_mut());
    assert_eq!(
        set_contexts(&owner).len(),
        1,
        "최초 구독이 context를 보내지 않았다"
    );
    pump_plugins(&mut app, &mut state, &mut session.borrow_mut());
    assert!(
        set_contexts(&owner).is_empty(),
        "바뀐 것이 없는데 context를 다시 보냈다"
    );

    let manager = app.plugin_manager.as_mut().expect("manager");
    manager.invalidate_surface_for_test(sid);
    manager.invalidate_surface_for_test(UNRELATED);
    manager.invalidate_surface_for_test(sid);
    manager.invalidate_popup_for_test(7);
    manager.invalidate_banner_for_test(8);
    pump_plugins(&mut app, &mut state, &mut session.borrow_mut());

    let sent = set_contexts(&owner);
    assert_eq!(
        sent.len(),
        1,
        "다시 그리기 요청이 같은 pump의 context 한 번으로 이어지지 않았다: {sent:?}"
    );
    assert_eq!(sent[0]["surface_id"], sid);
    assert_eq!(sent[0]["need_full_textures"], false);
    assert_eq!(sent[0]["raw_input"]["events"], serde_json::json!([]));
    let manager = app.plugin_manager.as_mut().expect("manager");
    assert!(
        manager.take_invalidated_surfaces().is_empty(),
        "surface 다시 그리기 요청이 남았다"
    );
    assert!(
        manager.take_invalidated_popups().is_empty(),
        "popup 다시 그리기 요청이 남았다"
    );
    assert!(
        manager.take_invalidated_banners().is_empty(),
        "banner 다시 그리기 요청이 남았다"
    );
}
