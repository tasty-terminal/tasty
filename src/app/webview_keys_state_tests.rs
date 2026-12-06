//! 제품 상태 시험: native WebView 가 넘긴 키를 한 창 대기열에 넣고 제품 소비 루프(`consume_native_inputs`)로 소비한 뒤 창
//! 상태를 본다.
//! 시험 창이 제품 소비자 trait(`ForwardedKeyConsumer`)를 구현한다. 키 처리는 제품 디스패치(`App::dispatch_forwarded_webview_key`)
//! 와 같은 순서로 수신 게이트와 입력 시점 후보 순서(`forwarded_key_target`·`ReceivedCommands::ordered`, 제품과 같은
//! 함수), 새로고침(`native_refresh_outcome`), 내장 단축키(`MainView::handle_keybinding_shortcuts`)를 부른다. 조기 적용은 제품과
//! 같은 판정(`user_focus_open_queued`)이 참이면 꺼낸 요청 묶음을 제품의 세션 묶음 처리(`dispatch_state_intents`: 요청 분류
//! `classify_intent`, 즉시 요청 처리 `dispatch_one_intent`)에 `view` 없이 넘기고, 돌아온 Domain 요청이 없음을 확인한 뒤
//! plugin 팝업 열기를 `open_pending_popups` 로 처리한다. 결과 알림은 루프가 건넨 키 ID·surface 와 재전송 판정
//! (`resends_to_page`)을 기록한다. 제품 디스패치의 단계 순서와 App 소비자의 위임(처리·적용·알림)은
//! `source_guards::press_focus_call_sites` 와 `source_guards::window_key_gate_call_sites` 가, 조기 적용의 App 디스패치
//! 함수(`apply_user_focus_opens` ~ `EngineScanMut::resolve`, `dispatch_pending_popup_opens`)의 본문은
//! `window_key_gate_call_sites::early_focus_opens_reach_the_handlers_the_state_test_calls` 의 표가 고정한다.
//!
//! 범위 밖: App 의 창 조회와 modal 창, html surface view 단계(`run_received_surface_key`)와 창 제어·스크립트 단계, WebView
//! 사본에 결과를 넣는 일, 조기 적용의 다른 창·parked 세션과 domain 요청 처리, 공유 즉시 처리기의 `view` 가 Some 인 갈래,
//! engine 접근 공용 함수(`EngineScanMut::from_fields`·`split`·`sessions`, `EngineRegistry::split_by_id`)와 View
//! 다운캐스트(`View::as_main`·`as_main_mut`. 시험은 세션을 직접 빌린다), native 콜백의 편집 판정과 수집.
//! 내장 단축키 단계가 `EventLoopProxy` 를 받으므로 X11 `EventLoop` 가 필요하고, `EventLoop` 는 프로세스에 하나뿐이라
//! 시험마다 새 프로세스에서 혼자 돈다.

use crate::adapters::ui::input::key_level::{KeyLevel, PathLevels};
use crate::host_api::webview::keys::ReceivedBinding;
use std::sync::Arc;

use winit::keyboard::{Key, ModifiersState};

use super::{
    ForwardedKeyConsumer, ForwardedKeyOutcome, NativeInputConsumer, consume_native_inputs,
    forwarded_key_target, native_refresh_outcome,
};
use crate::adapters::ui::popup::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::plugin::PluginManager;
use crate::state::MainViewState;
use crate::state::focus_node::FocusNode;
use crate::view::main::MainView;
use crate::webview::WebViewKeyEvent;

const PLUGIN: &str = "com.example.webview-key-popup";
/// plugin 전역 명령의 기본 조합. 기본 프리셋의 host 바인딩과 겹치지 않는다.
const PLUGIN_COMBO: &str = "ctrl+alt+y";

/// 키를 받은 WebView 가 있는 창 하나.
struct Window {
    state: MainViewState,
    session: crate::runtime::engine_session::EngineSession,
    /// 제품 즉시 요청 처리(`dispatch_state_intents`)가 받는 App 서비스.
    core: crate::app::services::AppServices,
    mgr: Option<PluginManager>,
    proxy: winit::event_loop::EventLoopProxy<crate::AppEvent>,
    /// 키를 받은 WebView 의 surface. 시험이 따로 정하지 않으면 창의 포커스 surface 다.
    received: u32,
    /// 결과 알림에 건넨 (키 ID, 결과).
    finished: Vec<(u64, ForwardedKeyOutcome)>,
    /// 소비할 대기열.
    inputs: Vec<crate::webview::NativeInput>,
    /// 창의 편집 키 다리(Ctrl+V 붙여넣기). 키 쥘 곳은 받은 surface 로 시작한다.
    bridge: crate::webview::WebViewKeyBridge,
}

impl Window {
    fn new(proxy: winit::event_loop::EventLoopProxy<crate::AppEvent>) -> Self {
        let (state, mut session) = crate::state::tests::test_state();
        let received = {
            let engine = session.borrow_mut();
            state
                .focused_surface_id(&engine.read())
                .expect("포커스 surface")
        };
        let bridge = crate::webview::WebViewKeyBridge::new();
        bridge.set_policy(crate::webview::HostShortcutPolicy::new(
            crate::webview::ShortcutSources {
                edit: vec![(
                    crate::webview::WebViewEditAction::Paste,
                    vec!["ctrl+v".to_string()],
                )],
                ..Default::default()
            },
        ));
        bridge.set_key_holder(Some(received));
        Self {
            state,
            session,
            core: crate::adapters::ipc::handler::cli_entry_tests::test_core(),
            mgr: None,
            proxy,
            received,
            finished: Vec::new(),
            inputs: Vec::new(),
            bridge,
        }
    }

    /// 그 자리의 native 콜백이 받은 surface 의 Ctrl+V 를 막는지(`WebViewKeySink::blocks_edit_key`).
    fn paste_blocked(&self) -> bool {
        use crate::host_api::webview::keys::WebViewKeySink;
        self.bridge.blocks_edit_key(
            self.received,
            &Key::Character("v".into()),
            &winit::keyboard::PhysicalKey::Unidentified(
                winit::keyboard::NativeKeyCode::Unidentified,
            ),
            ModifiersState::CONTROL,
        )
    }

    fn key(&self, id: u64, ch: &str, mods: ModifiersState) -> WebViewKeyEvent {
        let read = self.session.read();
        let kb = &read.settings.keybindings;
        let commands = self
            .mgr
            .as_ref()
            .map(|m| crate::plugin_bridge::key_dispatch::webview_command_bindings(m, kb))
            .unwrap_or_default();
        let policy = crate::adapters::ui::input::shortcuts::webview_shortcut_policy(
            kb,
            commands,
            read.settings.general.workspace_categories_enabled,
        );
        let key = Key::Character(ch.into());
        let commands = policy
            .capture(&key, mods, None, false)
            .expect("host shortcut");
        WebViewKeyEvent {
            id,
            surface_id: self.received,
            key,
            commands,
            mods,
        }
    }

    /// 한 창 대기열에 든 전달 키들을 제품 소비 루프로 소비하고 키마다의 결과를 돌려준다.
    fn consume(&mut self, keys: Vec<WebViewKeyEvent>) -> Vec<ForwardedKeyOutcome> {
        self.inputs = keys
            .into_iter()
            .map(crate::webview::NativeInput::Forwarded)
            .collect();
        consume_native_inputs(self, winit::window::WindowId::from(1));
        self.finished.iter().map(|(_, outcome)| *outcome).collect()
    }

    /// 결과 알림마다 (키 ID, 페이지로 다시 넣는지).
    fn resent(&self) -> Vec<(u64, bool)> {
        self.finished
            .iter()
            .map(|(key_id, outcome)| (*key_id, outcome.resends_to_page()))
            .collect()
    }

    fn focus_node(&mut self) -> FocusNode {
        let engine = self.session.borrow_mut();
        self.state.normalize_focus(&engine);
        self.state.focus_node(&engine)
    }
}

impl ForwardedKeyConsumer for Window {
    /// 제품 디스패치의 창 단계: 게이트·plugin 단축키 → 새로고침 → 받은 surface 의 내장 단축키.
    fn dispatch(
        &mut self,
        _id: winit::window::WindowId,
        ev: WebViewKeyEvent,
    ) -> ForwardedKeyOutcome {
        let engine = self.session.borrow_mut();
        let Some(target) = forwarded_key_target(&mut self.state, &engine, false, ev.surface_id)
        else {
            return ForwardedKeyOutcome::Gated;
        };
        let read = engine.read();
        let cells = crate::adapters::ui::input::shortcuts::CellGeometry {
            w: crate::model::PhysicalPx(8.0),
            h: crate::model::PhysicalPx(16.0),
            scale_factor: 1.0,
        };
        let rect = crate::model::PhysicalRect {
            x: crate::model::PhysicalPx(0.0),
            y: crate::model::PhysicalPx(0.0),
            width: crate::model::PhysicalPx(1280.0),
            height: crate::model::PhysicalPx(800.0),
        };
        for candidate in ev.commands.ordered() {
            match candidate {
                ReceivedBinding::Plugin(scope, command) => {
                    if crate::app::plugin_glue::shortcut::run_forwarded_plugin_binding(
                        &mut self.state,
                        &engine,
                        self.mgr.as_mut(),
                        scope,
                        command,
                        target,
                    ) {
                        return ForwardedKeyOutcome::Handled;
                    }
                }
                ReceivedBinding::Host(level) => {
                    if level == KeyLevel::Surface
                        && let Some(outcome) = native_refresh_outcome(&mut self.state, &read, &ev)
                    {
                        if outcome == ForwardedKeyOutcome::Handled {
                            return outcome;
                        }
                        continue;
                    }
                    let kb = crate::adapters::ui::input::key_path::path_keybindings(
                        &ev.commands.keybindings,
                        Some(PathLevels::only(level)),
                    );
                    if MainView::handle_keybinding_shortcuts(
                        &mut self.state,
                        &read,
                        &kb,
                        &ev.key,
                        ev.mods,
                        &target,
                        rect,
                        cells,
                        &self.proxy,
                    ) {
                        return ForwardedKeyOutcome::Handled;
                    }
                }
            }
        }
        ForwardedKeyOutcome::NotHandled
    }

    /// 조기 적용: 제품과 같은 판정이 참이면 host 요청과 plugin 팝업 열기를 그 자리에서 처리한다.
    fn apply_focus_opens(&mut self, _id: winit::window::WindowId) {
        if !self.state.user_focus_open_queued(self.mgr.as_ref()) {
            return;
        }
        let batch = self.state.take_pending_intents();
        let mut engine = self.session.borrow_mut();
        let domain = crate::app::dispatch::intents::dispatch_state_intents(
            &mut self.core,
            &mut self.state,
            &mut engine,
            batch,
            self.mgr.as_ref(),
            None,
        );
        assert!(
            domain.is_empty(),
            "이 장면의 요청은 즉시 처리하는 host 요청뿐이다: {domain:?}"
        );
        crate::app::dispatch::popup_opens::open_pending_popups(
            self.mgr.as_mut(),
            std::iter::once((&mut self.state, engine)),
        );
    }

    fn finish(
        &mut self,
        _id: winit::window::WindowId,
        surface_id: u32,
        key_id: u64,
        outcome: ForwardedKeyOutcome,
    ) {
        assert_eq!(
            surface_id, self.received,
            "키 {key_id} 의 결과를 다른 WebView 에 알린다"
        );
        self.finished.push((key_id, outcome));
    }
}

/// 누름과 게시는 제품 함수(`press_and_publish`, `key_release::publish_key_holder`)로 창의 다리에 적용한다.
impl NativeInputConsumer for Window {
    fn begin_native_inputs(&mut self, _id: winit::window::WindowId) -> bool {
        true
    }

    fn next_native_input(
        &mut self,
        _id: winit::window::WindowId,
    ) -> Option<crate::webview::NativeInput> {
        (!self.inputs.is_empty()).then(|| self.inputs.remove(0))
    }

    fn end_native_inputs(&mut self, _id: winit::window::WindowId) {}

    fn publish_key_holder(&mut self, _id: winit::window::WindowId) {
        let engine = self.session.borrow_mut();
        crate::app::webview_sync::key_release::publish_key_holder(
            &mut self.state,
            engine.core,
            &self.bridge,
            &|_| true,
        );
    }

    fn native_press(
        &mut self,
        _id: winit::window::WindowId,
        surface_id: u32,
        kind: crate::webview::PressKind,
    ) {
        let engine = self.session.borrow_mut();
        super::press_and_publish(
            &mut self.state,
            engine.core,
            &self.bridge,
            surface_id,
            kind,
            &|_| true,
        );
    }
}

fn event_loop() -> winit::event_loop::EventLoop<crate::AppEvent> {
    crate::x11_test_loop::x11_event_loop()
}

fn ctrl_shift() -> ModifiersState {
    ModifiersState::CONTROL | ModifiersState::SHIFT
}

/// 기본 프리셋의 두 바인딩이 이 시험이 넣는 키와 실제 수식키 그대로 맞는다.
fn assert_default_bindings(w: &mut Window) {
    let keys = [
        w.key(0, "P", ctrl_shift()),
        w.key(0, "I", ctrl_shift()),
        w.key(0, "b", ModifiersState::CONTROL),
    ];
    let engine = w.session.borrow_mut();
    let read = engine.read();
    let kb = &read.settings.keybindings;
    for (binding, key) in [
        &kb.toggle_command_palette,
        &kb.toggle_notifications,
        &kb.toggle_sidebar_collapse,
    ]
    .into_iter()
    .zip(keys)
    {
        assert!(
            crate::shortcuts::matches_any_binding(binding, &key.key, key.mods),
            "{binding:?} 가 {key:?} 와 맞지 않는다"
        );
    }
}

/// host 갈래. Given WebView 가 키 포커스를 쥔 창, When 한 번의 수집에 [Ctrl+Shift+P(명령 팔레트), Ctrl+B(sidebar
/// 접기)] 가 들면, Then 첫 키는 처리되고 그 자리에서 팔레트가 열려 포커스 노드가 된다. 둘째 키는 팔레트의 게이트에
/// 막혀(`Gated`) sidebar 가 그대로이고, 두 키 모두 페이지로 다시 넣지 않는다.
#[test]
fn a_palette_opened_by_a_forwarded_key_gates_the_next_key_in_the_window_state() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_palette_opened_by_a_forwarded_key_gates_the_next_key_in_the_window_state",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    assert_default_bindings(&mut w);
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![
        w.key(1, "P", ctrl_shift()),
        w.key(2, "b", ModifiersState::CONTROL),
    ];
    let outcomes = w.consume(batch);
    assert_eq!(
        outcomes,
        [ForwardedKeyOutcome::Handled, ForwardedKeyOutcome::Gated]
    );
    assert_eq!(
        w.state.sidebar_collapsed, collapsed,
        "둘째 키가 sidebar 를 바꿨다"
    );
    assert_eq!(
        w.resent(),
        [(1, false), (2, false)],
        "Gated 를 페이지로 다시 넣었다"
    );
    let FocusNode::Popup(PopupNode::Host(iid)) = w.focus_node() else {
        panic!("포커스 노드가 host 팝업이 아니다: {:?}", w.focus_node());
    };
    assert_eq!(
        w.state.popups.instance(iid).map(|p| p.id),
        Some(COMMAND_PALETTE_POPUP_ID)
    );
}

/// passive 대조. Given 같은 창, When [Ctrl+Shift+I(알림 목록 토글, 포커스를 요청하지 않는 열기), Ctrl+B] 가 들면,
/// Then 조기 적용이 일어나지 않아 둘째 키가 실행되고(sidebar 반전), 그때 알림 목록은 닫힌 채이며 그 요청이 대기열에
/// 남는다.
#[test]
fn a_passive_open_by_a_forwarded_key_stays_queued_and_the_next_key_runs() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_passive_open_by_a_forwarded_key_stays_queued_and_the_next_key_runs",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    assert_default_bindings(&mut w);
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![
        w.key(1, "I", ctrl_shift()),
        w.key(2, "b", ModifiersState::CONTROL),
    ];
    let outcomes = w.consume(batch);
    assert_eq!(
        outcomes,
        [ForwardedKeyOutcome::Handled, ForwardedKeyOutcome::Handled]
    );
    assert_eq!(w.state.sidebar_collapsed, !collapsed, "둘째 키가 실행됐다");
    assert_eq!(w.resent(), [(1, false), (2, false)]);
    assert!(
        !w.state.popups.is_open("notifications"),
        "알림 목록이 열렸다"
    );
    let queued: Vec<_> = w
        .state
        .pending_intents
        .iter()
        .map(|i| format!("{:?}", i.body))
        .collect();
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert!(
        queued[0].contains("TogglePopup") && queued[0].contains("notifications"),
        "{queued:?}"
    );
}

/// 창 범위 팝업 `viewer` 를 선언하고, 그 팝업을 여는 전역 명령을 기본 조합 `PLUGIN_COMBO` 로 등록한 관리자.
fn plugin_manager() -> (PluginManager, tasty_host_plugin::manager::CallerStub) {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"WebView key popup\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n\
         [[contributes.commands]]\nid = \"open\"\ntitle_i18n_key = \"open.title\"\n\
         default_keybinding = \"{PLUGIN_COMBO}\"\nscope = \"global\"\n\
         action = {{ kind = \"open_popup\", popup_id = \"{PLUGIN}/viewer\" }}\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/webview-key-popup"),
        manifest: manifest.clone(),
    }]);
    mgr.command_registry.register_plugin(&manifest);
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        serde_json::json!({ "scope_kind": "window", "size": { "width": 200, "height": 100 } }),
    )
    .expect("spec")
    .to_decl();
    mgr.declare_popup(PLUGIN, "viewer", decl).expect("declare");
    (mgr, stub)
}

/// 같은 키로 열린 페이지의 창 단축키와 플러그인 전역 명령 중 입력 당시 가까웠던 창 단축키만 실행된다.
#[test]
fn a_queued_window_shortcut_beats_global_even_after_its_key_is_reassigned() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_queued_window_shortcut_beats_global_even_after_its_key_is_reassigned",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    let (mgr, _stub) = plugin_manager();
    w.mgr = Some(mgr);
    let mods = ModifiersState::CONTROL | ModifiersState::ALT;
    assert!(
        w.session
            .borrow_mut()
            .runtime
            .settings
            .keybindings
            .set_field("toggle_sidebar_collapse", PLUGIN_COMBO)
    );
    let captured = w.key(1, "y", mods);
    let collapsed = w.state.sidebar_collapsed;
    let visible = w.state.sidebar_visible;
    {
        let kb = &mut w.session.borrow_mut().runtime.settings.keybindings;
        assert!(kb.clear_field("toggle_sidebar_collapse"));
        assert!(kb.set_field("toggle_sidebar", PLUGIN_COMBO));
    }
    let next = w.key(2, "y", mods);
    assert_eq!(w.consume(vec![captured]), [ForwardedKeyOutcome::Handled]);
    assert_eq!(w.state.sidebar_collapsed, !collapsed);
    assert_eq!(w.state.sidebar_visible, visible);
    assert!(w.state.pending_popup_opens.is_empty());
    assert_eq!(
        w.consume(vec![next]).last(),
        Some(&ForwardedKeyOutcome::Handled)
    );
    assert_eq!(w.state.sidebar_collapsed, !collapsed);
    assert_eq!(w.state.sidebar_visible, !visible);
}

/// plugin 갈래. Given plugin 전역 명령이 창 범위 팝업(덮지 않음)을 여는 창, When [그 명령의 조합, Ctrl+B] 가 들면,
/// Then 첫 키는 plugin 단축키로 처리되고 그 자리에서 plugin 팝업이 열려 포커스 노드가 된다. 둘째 키는 받은 surface 가
/// 더는 키 쥘 곳이 아니므로 막혀(`Gated`) sidebar 가 그대로다. 그 조합은 WebView 가 호스트로 넘기는 plugin 전역 조합에
/// 든다(`webview_command_bindings`).
#[test]
fn a_plugin_popup_opened_by_a_forwarded_key_gates_the_next_key() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_plugin_popup_opened_by_a_forwarded_key_gates_the_next_key",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    let (mgr, _stub) = plugin_manager();
    {
        let engine = w.session.borrow_mut();
        let bindings = crate::plugin_bridge::key_dispatch::webview_command_bindings(
            &mgr,
            &engine.read().settings.keybindings,
        );
        assert!(
            bindings
                .iter()
                .any(|b| b.scope == tasty_plugin_manifest::CommandScope::Global
                    && b.keys.iter().any(|combo| combo == PLUGIN_COMBO)),
            "{bindings:?}"
        );
    }
    w.mgr = Some(mgr);
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![
        w.key(1, "y", ModifiersState::CONTROL | ModifiersState::ALT),
        w.key(2, "b", ModifiersState::CONTROL),
    ];
    let outcomes = w.consume(batch);
    assert_eq!(
        outcomes,
        [ForwardedKeyOutcome::Handled, ForwardedKeyOutcome::Gated]
    );
    assert_eq!(
        w.state.sidebar_collapsed, collapsed,
        "둘째 키가 sidebar 를 바꿨다"
    );
    assert_eq!(w.resent(), [(1, false), (2, false)]);
    let opened: Vec<u64> = w
        .mgr
        .as_ref()
        .expect("관리자")
        .popup_instances()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(
        w.focus_node(),
        FocusNode::Popup(PopupNode::Plugin(opened[0]))
    );
}

/// T-12b-7 래치 갈래. Given 설정 열기 요청을 아직 그리지 않은 창(래치), When 받은 WebView 가 Ctrl+B(sidebar 접기)를
/// 넘기면, Then 창 전체 차단에 막혀(`Gated`) sidebar 가 그대로이고 페이지로 다시 넣지 않는다.
#[test]
fn a_settings_open_request_gates_a_forwarded_shortcut() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_settings_open_request_gates_a_forwarded_shortcut",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    assert_default_bindings(&mut w);
    w.state.settings_open_requested = true;
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![w.key(1, "b", ModifiersState::CONTROL)];
    assert_eq!(w.consume(batch), [ForwardedKeyOutcome::Gated]);
    assert_eq!(w.state.sidebar_collapsed, collapsed, "sidebar 를 바꿨다");
    assert_eq!(w.resent(), [(1, false)], "Gated 를 페이지로 다시 넣었다");
}

/// T-FWD-2(래치 대조). Given 래치·모달·무대가 없고 받은 surface 가 포커스 노드인 같은 창, When 같은 Ctrl+B 가 들면,
/// Then 처리되어 sidebar 가 바뀐다.
#[test]
fn a_shortcut_forwarded_by_the_focus_node_webview_is_handled() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_shortcut_forwarded_by_the_focus_node_webview_is_handled",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    assert_default_bindings(&mut w);
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![w.key(1, "b", ModifiersState::CONTROL)];
    assert_eq!(w.consume(batch), [ForwardedKeyOutcome::Handled]);
    assert_eq!(w.state.sidebar_collapsed, !collapsed);
    assert_eq!(w.resent(), [(1, false)]);
}

/// 클립보드 조합 장면의 창: `copy`에서 Ctrl+Shift+C 를 빼고 그 키를 sidebar 접기(창 범위 단축키)에만 묶은 뒤, 다른 곳에
/// 덮지 않는 팝업(알림 목록)을 포커스로 연다.
fn clipboard_combo_window(w: &mut Window) {
    {
        let engine = w.session.borrow_mut();
        let kb = &mut engine.runtime.settings.keybindings;
        kb.copy.retain(|b| b != "ctrl+shift+c");
        assert!(kb.set_field("toggle_sidebar_collapse", "ctrl+shift+c"));
    }
    w.state
        .popups
        .open_centered_focused(
            "notifications",
            crate::model::popup_kind::PopupScope::Window,
        )
        .expect("알림 목록이 열린다");
    assert!(matches!(w.focus_node(), FocusNode::Popup(_)));
}

/// 클립보드 조합 갈래. Given 위 설정과 다른 곳의 덮지 않는 팝업 포커스, When 받은 WebView 가 Ctrl+Shift+C 를 넘기면,
/// Then 받은 surface 가 키 쥘 곳이 아니라 막히고(`Gated`) sidebar 가 그대로이며 페이지로 다시 넣지 않는다.
#[test]
fn a_forwarded_clipboard_combo_from_a_webview_that_is_not_the_focus_node_is_gated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_forwarded_clipboard_combo_from_a_webview_that_is_not_the_focus_node_is_gated",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    clipboard_combo_window(&mut w);
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![w.key(1, "C", ctrl_shift())];
    assert_eq!(w.consume(batch), [ForwardedKeyOutcome::Gated]);
    assert_eq!(w.state.sidebar_collapsed, collapsed, "단축키가 돌았다");
    assert_eq!(w.resent(), [(1, false)]);
}

/// T-FWD-1. Given 같은 창(다른 곳의 덮지 않는 팝업이 포커스 노드), When 받은 WebView 가 브리지가 넘기는 host 조합
/// Ctrl+B 를 넘기면, Then 받은 surface 가 포커스 노드가 아니라 처리도 재주입도 하지 않는다.
#[test]
fn a_shortcut_forwarded_by_a_webview_that_is_not_the_focus_node_is_gated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_shortcut_forwarded_by_a_webview_that_is_not_the_focus_node_is_gated",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    clipboard_combo_window(&mut w);
    {
        let engine = w.session.borrow_mut();
        let kb = &mut engine.runtime.settings.keybindings;
        assert!(kb.set_field("toggle_sidebar_collapse", "ctrl+b"));
    }
    let collapsed = w.state.sidebar_collapsed;
    let batch = vec![w.key(1, "b", ModifiersState::CONTROL)];
    assert_eq!(w.consume(batch), [ForwardedKeyOutcome::Gated]);
    assert_eq!(w.state.sidebar_collapsed, collapsed);
    assert_eq!(w.resent(), [(1, false)]);
}

/// T-FWD-4. Given 팝업 없이 포커스 노드가 창의 선택 surface 일 때, When 선택되지 않은 다른 surface 의 WebView(시험 id)가
/// 경로 키 Ctrl+B 를 넘기면, Then 그 surface 가 키 쥘 곳이 아니라 처리도 재주입도 하지 않는다.
#[test]
fn a_path_key_from_a_visible_webview_that_is_not_selected_is_gated() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_path_key_from_a_visible_webview_that_is_not_selected_is_gated",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    let mut w = Window::new(event_loop.create_proxy());
    assert_default_bindings(&mut w);
    let collapsed = w.state.sidebar_collapsed;
    w.received += 1;
    let batch = vec![w.key(1, "b", ModifiersState::CONTROL)];
    assert_eq!(w.consume(batch), [ForwardedKeyOutcome::Gated]);
    assert_eq!(w.state.sidebar_collapsed, collapsed);
    assert_eq!(w.resent(), [(1, false)]);
}

/// X1(N1a): Given WebView 가 키 쥘 곳인 창, When 한 회차 대기열의 [(그 WebView 누름,) Ctrl+Shift+P(명령 팔레트, host 가
/// 가져감)]를 소비하고 다음 그리기 전에 그 WebView 의 Ctrl+V 가 native 콜백으로 오면, Then 팔레트가 열려 포커스 노드가
/// 되고 Ctrl+V 는 다리의 게시값(팔레트, 키 쥘 곳 없음)으로 막힌다. 누름이 있든 없든 같다. 대조: 소비 전에는 막지 않는다.
#[test]
fn a_consumed_shortcut_publishes_before_the_next_edit_key() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_consumed_shortcut_publishes_before_the_next_edit_key",
    ) {
        return;
    }
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = event_loop();
    for with_press in [false, true] {
        let mut w = Window::new(event_loop.create_proxy());
        assert_default_bindings(&mut w);
        let received = w.received;
        let mut inputs = Vec::new();
        if with_press {
            inputs.push(crate::webview::NativeInput::Press {
                surface_id: received,
                kind: crate::webview::PressKind::Click,
            });
        }
        inputs.push(crate::webview::NativeInput::Forwarded(w.key(
            1,
            "P",
            ctrl_shift(),
        )));
        w.inputs = inputs;
        assert!(!w.paste_blocked(), "대조: 소비 전 누름 {with_press}");
        consume_native_inputs(&mut w, winit::window::WindowId::from(1));
        assert_eq!(
            w.finished,
            [(1, ForwardedKeyOutcome::Handled)],
            "누름 {with_press}"
        );
        let FocusNode::Popup(PopupNode::Host(iid)) = w.focus_node() else {
            panic!("포커스 노드가 host 팝업이 아니다: {:?}", w.focus_node());
        };
        assert_eq!(
            w.state.popups.instance(iid).map(|p| p.id),
            Some(COMMAND_PALETTE_POPUP_ID)
        );
        assert!(
            w.paste_blocked(),
            "누름 {with_press}: 열린 팔레트 뒤의 Ctrl+V 를 막지 않는다"
        );
    }
}

/// X1 한계: Given WebView 가 키 쥘 곳인 창, When Ctrl+Shift+P 가 대기열에 든 채 아직 소비되지 않았을 때 같은
/// WebView 의 Ctrl+V 가 native 콜백으로 오면, Then 그 Ctrl+V 는 지금 게시값(그 WebView)으로 판정돼 막히지 않는다. 앞
/// 단축키가 소비되기 전의 경계는 이 판이 다루지 않는다(그 자리 판정 그대로).
#[test]
fn an_edit_key_before_its_shortcut_is_consumed_keeps_the_open_gate() {
    use crate::host_api::webview::keys::WebViewKeySink;
    let (_state, mut session) = crate::state::tests::test_state();
    let received = {
        let engine = session.borrow_mut();
        _state
            .focused_surface_id(&engine.read())
            .expect("포커스 surface")
    };
    let bridge = crate::webview::WebViewKeyBridge::new();
    bridge.set_policy(crate::webview::HostShortcutPolicy::new(
        crate::webview::ShortcutSources {
            host: vec!["ctrl+shift+p".to_string()],
            edit: vec![(
                crate::webview::WebViewEditAction::Paste,
                vec!["ctrl+v".to_string()],
            )],
            ..Default::default()
        },
    ));
    bridge.set_key_holder(Some(received));
    let unknown =
        winit::keyboard::PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Unidentified);
    assert!(
        bridge
            .forward_key(received, Key::Character("P".into()), unknown, ctrl_shift())
            .is_some()
    );
    let v = Key::Character("v".into());
    assert!(!bridge.blocks_edit_key(received, &v, &unknown, ModifiersState::CONTROL));
    assert_eq!(
        bridge.edit_action(received, &v, &unknown, ModifiersState::CONTROL),
        Some(crate::webview::WebViewEditAction::Paste)
    );
}
