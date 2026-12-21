//! Window presses use the production branch capture, node dispatcher, and bound command.
//! Forwarded WebView presses use the native entry point. The queued popup identifies
//! which command ran and the surface to which it was bound.

use std::sync::Arc;

use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
use crate::adapters::ui::input::key_class::KeyEventValue;
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::plugin::PluginManager;
use crate::state::MainViewState;

const PLUGIN: &str = "com.example.key-gate";
/// plugin surface A 의 id. 같은 pane 의 첫 탭이다.
const A: u32 = 1;
/// 터미널 surface B 의 id. 같은 pane 의 둘째 탭이다.
const B: u32 = 2;

/// 명령과 조합. 같은 조합 `ctrl+f9`에 Global → Surface 순서(매니페스트 순서)로 둘을 묶는다. 기본 프리셋의 host
/// 바인딩과 겹치지 않는다. 명령마다 action 이 `PLUGIN/<명령>` 팝업을 연다.
const COMMANDS: [(&str, &str, &str); 6] = [
    ("glob", "global", "ctrl+f9"),
    ("surf", "surface", "ctrl+f9"),
    ("glob_only", "global", "ctrl+f10"),
    ("surf_only", "surface", "ctrl+f11"),
    ("esc", "global", "escape"),
    ("letter", "global", "a"),
];

/// 같은 pane 에 plugin surface A(첫 탭)와 터미널 B(둘째 탭)가 있는 창. `focus` 탭을 고른다.
fn scene(
    focus: u32,
) -> (
    MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    crate::i18n::init("en");
    let mut events = vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: 1,
            name: "w".into(),
            category: 0,
            index: 0,
            pane: 1,
        },
    ];
    for (index, (id, kind)) in [(A, "demo"), (B, "terminal")].into_iter().enumerate() {
        events.push(E::TabCreated {
            id,
            pane: 1,
            index,
            name: kind.into(),
            surface: SurfaceSpec {
                id,
                kind: kind.into(),
                data: None,
            },
        });
    }
    let (mut state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    session.install_surface_object(
        A,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            A,
            "demo",
            PLUGIN.into(),
            "demo".into(),
        )),
    );
    state.goto_tab_in_pane(&session.core_state, usize::from(focus == B));
    assert_eq!(state.focused_surface_id(&session.read()), Some(focus));
    (state, session)
}

/// `COMMANDS`를 등록한 관리자.
fn manager() -> PluginManager {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let mut toml = format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Key gate\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    );
    for (id, scope, combo) in COMMANDS {
        toml.push_str(&format!(
            "[[contributes.commands]]\nid = \"{id}\"\ntitle_i18n_key = \"{id}.title\"\n\
             default_keybinding = \"{combo}\"\nscope = \"{scope}\"\n\
             action = {{ kind = \"open_popup\", popup_id = \"{PLUGIN}/{id}\" }}\n"
        ));
    }
    let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&toml).expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/key-gate"),
        manifest: manifest.clone(),
    }]);
    mgr.command_registry.register_plugin(&manifest);
    mgr
}

fn f_key(n: u8) -> (Key, KeyCode) {
    let (named, code) = match n {
        9 => (NamedKey::F9, KeyCode::F9),
        10 => (NamedKey::F10, KeyCode::F10),
        11 => (NamedKey::F11, KeyCode::F11),
        _ => unreachable!(),
    };
    (Key::Named(named), code)
}

fn escape() -> (Key, KeyCode) {
    (Key::Named(NamedKey::Escape), KeyCode::Escape)
}

fn letter_a() -> (Key, KeyCode) {
    (Key::Character("a".into()), KeyCode::KeyA)
}

/// winit 키 하나를 App 입구 순서로 처리한다. 처리했으면 참이다. App 은 plugin 단축키 단계 앞에서 그 사건의 출발 노드를
/// 정한다(`App::route_window_input` → `MainView::settle_key_event`의 정규화·끊기·판정). 끊기는 창과 같은 함수
/// (`input_segment::key_focus`)를 빈 egui 큐로 부르고, 판정은 창과 같은 `key_nodes::settle_key` 다. plugin 단계는 그
/// 값을 읽는다.
fn winit_key(
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    mgr: &mut PluginManager,
    key: (Key, KeyCode),
    mods: ModifiersState,
) -> bool {
    let step = settle_winit_key(state, session, mgr, key, mods);
    run_plugin_step(state, session, mgr, step)
}

/// App 이 winit 키 하나의 출발 노드를 정할 때 창이 함께 정하는 plugin 단계 값(정규화 → 끊기 → `settle_key`).
fn settle_winit_key(
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    manager: &PluginManager,
    (logical, code): (Key, KeyCode),
    mods: ModifiersState,
) -> (
    crate::adapters::ui::input::key_nodes::SettledKey,
    super::WindowPluginBindings,
) {
    let engine = session.borrow_mut();
    state.normalize_focus(&engine.read());
    crate::view::main::keys::input_segment::key_focus(
        state,
        &engine.read(),
        &mut crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default(
        ),
    );
    let value = KeyEventValue {
        logical: &logical,
        physical: PhysicalKey::Code(code),
        pressed: true,
        mods,
    };
    let read = engine.read();
    let egui_surface =
        crate::adapters::ui::input::key_nodes::focused_surface_takes_egui(state, &read);
    let mut commands = super::WindowPluginBindings::default();
    let plan = crate::adapters::ui::input::key_nodes::PreparedKey::capture(
        state,
        &read,
        &value,
        false,
        egui_surface,
        |lookup, path| {
            commands = super::WindowPluginBindings::for_path(
                state,
                &read,
                Some(manager),
                |_| false,
                lookup,
                mods,
                path,
            );
            commands.matches()
        },
    );
    let settled = plan.resolve(
        crate::input::tree::WindowAccess::Event(state),
        crate::input::tree::dispatch::LayoutAccess::Event(engine.core),
    );
    (settled, commands)
}

fn run_plugin_step(
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    mgr: &mut PluginManager,
    (settled, mut bindings): (
        crate::adapters::ui::input::key_nodes::SettledKey,
        super::WindowPluginBindings,
    ),
) -> bool {
    let read = session.read();
    let handled = settled
        .bindings
        .sites
        .into_iter()
        .any(|site| bindings.run_site(site, state, &read));
    bindings.finish(Some(mgr));
    handled
}

/// `sid` 가 넘긴 키 하나를 App plugin 단축키 단계에 넣는다. 처리했으면 참이다. 입구처럼
/// 포커스를 먼저 정규화한다(`forwarded_key_target`).
fn forwarded_key(
    state: &mut MainViewState,
    session: &mut crate::runtime::engine::engine_session::EngineSession,
    mgr: &mut PluginManager,
    (logical, _): (Key, KeyCode),
    mods: ModifiersState,
    sid: u32,
) -> bool {
    let engine = session.borrow_mut();
    let Some(target) =
        crate::app::webview::webview_keys::forwarded_key_target(state, &engine, false, sid)
    else {
        return false;
    };
    let kb = &engine.runtime.settings.keybindings;
    let cmds = crate::plugin_bridge::key_dispatch::webview_command_bindings(mgr, kb);
    let policy = crate::adapters::ui::input::shortcuts::webview_shortcut_policy(kb, cmds, false);
    let owner = crate::plugin_bridge::key_dispatch::plugin_surface(&engine.read(), sid);
    let Some(captured) = policy.capture(
        &logical,
        mods,
        owner.as_ref().map(|(id, _)| id.as_str()),
        false,
    ) else {
        return false;
    };
    captured.ordered().any(|candidate| {
        let crate::host_api::webview::keys::ReceivedBinding::Plugin(scope, command) = candidate
        else {
            return false;
        };
        super::run_forwarded_plugin_binding(state, &engine, Some(mgr), scope, command, target)
    })
}

/// 실행된 명령(열기 요청의 팝업 이름)과 대상 surface 를 꺼낸다.
fn ran(state: &mut MainViewState) -> Vec<(String, Option<u32>)> {
    std::mem::take(&mut state.pending_popup_opens)
        .into_iter()
        .map(|open| {
            let name = open
                .popup_id
                .strip_prefix(&format!("{PLUGIN}/"))
                .unwrap_or(&open.popup_id)
                .to_string();
            (name, open.target_surface)
        })
        .collect()
}

fn names(state: &mut MainViewState) -> Vec<String> {
    ran(state).into_iter().map(|(name, _)| name).collect()
}

/// 창 범위 명령 팔레트(범위를 덮는 `Text` 팝업)를 `scope`에 포커스로 연다.
fn open_palette(
    state: &mut MainViewState,
    session: &crate::runtime::engine::engine_session::EngineSession,
    scope: PopupScope,
) {
    state
        .popups
        .open_centered_focused(COMMAND_PALETTE_POPUP_ID, scope)
        .expect("팔레트가 열린다");
    state.normalize_focus(&session.read());
    assert!(matches!(
        state.focus_node(&session.read()),
        crate::state::focusing::focus_node::FocusNode::Popup(_)
    ));
}

/// `sid` 에 붙은 검색 띠(덮지 않는 `Text` 팝업)를 포커스로 연다.
fn open_search(
    state: &mut MainViewState,
    session: &crate::runtime::engine::engine_session::EngineSession,
    sid: u32,
) {
    state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(SEARCH_BAR_POPUP_ID, PopupScope::Surface(sid))
                .focused(),
            true,
        )
        .expect("검색 띠가 열린다");
    state.normalize_focus(&session.read());
    assert!(matches!(
        state.focus_node(&session.read()),
        crate::state::focusing::focus_node::FocusNode::Popup(_)
    ));
}

const CTRL: ModifiersState = ModifiersState::CONTROL;
const NONE: ModifiersState = ModifiersState::empty();

/// T-12b-6 (가): plugin surface A 를 덮는 팝업이 포커스. 같은 조합의 Surface → Global 명령에서 Surface 는 경로에
/// 없어 걸러지고 Global 이 돈다.
#[test]
fn a_covered_plugin_surface_runs_only_its_global_command() {
    let (mut state, mut session) = scene(A);
    let mut mgr = manager();
    open_palette(&mut state, &session, PopupScope::Window);
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(9),
        CTRL
    ));
    assert_eq!(names(&mut state), ["glob"]);
}

/// T-12b-6 (나): 같은 덮음에서 Global 전용 조합은 돈다.
#[test]
fn a_covered_plugin_surface_runs_a_global_only_command() {
    let (mut state, mut session) = scene(A);
    let mut mgr = manager();
    open_palette(&mut state, &session, PopupScope::Window);
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(10),
        CTRL
    ));
    assert_eq!(names(&mut state), ["glob_only"]);
}

/// T-12b-6 (가) 대조: 덮는 팝업이 없으면 같은 조합에서 매니페스트 순서의 첫 명령(Surface)이 돈다.
#[test]
fn an_uncovered_plugin_surface_runs_its_first_command() {
    let (mut state, mut session) = scene(A);
    let mut mgr = manager();
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(9),
        CTRL
    ));
    assert_eq!(ran(&mut state), [("surf".to_string(), Some(A))]);
}

/// T-12b-6 (다): 검색 띠(덮지 않는 `Text`)가 포커스여도 그 팝업이 쓰지 않는 plugin Global 명령은 돈다.
#[test]
fn a_search_bar_focus_lets_an_unused_plugin_global_command_run() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_search(&mut state, &session, B);
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(10),
        CTRL
    ));
    assert_eq!(names(&mut state), ["glob_only"]);
}

/// Esc 뒤 그리기 전의 첫 키: 검색 띠(덮지 않는 `Text`)에서 bare Esc 로 그 몫이 띠에 묶이고 포커스가 풀린 뒤, 그리기
/// 전에 온 글자 키는 사건 시점의 포커스 노드(터미널)에서 시작한다. 그 키에 묶인 plugin Global 명령이 돈다(띠의 묶인 몫이
/// 글자를 가져가지 않는다).
#[test]
fn a_key_after_a_bare_escape_on_the_search_bar_runs_its_plugin_global_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_search(&mut state, &session, B);
    let ctx = tasty_egui_theme::new_context();
    let mut input =
        crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput::default();
    assert!(
        input.escape(&ctx, &mut state, &session.read(), true),
        "창이 Esc 를 처리하고 사건 시점에 포커스를 푼다"
    );
    assert!(
        state.popups.bound_input_key_owner().is_some(),
        "Esc 의 몫은 검색 띠에 묶였다"
    );
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        letter_a(),
        NONE
    ));
    assert_eq!(names(&mut state), ["letter"]);
}

/// Given 검색 띠 포커스(그 입력칸이 글자 `a` 를 쓴다), When 그 키가 보류됐다가 검색 띠가 닫혀 포커스가
/// 터미널로 옮긴 뒤 재생되면, Then 재생은 그 입구 처음부터 지나 재생 시점에 다시 정한 값으로 새 노드의 plugin Global
/// 명령이 돈다. 보류 때 정한 값은 게이트가 닫혀 있어 그 값을 다시 쓰면 명령이 돌지 않는다(대조).
#[test]
fn a_held_key_replayed_after_a_focus_move_runs_the_plugin_command_of_the_new_node() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_search(&mut state, &session, B);
    let held = settle_winit_key(&mut state, &mut session, &mgr, letter_a(), NONE);
    assert!(
        held.0.bindings.sites.is_empty(),
        "보류 때 검색 띠 입력칸이 그 글자를 쓴다"
    );
    state.popups.close(SEARCH_BAR_POPUP_ID);
    assert!(
        !run_plugin_step(&mut state, &mut session, &mut mgr, held),
        "보류 때 값을 다시 쓰면 돌지 않는다"
    );
    assert!(names(&mut state).is_empty());
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        letter_a(),
        NONE
    ));
    assert_eq!(
        names(&mut state),
        ["letter"],
        "재생 시점의 노드(터미널)에서 돈다"
    );
}

/// T-12b-6 (라): 무대에서 무대 종료 키와 같은 조합의 plugin Global 은 돌지 않는다(무대 종료 단계로 간다). 다른
/// 조합의 plugin Global 은 돌고, 같은 조합의 Surface 명령은 경로에 없다.
#[test]
fn a_stage_keeps_its_exit_key_from_a_plugin_global_command() {
    let (mut state, mut session) = scene(A);
    {
        let engine = session.borrow_mut();
        assert!(
            engine
                .runtime
                .settings
                .keybindings
                .set_field("fullscreen_stage_exit", "ctrl+f10")
        );
    }
    let mut mgr = manager();
    assert!(state.open_fullscreen_stage("blank"));
    assert!(!winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(10),
        CTRL
    ));
    assert!(names(&mut state).is_empty(), "무대 종료 키");
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(9),
        CTRL
    ));
    assert_eq!(names(&mut state), ["glob"], "무대가 쓰지 않는 키");
}

/// T-Esc-1: Esc 를 `Ignore`로 선언한 팝업이 포커스면 그 팝업은 Esc 를 받지 않고, bare Esc 는
/// `route_escape` 의 부모 경로(창 범위 단축키)로 올라가 plugin 의 Esc 명령이 돈다.
#[test]
fn an_ignoring_popup_lets_a_bare_escape_reach_the_plugin_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    state
        .popups
        .open_centered_focused(
            crate::adapters::ui::popup::kinds::explorer_conflict::EXPLORER_CONFLICT_POPUP_ID,
            PopupScope::Window,
        )
        .expect("충돌 질문이 열린다");
    state.normalize_focus(&session.read());
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        escape(),
        NONE
    ));
    assert_eq!(names(&mut state), ["esc"]);
}

/// T-Esc-1: 튜토리얼 말풍선이 키보드를 가지면 bare Esc 는 지금 게이트가 닫아 plugin 의 Esc 명령이 돌지 않는다.
/// bare Esc 의 게이트는 `route_escape` 결과다. 말풍선 노드는 Esc 수신자(`KeyReceiver::Tutorial`)라 닫힌다. 말풍선
/// 노드가 Esc 를 끝내지 않는 `key_route::start_node_ends_key` 로 판정하면 열려 갈리는 장면이다.
#[test]
fn a_tutorial_keeps_a_bare_escape_from_a_plugin_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    state.tutorial.request_start(0);
    state.tutorial.start_pending();
    assert!(state.tutorial.keyboard_focus);
    assert_eq!(
        state.focus_node(&session.read()),
        crate::state::focusing::focus_node::FocusNode::Tutorial
    );
    assert!(!winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        escape(),
        NONE
    ));
    assert!(names(&mut state).is_empty());
}

/// T-Esc-1 대조: 터미널 포커스에서 plugin Esc 명령은 돈다.
#[test]
fn a_terminal_focus_lets_a_plugin_escape_command_run() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut mgr,
        escape(),
        NONE
    ));
    assert_eq!(names(&mut state), ["esc"]);
}

/// T-FWD-1(plugin 쪽): 오버레이 없음, 모델 포커스 B. 포커스 노드가 아닌 plugin surface A 가 넘긴 명령은 처리하지 않는다.
#[test]
fn a_forwarded_surface_command_from_a_surface_that_is_not_the_focus_node_is_gated() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    let key = f_key(11);
    assert!(!forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        key,
        CTRL,
        A
    ));
    assert!(ran(&mut state).is_empty());
}

/// T-12b-18 대조: 모델 포커스도 A 면 같은 명령이 A 에서 돈다.
#[test]
fn a_forwarded_surface_command_runs_when_the_focus_is_the_receiving_surface() {
    let (mut state, mut session) = scene(A);
    let mut mgr = manager();
    assert!(forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(11),
        CTRL,
        A
    ));
    assert_eq!(ran(&mut state), [("surf_only".to_string(), Some(A))]);
}

/// 다른 곳(B)의 검색 띠가 포커스 노드면 A 가 넘긴 키의 명령은 처리하지 않는다(키 종류와 관계없다).
#[test]
fn a_search_bar_elsewhere_gates_a_forwarded_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_search(&mut state, &session, B);
    assert!(!forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(11),
        CTRL,
        A
    ));
    assert!(ran(&mut state).is_empty());
}

/// 모델 포커스 B 를 덮는 팝업이 포커스 노드면 A 가 넘긴 명령도 처리하지 않는다.
#[test]
fn a_cover_over_another_surface_gates_a_forwarded_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_palette(&mut state, &session, PopupScope::Surface(B));
    assert!(!forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(11),
        CTRL,
        A
    ));
    assert!(ran(&mut state).is_empty());
}

/// T-12b-18 대조: A 를 덮는 팝업은 A 가 넘긴 명령을 막는다.
#[test]
fn a_cover_over_the_receiving_surface_gates_a_forwarded_command() {
    let (mut state, mut session) = scene(B);
    let mut mgr = manager();
    open_palette(&mut state, &session, PopupScope::Window);
    assert!(!forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(11),
        CTRL,
        A
    ));
    assert!(ran(&mut state).is_empty());
}

/// native WebView 를 가진 plugin surface A 가 넘긴 Ctrl+F10 을 App plugin 단계에 넣는다. 모델 포커스는 `focus` 다.
fn webview_forwarded_f10(focus: u32, copy: Option<&str>) -> Vec<String> {
    let (mut state, mut session) = scene(focus);
    if let Some(combo) = copy {
        let engine = session.borrow_mut();
        assert!(engine.runtime.settings.keybindings.set_field("copy", combo));
    }
    let mut mgr = manager();
    forwarded_key(
        &mut state,
        &mut session,
        &mut mgr,
        f_key(10),
        ModifiersState::CONTROL,
        A,
    );
    names(&mut state)
}

/// Given 복사를 Ctrl+F10 에 묶었고 모델 포커스는 WebView 를 가진 A, When A 가 Ctrl+F10 을 넘기면,
/// Then 받은 A 의 WebView 편집이 plugin 명령보다 먼저라 명령은 실행하지 않는다.
#[test]
fn a_forwarded_edit_key_yields_to_the_receiving_webview() {
    assert_eq!(
        webview_forwarded_f10(A, Some("ctrl+f10")),
        Vec::<String>::new()
    );
}

/// Given 같은 장면에서 Ctrl+F10 이 편집 바인딩이 아니다, When A 가 넘기면, Then plugin 명령이 실행된다.
#[test]
fn a_forwarded_plain_key_from_a_webview_runs_the_plugin_command() {
    assert_eq!(webview_forwarded_f10(A, None), ["glob_only"]);
}

#[test]
fn explorer_draft_claims_rename_and_trash_only_on_its_pending_surface() {
    use crate::adapters::ui::input::key_level::{BindingSite, KeyLevel};
    use crate::adapters::ui::input::key_route::KeyReceiver;
    for (kind, eligible) in [("explorer", true), ("terminal", false)] {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let manager = manager();
        let kb = &mut session.borrow_mut().runtime.settings.keybindings;
        kb.clear_field("rename_tab");
        assert!(kb.set_field("explorer_rename", "f2"));
        assert!(kb.set_field("explorer_trash", "delete"));
        let _waiting =
            crate::state::tests::select_pending_draft_of_kind(&mut state, &session.read(), kind);
        for (key, code) in [
            (NamedKey::F2, KeyCode::F2),
            (NamedKey::Delete, KeyCode::Delete),
        ] {
            let (settled, _) = settle_winit_key(
                &mut state,
                &mut session,
                &manager,
                (Key::Named(key), code),
                NONE,
            );
            assert_eq!(
                settled
                    .bindings
                    .sites
                    .contains(&BindingSite::Level(KeyLevel::Surface)),
                eligible,
                "{kind} {key:?}"
            );
            assert_eq!(
                settled.bindings.target.draft,
                Some(state.attach_pending.entries[0].id)
            );
            assert_eq!(
                settled.bindings.fallback.map(|r| (r.receiver, r.port)),
                Some((KeyReceiver::Drop, crate::input::tree::InputPort::None))
            );
        }
    }
}

#[test]
fn plugin_popup_shortcut_uses_its_own_surface_when_another_tab_is_selected() {
    use crate::adapters::ui::input::key_level::BindingSite;
    use crate::adapters::ui::popup::{PopupEscape, PopupKeyboard, key_input::focus::PopupNode};
    use tasty_plugin_manifest::{PopupContribute, PopupRendering, PopupScopeDecl};
    let (mut state, mut session) = scene(B);
    let mut manager = manager();
    let id = 71;

    manager.insert_popup_instance_for_test(
        id,
        tasty_host_plugin::PopupInstance {
            plugin_id: PLUGIN.into(),
            popup_id: "viewer".into(),
            z_seq: 0,
            contribute: PopupContribute {
                id: "viewer".into(),
                size_hint: None,
                anchor: crate::plugin::manifest::PopupAnchor::ScreenCenter,
                scope: PopupScopeDecl::Surface,
                dismiss_on_outside_click: false,
                rendering: PopupRendering::EguiMesh,
                layout: Default::default(),
            },
        },
    );
    state
        .popups
        .mount_plugin_for_test(id, PopupScope::Surface(A));
    state.popups.note_plugin_placement(id);
    state
        .popups
        .set_plugin_keys(id, (PopupKeyboard::Keys, PopupEscape::Close));
    state.popups.set_focus(Some(PopupNode::Plugin(id)));
    let step = settle_winit_key(&mut state, &mut session, &manager, f_key(11), CTRL);
    assert_eq!(step.0.bindings.sites, [BindingSite::Popup(id)]);
    assert!(run_plugin_step(
        &mut state,
        &mut session,
        &mut manager,
        step
    ));
    assert_eq!(ran(&mut state), [("surf_only".to_owned(), Some(A))]);
}

#[test]
fn a_mirror_leaf_uses_its_registered_plugin_even_when_another_leaf_has_the_same_id() {
    let (mut state, mut session) = scene(B);
    let mut mirror =
        tasty_model::Workspace::new_with_terminal_marker(512, "mirror".into(), 512, 512, B);
    mirror.mirror = true;
    let tab = &mut mirror.pane_layout_mut().find_pane_mut(512).unwrap().tabs[0];
    tab.layout_mut()
        .find_surface_leaf_mut(B)
        .unwrap()
        .replace_object(Box::new(
            crate::plugin_bridge::remote_surface::RemoteSurface::new(
                B,
                "demo",
                PLUGIN.into(),
                "mirror plugin".into(),
            ),
        ));
    session.core_state.push_mirror_workspace(mirror);
    let mut manager = manager();
    assert!(!winit_key(
        &mut state,
        &mut session,
        &mut manager,
        f_key(11),
        CTRL
    ));
    state.set_active_workspace_index(&session.core_state, 1);
    assert!(winit_key(
        &mut state,
        &mut session,
        &mut manager,
        f_key(11),
        CTRL
    ));
    assert_eq!(ran(&mut state), [("surf_only".to_owned(), Some(B))]);
}

#[test]
fn a_global_command_without_its_required_surface_returns_the_press_to_the_text_popup() {
    use crate::adapters::ui::input::key_level::{BindingSite, KeyLevel};
    use crate::adapters::ui::input::key_route::KeyReceiver;
    let (mut state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![]));
    let mut manager = manager();
    state
        .tool_registry
        .set_surface_popups([format!("{PLUGIN}/glob_only")].into_iter().collect());
    open_palette(&mut state, &session, PopupScope::Window);
    let iid = state.popups.host_key_owner().unwrap().instance;
    let step = settle_winit_key(&mut state, &mut session, &manager, f_key(10), CTRL);
    assert_eq!(
        step.0.bindings.sites,
        [BindingSite::Level(KeyLevel::Engine)]
    );
    assert_eq!(
        step.0.bindings.fallback.map(|r| (r.receiver, r.port)),
        Some((
            KeyReceiver::Popup(iid),
            crate::input::tree::InputPort::Popup(
                crate::adapters::ui::popup::key_input::focus::PopupNode::Host(iid)
            )
        ))
    );
    assert!(!run_plugin_step(
        &mut state,
        &mut session,
        &mut manager,
        step
    ));
    assert!(ran(&mut state).is_empty());
}
