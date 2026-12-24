//! 도구·명령으로 연 창 범위 plugin 팝업이 입력이 일어난 창에만 그려지는지 잰다.
//! 창 둘은 MainViewState 둘이다. 열기는 도구 메뉴와 같은 `invoke_tool_on`, 그리기는 `draw_plugin_popups`를 거친다.

mod popup_ownership_tests;
mod quiet_popup_tests;

use std::sync::Arc;

use egui::{Context, Pos2, Rect, Vec2};

use super::open_pending_popups;
use crate::plugin::PluginManager;
use crate::plugin::manifest::ToolAction;
use crate::plugin::tool_registry::{ToolItem, ToolSource};
use crate::state::MainViewState;

const PLUGIN: &str = "com.example.window-popup";

fn manager() -> (PluginManager, tasty_host_plugin::manager::CallerStub) {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Window popup\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/window-popup"),
        manifest,
    }]);
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        serde_json::json!({ "scope_kind": "window", "size": { "width": 200, "height": 100 } }),
    )
    .expect("spec")
    .to_decl();
    mgr.declare_popup(PLUGIN, "viewer", decl).expect("declare");
    (mgr, stub)
}

fn tool() -> ToolItem {
    ToolItem {
        source: ToolSource::Plugin {
            plugin_id: PLUGIN.into(),
            tool_id: "open".into(),
        },
        key: format!("{PLUGIN}/open"),
        label_i18n_key: String::new(),
        icon: None,
        action: ToolAction::OpenPopup {
            popup_id: format!("{PLUGIN}/viewer"),
        },
        order_hint: 0,
    }
}

/// 한 프레임을 그리고 이 창에 놓인 plugin 팝업 인스턴스를 돌려준다.
fn drawn(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    mgr: &PluginManager,
) -> Vec<u64> {
    drawn_in(state, engine, mgr, None)
}

fn drawn_in(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    mgr: &PluginManager,
    layout: Option<&crate::adapters::ui::LayoutContext>,
) -> Vec<u64> {
    drawn_on(state, engine, mgr, layout, Vec2::new(1280.0, 800.0))
}

/// egui는 접힌 팝업을 처음 그리는 프레임에 크기만 재므로 두 프레임을 그린다.
fn drawn_on(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    mgr: &PluginManager,
    layout: Option<&crate::adapters::ui::LayoutContext>,
    screen: Vec2,
) -> Vec<u64> {
    let ctx = tasty_egui_theme::new_context();
    let _measured = frame_on(&ctx, state, engine, mgr, layout, screen);
    let _painted = frame_on(&ctx, state, engine, mgr, layout, screen);
    placed(state)
}

fn frame_on(
    ctx: &Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    mgr: &PluginManager,
    layout: Option<&crate::adapters::ui::LayoutContext>,
    screen: Vec2,
) -> egui::FullOutput {
    // 앱은 프레임을 시작할 때 지난 프레임의 대상을 지운다(`webview_overlay::begin_frame`).
    state.webview_overlay.targets.clear();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
        ..Default::default()
    };
    {
        let mut output = ctx.run_pass(input, |ctx| {
            crate::plugin_bridge::popup_render::draw_plugin_popups(
                ctx,
                state,
                engine,
                Some(crate::app::plugins::plugin_display::PluginDisplay::new(mgr)),
                layout,
            );
        });
        output.textures_delta.clear();
        output
    }
}

fn placed(state: &MainViewState) -> Vec<u64> {
    state
        .popups
        .plugin_popup_ids()
        .filter(|&id| {
            state
                .popups
                .input_node(
                    crate::adapters::ui::popup::key_input::focus::PopupNode::Plugin(id),
                    &state.popup_paint,
                )
                .is_some_and(|p| p.placed)
        })
        .collect()
}

#[test]
fn a_window_popup_opened_by_a_tool_is_drawn_only_in_the_window_where_it_was_entered() {
    let (mut mgr, _stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    let (mut b, mut b_session) = crate::state::tests::test_state();
    {
        let engine = a_session.borrow_mut();
        let read = engine.read();
        let target = a.command_target(&read);
        let surface = a.focused_surface_id(&read);
        crate::adapters::ui::menus::tools_menu::invoke_tool_on(
            &mut a,
            &read,
            &tool(),
            surface,
            target.structure_target(),
        );
    }
    assert_eq!(a.pending_popup_opens.len(), 1, "the tool queues one open");

    open_pending_popups(
        Some(&mut mgr),
        [
            (&mut a, a_session.borrow_mut()),
            (&mut b, b_session.borrow_mut()),
        ]
        .into_iter(),
    );
    let opened: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(opened.len(), 1, "one instance is opened");

    let in_a = drawn(&mut a, &a_session.borrow_mut().read(), &mgr);
    let in_b = drawn(&mut b, &b_session.borrow_mut().read(), &mgr);
    assert_eq!(in_a, opened, "drawn in the window where the tool ran");
    assert!(in_b.is_empty(), "not drawn in the other window: {in_b:?}");
}

/// 이미 한 창에 열린 팝업을 다른 창에서 다시 열면 같은 인스턴스를 돌려받는다. 처음 결속한 창을 유지한다.
#[test]
fn reopening_from_another_window_keeps_the_first_window() {
    let (mut mgr, _stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    let (mut b, mut b_session) = crate::state::tests::test_state();
    for state in [&mut a, &mut b] {
        state
            .pending_popup_opens
            .push(crate::state::PendingPopupOpen {
                plugin_id: PLUGIN.into(),
                popup_id: "viewer".into(),
                context: serde_json::Value::Null,
                target_surface: None,
            });
    }
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut a, a_session.borrow_mut())),
    );
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut b, b_session.borrow_mut())),
    );
    let opened: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(opened.len(), 1, "one instance per plugin popup");
    assert_eq!(a.popups.plugin_popup_ids().collect::<Vec<_>>(), opened);
    assert!(
        b.popups.plugin_popup_ids().next().is_none(),
        "{:?}",
        b.popups.plugin_popup_ids().collect::<Vec<_>>()
    );
}

/// Given A 창에 결속한 창 범위 plugin 팝업이 열려 있고 B 창의 포커스 노드가 B 의 host 팝업일 때, When B 에서 같은
/// 팝업을 다시 요청하면, Then B 의 포커스 노드와 결속 범위는 그대로이고 B 를 그린 프레임의 키 후보에도 그 팝업이
/// 없다(포커스 노드는 그 창에 그리는 팝업만 될 수 있다).
#[test]
fn reopening_from_another_window_does_not_take_that_windows_focus() {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    let (mut mgr, _stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    let (mut b, mut b_session) = crate::state::tests::test_state();
    for def in crate::adapters::ui::popup::defs::all_defs() {
        b.popups.register_def(def, 1.0);
    }
    let request = crate::intent::OpenRequest::new(
        crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID,
        crate::adapters::ui::popup::PopupScope::Window,
    )
    .focused();
    crate::intent::popup::open_for_test(&mut b, &request, true);
    let palette = b
        .popups
        .instance_for(request.id, &request.scope)
        .expect("B's command palette is open");
    for state in [&mut a, &mut b] {
        state
            .pending_popup_opens
            .push(crate::state::PendingPopupOpen {
                plugin_id: PLUGIN.into(),
                popup_id: "viewer".into(),
                context: serde_json::Value::Null,
                target_surface: None,
            });
    }
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut a, a_session.borrow_mut())),
    );
    let opened: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(a.popups.focus(), Some(PopupNode::Plugin(opened[0])));
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut b, b_session.borrow_mut())),
    );
    assert_eq!(b.popups.focus(), Some(PopupNode::Host(palette)));
    assert!(!b.plugin_popup_bound_scopes.contains_key(&opened[0]));
    let in_b = drawn(&mut b, &b_session.borrow_mut().read(), &mgr);
    assert!(in_b.is_empty(), "{in_b:?}");
    assert!(!b.plugin_popup_owns_keys());
}

/// Given `keyboard: none`으로 선언한 plugin 팝업, When 사용자가 열거나 누르면, Then 포커스 노드가 되지 않고 여는
/// 요청도 창의 포커스를 바꾼다고 보지 않는다. 같은 팝업이 `text` 선언이면 둘 다 포커스를 받는다.
#[test]
fn a_popup_declared_without_keys_never_becomes_the_focus_node() {
    use crate::adapters::ui::popup::key_input::focus::PopupNode;
    for (keyboard, takes) in [("none", false), ("text", true)] {
        let (mut mgr, _stub) = manager();
        let decl =
            serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(serde_json::json!({
                "scope_kind": "window",
                "size": { "width": 200, "height": 100 },
                "keyboard": keyboard,
            }))
            .expect("spec")
            .to_decl();
        mgr.declare_popup(PLUGIN, "viewer", decl).expect("declare");
        let (mut state, mut session) = crate::state::tests::test_state();
        let queue = |state: &mut MainViewState| {
            state
                .pending_popup_opens
                .push(crate::state::PendingPopupOpen {
                    plugin_id: PLUGIN.into(),
                    popup_id: "viewer".into(),
                    context: serde_json::Value::Null,
                    target_surface: None,
                });
        };
        queue(&mut state);
        assert_eq!(
            state.user_focus_open_queued(Some(&mgr)),
            takes,
            "{keyboard}"
        );
        open_pending_popups(
            Some(&mut mgr),
            std::iter::once((&mut state, session.borrow_mut())),
        );
        let (id, _) = mgr.popup_instances().next().expect("opened");
        let node = PopupNode::Plugin(id);
        let focus = takes.then_some(node);
        assert_eq!(state.popups.focus(), focus, "{keyboard}: open");
        assert_eq!(
            drawn(&mut state, &session.borrow_mut().read(), &mgr),
            [id],
            "{keyboard}: still drawn"
        );

        // 이미 열린 팝업을 다시 열어도 같다.
        queue(&mut state);
        assert_eq!(
            state.user_focus_open_queued(Some(&mgr)),
            takes,
            "{keyboard}"
        );
        open_pending_popups(
            Some(&mut mgr),
            std::iter::once((&mut state, session.borrow_mut())),
        );
        assert_eq!(state.popups.focus(), focus, "{keyboard}: reopen");

        state.popups.set_focus(None);
        assert_eq!(state.popups.press_takes_focus(node), takes, "{keyboard}");
        assert_eq!(state.popups.focus_on_press(Some(node)), takes);
        assert_eq!(state.popups.focus(), focus, "{keyboard}: press");
    }
}

/// Given 포커스 surface 를 덮는 plugin 팝업, When 포커스를 정규화하면, Then `keyboard: none` 선언은 포커스 노드가
/// 되지 않는다. 자식 host 팝업을 닫은 뒤에도 그 부모가 포커스를 얻지 않는다.
#[test]
fn a_cover_declared_without_keys_leaves_the_focus_where_it_is() {
    use crate::adapters::ui::popup::{
        PopupEscape, PopupKeyboard, PopupScope, key_input::focus::PopupNode,
    };
    for (keyboard, takes) in [(PopupKeyboard::None, false), (PopupKeyboard::Keys, true)] {
        let (mut state, mut session) = crate::state::tests::test_state();
        let id = 42;
        let node = PopupNode::Plugin(id);
        state.popups.mount_plugin_for_test(id, PopupScope::Window);
        state.popups.note_plugin_placement(id);
        state
            .popups
            .set_plugin_keys(id, (keyboard, PopupEscape::Close));
        state.popups.expand_plugin(id);
        state.normalize_focus(&session.borrow_mut().read());
        let focus = takes.then_some(node);
        assert_eq!(state.popups.focus(), focus, "{keyboard:?}: cover");

        state
            .popups
            .register(crate::adapters::ui::popup::PopupState::new(
                "child",
                "child",
                egui::vec2(32.0, 32.0),
                PopupScope::Window,
            ));
        let mut request = crate::intent::OpenRequest::new("child", PopupScope::Window).focused();
        request.parent = Some(node);
        // intent-exempt: App 없이 창 상태만 만든 시험이라 자식 팝업을 직접 열고 바로 포커스를 본다.
        let child = state.popups.open_request(&request, true).expect("child");
        assert_eq!(state.popups.focus(), Some(PopupNode::Host(child)));
        // intent-exempt: App 없이 창 상태만 만든 시험이라 자식 팝업을 직접 닫고 바로 포커스를 본다.
        state
            .popups
            .close_instance(child, crate::adapters::ui::popup::PopupCloseReason::Command);
        assert_eq!(state.popups.focus(), focus, "{keyboard:?}: child closed");
    }
}

fn open_tool_in(
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
) {
    let engine = session.borrow_mut();
    let read = engine.read();
    let target = state.command_target(&read);
    let surface = state.focused_surface_id(&read);
    crate::adapters::ui::menus::tools_menu::invoke_tool_on(
        state,
        &read,
        &tool(),
        surface,
        target.structure_target(),
    );
}

/// 창을 닫으면 그 창에 결속한 창 범위 팝업이 그 자리에서 닫힌다. 같은 회차에(닫기 큐를 비우기 전에) 남은 창에서
/// 같은 도구로 다시 열면 새 인스턴스가 그 창에 결속돼 그려진다.
#[test]
fn closing_a_window_closes_its_window_popup_and_another_window_can_open_it_again() {
    use crate::app::dispatch::plugin_popup_events::close_retired_window;
    let (mut mgr, stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    let (mut b, mut b_session) = crate::state::tests::test_state();
    open_tool_in(&mut a, &mut a_session);
    open_pending_popups(
        Some(&mut mgr),
        [
            (&mut a, a_session.borrow_mut()),
            (&mut b, b_session.borrow_mut()),
        ]
        .into_iter(),
    );
    let first: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(first.len(), 1);

    // 창 A를 버린다. 남은 창 B의 닫기 큐를 따로 비우지 않는다.
    close_retired_window(&mut a, std::iter::once(&mut b), Some(&mut mgr));
    assert_eq!(
        mgr.popup_instances().count(),
        0,
        "the popup of the closed window is closed at once"
    );
    // 릴리스된 plugin이 아는 사유여야 popup.closed를 받아 인스턴스를 정리한다.
    let closed: Vec<_> = stub
        .drain_requests()
        .into_iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
        .collect();
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0].1["instance_id"], first[0]);
    assert_eq!(closed[0].1["reason"], "host_shutdown");

    open_tool_in(&mut b, &mut b_session);
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut b, b_session.borrow_mut())),
    );
    let reopened: Vec<u64> = mgr.popup_instances().map(|(id, _)| id).collect();
    assert_eq!(reopened.len(), 1);
    assert_ne!(reopened, first, "a new instance, not the closing one");
    assert!(b.popups.plugin_scope(reopened[0]).is_some());
    let in_b = drawn(&mut b, &b_session.borrow_mut().read(), &mgr);
    assert_eq!(in_b, reopened, "drawn in the remaining window");
}

#[test]
fn retiring_a_window_keeps_the_first_close_reason_queued_in_another_view() {
    let (mut mgr, stub) = manager();
    let (mut retired, mut session) = crate::state::tests::test_state();
    let (mut other, _) = crate::state::tests::test_state();
    open_tool_in(&mut retired, &mut session);
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut retired, session.borrow_mut())),
    );
    let id = mgr.popup_instances().next().expect("popup opened").0;
    other
        .plugin_popup_closes
        .push((id, tasty_plugin_protocol::PopupCloseReason::Escape));
    crate::app::dispatch::plugin_popup_events::close_retired_window(
        &mut retired,
        std::iter::once(&mut other),
        Some(&mut mgr),
    );
    let closes: Vec<_> = stub
        .drain_requests()
        .into_iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
        .collect();
    assert_eq!(closes.len(), 1);
    assert_eq!(closes[0].1["instance_id"], id);
    assert_eq!(closes[0].1["reason"], "escape");
}

/// 창을 닫으면 그 창 팝업의 자식 파일 피커가 취소되고 plugin에 취소 결과가 간다.
#[test]
fn closing_a_window_sends_a_cancelled_result_for_the_child_picker_of_its_popup() {
    use crate::adapters::ui::popup::PopupScope;
    use crate::app::dispatch::plugin_popup_events::close_retired_window;
    let (mut mgr, stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    open_tool_in(&mut a, &mut a_session);
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut a, a_session.borrow_mut())),
    );
    let owner = mgr
        .popup_instances()
        .map(|(id, _)| id)
        .next()
        .expect("opened");
    crate::adapters::ui::popup::kinds::file_picker::instances::install_for_test(
        &mut a,
        PopupScope::Window,
        child_picker(owner),
    );
    drop(stub.drain_requests());

    close_retired_window(&mut a, std::iter::empty(), Some(&mut mgr));

    let sent = stub.drain_requests();
    let result = sent
        .iter()
        .find(|(_, params)| params.to_string().contains("file_picker.result"))
        .unwrap_or_else(|| panic!("file_picker.result sent: {sent:?}"));
    let text = result.1.to_string();
    assert!(text.contains("\"cancelled\":true"), "{text}");
    assert!(text.contains("\"request_id\":42"), "{text}");
}

/// 플러그인 팝업 `owner`가 요청한 자식 파일 피커.
fn child_picker(owner: u64) -> crate::state::FilePickerData {
    crate::state::FilePickerData {
        save_name: None,
        folder: false,
        request_id: crate::state::FilePickerRequestId(1),
        mirror_ws_id: None,
        remote_host: None,
        current_dir: "/tmp".to_string(),
        load: crate::state::FpLoadState::Empty,
        local_query: None,
        folds_case: false,
        entries: Vec::new(),
        selected: Vec::new(),
        row_focus: Default::default(),
        result: None,
        requester: Some(crate::state::FilePickerRequester {
            plugin_id: PLUGIN.to_string(),
            request_id: 42,
            owner_popup_instance: Some(owner),
            origin_surface_id: None,
        }),
        filters: Vec::new(),
    }
}

/// 버리는 창의 팝업이 다른 창에 연 자식 파일 피커도 취소되고, 그 창의 다음 프레임 경로로 plugin에 취소 결과가 간다.
#[test]
fn closing_a_window_cancels_the_child_picker_its_popup_opened_in_another_window() {
    use crate::adapters::ui::popup::PopupScope;
    use crate::app::dispatch::plugin_popup_events::{
        close_retired_window, drain_plugin_popup_events,
    };
    let (mut mgr, stub) = manager();
    let (mut a, mut a_session) = crate::state::tests::test_state();
    let (mut b, mut b_session) = crate::state::tests::test_state();
    open_tool_in(&mut a, &mut a_session);
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut a, a_session.borrow_mut())),
    );
    let owner = mgr
        .popup_instances()
        .map(|(id, _)| id)
        .next()
        .expect("opened");
    crate::adapters::ui::popup::kinds::file_picker::instances::install_for_test(
        &mut b,
        PopupScope::Window,
        child_picker(owner),
    );
    drop(stub.drain_requests());

    close_retired_window(&mut a, std::iter::once(&mut b), Some(&mut mgr));
    // 다음 프레임: 남은 창의 닫기 큐를 비우고, 닫기 훅이 결과를 채우고, App이 결과를 배달한다.
    drain_plugin_popup_events(std::iter::once(&mut b), Some(&mut mgr));
    for closed in b.popups.take_closed_queue() {
        crate::adapters::ui::popup::kinds::file_picker::instances::finish(&mut b, &closed);
    }
    let finished = crate::app::dispatch::file_picker::take_outcomes(&mut b);
    assert_eq!(finished.len(), 1, "the picker in the other window closed");
    assert!(finished[0].0.cancelled);
    {
        let engine = b_session.borrow_mut();
        for (outcome, requester) in &finished {
            crate::app::dispatch::file_picker::deliver_outcome(
                &mut b,
                &engine,
                Some(&mut mgr),
                requester.as_ref(),
                outcome,
            );
        }
    }

    let sent = stub.drain_requests();
    let closed = sent
        .iter()
        .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
        .count();
    assert_eq!(closed, 1, "the manager closes the popup once: {sent:?}");
    let result = sent
        .iter()
        .find(|(_, params)| params.to_string().contains("file_picker.result"))
        .unwrap_or_else(|| panic!("file_picker.result sent: {sent:?}"));
    let text = result.1.to_string();
    assert!(text.contains("\"cancelled\":true"), "{text}");
    assert!(text.contains("\"request_id\":42"), "{text}");
}

#[cfg(target_os = "linux")]
mod popup_layout_tests;

#[cfg(target_os = "linux")]
#[test]
fn picker_request_before_the_first_frame_finds_the_owner_in_the_second_parked_root() {
    use crate::adapters::ui::popup::{
        key_input::focus::PopupNode, kinds::file_picker::FILE_PICKER_POPUP_ID,
    };
    use crate::ipc::caller::CallerContext;
    use crate::ipc::handler::{Handled, pipeline::gate};
    if crate::test_support::rerun_alone(
        module_path!(),
        "picker_request_before_the_first_frame_finds_the_owner_in_the_second_parked_root",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let events = crate::app::attach::auto_attach::test_rig::event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            winit::window::WindowId::from(11),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let (first, first_session) = crate::state::tests::test_state();
    let first = app.engines.park_for_test(first, first_session);
    let (mut owner, mut owner_session) = crate::state::tests::test_state();
    let (mut mgr, _stub) = manager();
    open_tool_in(&mut owner, &mut owner_session);
    open_pending_popups(
        Some(&mut mgr),
        std::iter::once((&mut owner, owner_session.borrow_mut())),
    );
    let id = mgr.popup_instances().next().expect("open").0;
    let second = app.engines.park_for_test(owner, owner_session);
    app.plugin_manager = Some(mgr);
    let request = serde_json::from_value(serde_json::json!({
        "jsonrpc":"2.0","id":1,"method":"file_picker.trigger","params":{"owner_popup_instance":id}
    }))
    .unwrap();
    for caller_id in ["com.example.unrelated", PLUGIN] {
        let caller = CallerContext::Plugin {
            plugin_id: caller_id.into(),
        };
        let (state, mut engine) = app.engines.parked_session_mut(first).unwrap();
        let checked = gate::check_request(&mut app.services, state, &mut engine, &request, &caller)
            .expect("call admitted");
        let (Handled::Now(reply), _) = app.dispatch_checked(&checked) else {
            panic!("immediate picker reply")
        };
        if caller_id == PLUGIN {
            assert!(reply.result.is_some(), "{reply:?}");
        } else {
            assert_eq!(reply.error.unwrap().code, -32602);
        }
        let (other, _) = app.engines.parked_session_mut(first).unwrap();
        assert!(!other.popups.is_open(FILE_PICKER_POPUP_ID));
        let (owner, _) = app.engines.parked_session_mut(second).unwrap();
        let child = owner.popups.instances_of(FILE_PICKER_POPUP_ID).next();
        assert_eq!(child.is_some(), caller_id == PLUGIN);
        if let Some(child) = child {
            assert_eq!(owner.popups.parent_of(child), Some(PopupNode::Plugin(id)));
        }
    }
}

#[test]
fn closing_a_host_or_plugin_parent_closes_its_mixed_subtree_with_one_wire_close_per_plugin() {
    use crate::adapters::ui::popup::{
        PopupCloseReason, PopupPayload, PopupScope, key_input::focus::PopupNode,
        kinds::file_picker::FILE_PICKER_POPUP_ID,
    };
    use crate::app::dispatch::plugin_popup_events::drain_plugin_popup_events;
    use crate::intent::OpenRequest;
    for (close_host, queued_escape) in [(true, false), (true, true), (false, false), (false, true)]
    {
        let (mut state, _) = crate::state::tests::test_state();
        let (mut other, _) = crate::state::tests::test_state();
        let (mut mgr, stub) = manager();
        let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
            serde_json::json!({ "scope_kind":"window", "size":{"width":200,"height":100} }),
        )
        .unwrap()
        .to_decl();
        mgr.declare_popup(PLUGIN, "nested", decl).unwrap();
        // intent-exempt: the fixture builds a mixed host/plugin branch at the internal mount entry point.
        let host = state
            .popups
            .open_request(&OpenRequest::new("notifications", PopupScope::Window), true)
            .unwrap();
        let mut parent = PopupNode::Host(host);
        let mut plugins = Vec::new();
        for name in ["viewer", "nested"] {
            let id = mgr
                .open_popup_instance(PLUGIN, name, serde_json::Value::Null)
                .unwrap();
            state.popups.mount_plugin(
                id,
                mgr.take_popup_node_key(id).unwrap(),
                &PopupScope::Window,
                Some(parent),
            );
            parent = PopupNode::Plugin(id);
            plugins.push(id);
        }
        let picker = OpenRequest::new(FILE_PICKER_POPUP_ID, PopupScope::Window)
            .with_payload(PopupPayload::FilePicker(Box::new(child_picker(plugins[1]))))
            .with_plugin_parent(Some(plugins[1]));
        // intent-exempt: the internal mixed-tree fixture opens a child with its real payload.
        let picker = state.popups.open_request(&picker, false).unwrap();
        assert_eq!(
            state
                .popups
                .parent_of(state.popups.instance(picker).unwrap()),
            Some(parent)
        );
        assert!(state.popups.has_open_child(PopupNode::Host(host)));
        assert!(state.plugin_popup_has_open_child(plugins[0]));
        assert!(state.plugin_popup_has_open_child(plugins[1]));
        if queued_escape {
            other
                .plugin_popup_closes
                .push((plugins[1], tasty_plugin_protocol::PopupCloseReason::Escape));
        }
        if close_host {
            // intent-exempt: exercise the explicit parent-close entry point.
            state.popups.close_instance(host, PopupCloseReason::Command);
        } else {
            state.plugin_popup_closes.push((
                plugins[0],
                tasty_plugin_protocol::PopupCloseReason::PluginRequest,
            ));
        }
        drain_plugin_popup_events([&mut state, &mut other].into_iter(), Some(&mut mgr));
        drain_plugin_popup_events([&mut state, &mut other].into_iter(), Some(&mut mgr));
        assert_eq!(mgr.popup_instances().count(), 0);
        assert_eq!(state.popups.plugin_popup_ids().count(), 0);
        assert_eq!(state.popups.instance(host).is_some(), !close_host);
        let records = state.popups.take_closed_queue();
        let closed = records
            .iter()
            .find(|closed| closed.instance == picker)
            .unwrap();
        assert_eq!(closed.reason, PopupCloseReason::ParentClosed);
        let data =
            crate::adapters::ui::popup::kinds::file_picker::instances::picker_of(&closed.payload)
                .unwrap();
        assert_eq!(data.result, Some(crate::state::FilePickerResult::Cancelled));
        let sent: Vec<_> = stub
            .drain_requests()
            .into_iter()
            .filter(|(method, _)| method == tasty_plugin_protocol::METHOD_POPUP_CLOSED)
            .collect();
        assert_eq!(sent.len(), 2);
        for (id, reason) in [
            (
                plugins[0],
                if close_host {
                    "host_shutdown"
                } else {
                    "plugin_request"
                },
            ),
            (
                plugins[1],
                if queued_escape {
                    "escape"
                } else {
                    "host_shutdown"
                },
            ),
        ] {
            assert!(
                sent.iter()
                    .any(|(_, msg)| msg["instance_id"] == id && msg["reason"] == reason),
                "{sent:?}"
            );
        }
    }
}

#[test]
#[cfg(debug_assertions)]
fn two_windows_rank_locally_while_debug_lists_track_opens_and_raises_across_windows() {
    use crate::adapters::ui::popup::{PopupScope, defs};
    use crate::app::dispatch::plugin_popup_events::drain_plugin_popup_events;
    use serde_json::json;

    let (mut mgr, _stub) = manager();
    let (mut first, _first_session) = crate::state::tests::test_state();
    let (mut second, _second_session) = crate::state::tests::test_state();
    let name = "notifications";
    let open_host = |state: &mut MainViewState| {
        state.popups.register_def(defs::find(name).unwrap(), 1.0);
        crate::intent::popup::open_for_test(
            state,
            &crate::intent::OpenRequest::new(name, PopupScope::Window),
            false,
        );
        state.popups.instances_of(name).next().unwrap().instance
    };
    let host_stamp = |state: &MainViewState| {
        let stamp = state.popups.debug_instances(name)[0]["z_seq"]
            .as_u64()
            .unwrap();
        assert_eq!(state.popups.debug_geometry(name).unwrap().0, stamp);
        stamp
    };
    let plugin_stamp = |mgr: &PluginManager| {
        crate::adapters::ipc::handler::debugging::popup::handle_list(Some(mgr), json!(1), |_| None)
            .result
            .unwrap()["instances"][0]["z_seq"]
            .as_u64()
            .unwrap()
    };

    let left = open_host(&mut first);
    let first_stamp = host_stamp(&first);
    let id = mgr
        .open_targeted_popup_instance(PLUGIN, "viewer", json!({}))
        .unwrap();
    crate::plugin_bridge::popup_scope::mount_opened_popup(&mut first, &mut mgr, id, None);
    let opened = plugin_stamp(&mgr);
    let right = open_host(&mut second);
    let other = host_stamp(&second);
    assert!(first_stamp < opened && opened < other);
    // 순번의 시작 값은 두 창이 같고 그 뒤는 창마다 따로 센다.
    let start = first.popups.instance(left).unwrap().z_seq;
    assert_eq!(second.popups.instance(right).unwrap().z_seq, start);
    assert_eq!(first.popups.plugin_scope_and_rank(id).unwrap().1, start + 1);
    assert!(second.popups.plugin_scope_and_rank(id).is_none());

    assert!(first.popups.focus_passive(name));
    let raised_host = host_stamp(&first);
    assert!(other < raised_host);
    assert_eq!(host_stamp(&second), other);
    assert_eq!(first.popups.instance(left).unwrap().z_seq, start + 2);
    first.plugin_popup_focus_bumps.push(id);
    drain_plugin_popup_events([&mut first, &mut second].into_iter(), Some(&mut mgr));
    assert!(raised_host < plugin_stamp(&mgr));
    assert_eq!(first.popups.plugin_scope_and_rank(id).unwrap().1, start + 3);
    assert!(second.popups.focus_passive(name));
    assert_eq!(second.popups.instance(right).unwrap().z_seq, start + 1);
    assert!(plugin_stamp(&mgr) < host_stamp(&second));
}
