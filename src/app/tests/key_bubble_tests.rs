//! 앱 수준 키 버블 시험(전파 계획 §5.2 E2-1·E2-2·E2-10의 앱 입구 장면). 실제 X11 키를 보이는 native 창에 넣어
//! `App` 의 창 입구부터 제품 경로 그대로 지나게 하고(`rig`), 키 사건마다 그 사건이 낸 효과를 처리기 호출 기록으로 읽는다
//! (`rig::KeyTrace`). 경로 구현이 바뀌어도(노드 처리기·버블 디스패처) 시험 본문은 입구와 관측만 쓰므로 그대로 전후를
//! 비교한다.
//!
//! 장면의 창: pane 10 에 터미널 S(101)와 plugin surface P(102), pane 20 에 터미널 T(201). 분할의 다른 가지라 T 의 키
//! 경로에는 S·P 와 그 팝업이 없다.
//!
//! 실행: 시험마다 winit 이벤트 루프를 하나 만들므로 프로세스 하나에 하나씩, 격리 E2E 디스플레이(xvfb)에서
//! `--ignored --exact <이름> --test-threads=1` 로 돈다(같은 조건의 `popup_boundary_tests::active` 와 같다).

#[path = "key_bubble_tests/clipboard_keys.rs"]
mod clipboard_keys;
#[path = "key_bubble_tests/deferred_menu_keys.rs"]
mod deferred_menu_keys;
#[path = "key_bubble_tests/deferred_pointer.rs"]
mod deferred_pointer;
#[path = "key_bubble_tests/rig.rs"]
mod rig;
#[path = "key_bubble_tests/xkeys.rs"]
mod xkeys;

use std::sync::Arc;

use winit::keyboard::KeyCode;

use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::kinds::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::plugin::PluginManager;
use crate::state::MainViewState;
use crate::state::focusing::focus_node::FocusNode;
use rig::{Rig, Step};
use tasty_host_plugin::manager::CallerStub;

const PLUGIN: &str = "com.example.key-bubble";
/// pane 10 첫 탭의 터미널. T 와 다른 가지다.
const S: u32 = 101;
/// pane 10 둘째 탭의 plugin surface.
const P: u32 = 102;
/// pane 20 의 터미널. 시험 시작 때의 포커스다.
const T: u32 = 201;

/// 명령과 조합. 기본 프리셋의 host 바인딩과 겹치지 않는 조합이다(`plugin_glue::shortcut_state_tests` 와 같은 조합).
/// `surf` 와 `glob` 는 같은 조합을 surface·global 두 level 에 둔다. `opener` 만 선언된 팝업(`viewer`)을 연다. 나머지의
/// 팝업은 선언하지 않아 열기 요청이 창 대기열(`pending_popup_opens`)에 남는다(포커스를 주지 않는 요청이라 같은 사건
/// 안에서 처리되지 않는다). 그래서 어느 명령이 돌았는지를 그 대기열로 읽는다.
const COMMANDS: [(&str, &str, &str, &str); 4] = [
    ("surf", "surface", "ctrl+f9", "surf"),
    ("glob", "global", "ctrl+f9", "glob"),
    ("glob_only", "global", "ctrl+f10", "glob_only"),
    ("opener", "global", "ctrl+f11", "viewer"),
];

fn fixture(
    focus: u32,
) -> (
    MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
) {
    use tasty_core::DomainEvent as E;
    crate::i18n::init("en");
    let mut events = crate::state::tests::two_pane_events();
    events.retain(|e| !matches!(e, E::TabCreated { .. }));
    for (id, pane, index, kind) in [
        (S, 10, 0, "terminal"),
        (P, 10, 1, "demo"),
        (T, 20, 0, "terminal"),
    ] {
        events.push(E::TabCreated {
            id,
            pane,
            index,
            name: kind.into(),
            surface: tasty_core::SurfaceSpec {
                id,
                kind: kind.into(),
                data: None,
            },
        });
    }
    let (mut state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    session.install_surface_object(
        P,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            P,
            "demo",
            PLUGIN.into(),
            "demo".into(),
        )),
    );
    select(&mut state, &session.read(), focus);
    (state, session)
}

/// `sid` 가 있는 pane 을 고르고 그 탭으로 간다. 포커스를 다시 정규화한다.
fn select(
    state: &mut MainViewState,
    read: &crate::runtime::engine::engine_read::EngineRead<'_>,
    sid: u32,
) {
    let (pane, tab) = match sid {
        S => (10, 0),
        P => (10, 1),
        T => (20, 0),
        _ => unreachable!(),
    };
    state.navigation.select_pane(
        &read.core.workspaces(),
        read.core.workspace_at(0).unwrap(),
        pane,
    );
    state.goto_tab_in_pane(read.core, tab);
    state.normalize_focus(read);
    assert_eq!(state.focused_surface_id(read), Some(sid));
}

fn manager() -> (PluginManager, CallerStub) {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let mut toml = format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Key bubble\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    );
    for (id, scope, combo, popup) in COMMANDS {
        toml.push_str(&format!(
            "[[contributes.commands]]\nid = \"{id}\"\ntitle_i18n_key = \"{id}.title\"\n\
             default_keybinding = \"{combo}\"\nscope = \"{scope}\"\n\
             action = {{ kind = \"open_popup\", popup_id = \"{PLUGIN}/{popup}\" }}\n"
        ));
    }
    let manifest: tasty_plugin_manifest::Manifest = toml::from_str(&toml).expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/key-bubble"),
        manifest: manifest.clone(),
    }]);
    mgr.command_registry.register_plugin(&manifest);
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    for (name, scope) in [("viewer", "window"), ("side", "surface")] {
        let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
            serde_json::json!({"scope_kind": scope, "size": {"width": 200, "height": 100},
                               "keyboard": "text"}),
        )
        .expect("spec")
        .to_decl();
        mgr.declare_popup(PLUGIN, name, decl).expect("declare");
    }
    (mgr, stub)
}

fn open_rig(focus: u32) -> Rig {
    open_rig_with(focus, |_| {})
}

/// `bind` 로 engine 설정의 host 바인딩을 바꾼 창.
fn open_rig_with(focus: u32, bind: impl FnOnce(&mut crate::settings::KeybindingSettings)) -> Rig {
    let (state, mut session) = fixture(focus);
    bind(&mut session.borrow_mut().runtime.settings.keybindings);
    let (mgr, stub) = manager();
    Rig::open(state, session, mgr, stub)
}

/// 이 사건 묶음에서 돈 plugin 명령(창 열기 대기열에 남은 요청의 팝업 이름).
fn ran(rig: &mut Rig) -> Vec<String> {
    std::mem::take(&mut rig.state().pending_popup_opens)
        .into_iter()
        .map(|open| {
            open.popup_id
                .strip_prefix(&format!("{PLUGIN}/"))
                .unwrap_or(&open.popup_id)
                .to_string()
        })
        .collect()
}

fn no_surface(steps: &[Step]) -> bool {
    steps.iter().all(|s| s.surface().is_none())
}

const CTRL: &str = "Control_L";

/// E2-1(터미널 노드): 터미널이 쓰는 글자는 그 surface 끝 목적지에서 끝나 창 바인딩에 가지 않고, 터미널이 쓰지 않는 창
/// level 바인딩(Ctrl+Shift+B, 사이드바 숨기기)은 창에서 처리되어 터미널 끝 목적지에 가지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_1_a_terminal_ends_its_letter_and_passes_a_window_binding_up() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);
    assert_eq!(rig.focus(), FocusNode::Surface(Some(T)));
    let visible = rig.state().sidebar_visible[0];

    let letter = rig.chord(&["a"]);
    assert_eq!(
        letter.press(KeyCode::KeyA),
        [Step::SurfaceInput(T), Step::Typing(T)]
    );
    assert_eq!(rig.state().sidebar_visible[0], visible);

    let binding = rig.chord(&[CTRL, "Shift_L", "b"]);
    assert!(no_surface(binding.press(KeyCode::KeyB)), "{:?}", binding.0);
    assert_eq!(rig.state().sidebar_visible[0], !visible);
    assert!(ran(&mut rig).is_empty());
}

/// E2-1(plugin surface 노드와 그 조상): 같은 조합이 surface level 과 global level 에 묶였으면 surface 가 처리하고 global
/// 은 돌지 않는다. surface 에 없는 조합은 global 까지 오른다. 포커스가 다른 가지의 터미널 T 면 P 의 surface 명령은
/// 경로에 없어 global 이 돈다. 처리한 명령 키는 어느 surface 끝 목적지에도 가지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_1_a_surface_command_stops_its_combo_and_an_unbound_combo_reaches_the_global_command() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(P);
    assert_eq!(rig.focus(), FocusNode::Surface(Some(P)));

    let same = rig.chord(&[CTRL, "F9"]);
    assert_eq!(ran(&mut rig), ["surf"]);
    assert!(no_surface(same.press(KeyCode::F9)), "{:?}", same.0);

    let up = rig.chord(&[CTRL, "F10"]);
    assert_eq!(ran(&mut rig), ["glob_only"]);
    assert!(no_surface(up.press(KeyCode::F10)), "{:?}", up.0);

    rig.with_state(|state, read| select(state, read, T));
    let other = rig.chord(&[CTRL, "F9"]);
    assert_eq!(ran(&mut rig), ["glob"]);
    assert!(no_surface(other.press(KeyCode::F9)), "{:?}", other.0);
}

fn mount_side(rig: &mut Rig) -> u64 {
    let mgr = rig.app.plugin_manager.as_mut().unwrap();
    let id = mgr
        .open_popup_instance(PLUGIN, "side", serde_json::Value::Null)
        .unwrap();
    let state = &mut rig
        .app
        .view
        .views
        .get_mut(&rig.window)
        .and_then(|view| view.as_main_mut())
        .unwrap()
        .state;
    crate::plugin_bridge::popup_scope::mount_opened_popup(state, mgr, id, Some(S));
    id
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_hidden_surface_popup_neither_draws_nor_takes_its_replacement_tabs_keys() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let popup = mount_side(&mut rig);
    let drawn = |rig: &mut Rig| {
        rig.state()
            .plugin_mesh_popup_regions
            .iter()
            .any(|(id, _)| *id == popup)
    };
    rig.frame();
    assert!(drawn(&mut rig));
    focus_popup(&mut rig, PopupNode::Plugin(popup));
    for chord in [&["Tab"][..], &["Shift_L", "Tab"]] {
        assert!(rig.chord(chord).surfaces_reached().is_empty());
        assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(popup)));
    }
    rig.popup_keys(popup);
    rig.with_state(|state, read| select(state, read, P));
    rig.frame();
    assert!(!drawn(&mut rig));
    assert_eq!(rig.focus(), FocusNode::Surface(Some(P)));
    rig.chord(&["x"]);
    rig.frame();
    assert!(rig.popup_keys(popup).is_empty());
    rig.with_state(|state, read| select(state, read, S));
    rig.frame();
    assert!(drawn(&mut rig));
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn restoring_a_parked_window_remounts_the_same_live_popup() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let popup = mount_side(&mut rig);
    rig.frame();
    assert!(rig.popup_was_drawn(popup));
    let key = rig
        .app
        .plugin_manager
        .as_ref()
        .unwrap()
        .popup_node_key(popup)
        .unwrap();
    rig.park_and_restore();
    rig.frame();
    let mgr = rig.app.plugin_manager.as_ref().unwrap();
    assert_eq!(mgr.popup_node_key(popup), Some(key));
    assert_eq!(mgr.find_open_popup_instance(PLUGIN, "side"), Some(popup));
    assert!(
        rig.state()
            .plugin_mesh_popup_regions
            .iter()
            .any(|(id, _)| *id == popup)
    );
    focus_popup(&mut rig, PopupNode::Plugin(popup));
    rig.chord(&["x"]);
    rig.frame();
    assert_eq!(
        rig.popup_keys(popup)
            .iter()
            .filter(|(k, pressed)| k == "X" && *pressed)
            .count(),
        1
    );
}

/// E2-2: 포커스가 T 인 동안 T 에서 시작한 키(글자, 창 바인딩)는 다른 가지 surface S 의 끝 목적지와 S 에 붙은 plugin
/// 팝업에 닿지 않는다(그 팝업이 그려져 wire 를 받는 상태에서 키 0건). 대조: 같은 팝업이 포커스면 같은 글자가 그 팝업에
/// 가고, 처리한 그 글자는 조상 S·T 의 끝 목적지에 가지 않는다(E2-1 팝업 노드).
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_2_keys_from_one_branch_never_reach_the_popup_of_another_branch() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);
    let side = mount_side(&mut rig);
    assert_eq!(rig.focus(), FocusNode::Surface(Some(T)));
    rig.take_trace();
    rig.frame();
    assert!(rig.popup_was_drawn(side), "the popup on S is drawn");

    let letter = rig.chord(&["x"]);
    let binding = rig.chord(&[CTRL, "Shift_L", "b"]);
    assert_eq!(
        letter.press(KeyCode::KeyX),
        [Step::SurfaceInput(T), Step::Typing(T)]
    );
    assert!(no_surface(binding.press(KeyCode::KeyB)));
    for chord in [&letter, &binding] {
        assert!(
            chord.surfaces_reached().iter().all(|s| *s == T),
            "{:?}",
            chord.0
        );
    }
    rig.take_trace();
    rig.frame();
    assert_eq!(rig.popup_keys(side), []);

    // 대조: S 의 팝업이 포커스면 같은 글자가 그 팝업에 간다.
    rig.with_state(|state, read| {
        state.popups.set_focus(Some(PopupNode::Plugin(side)));
        state.normalize_focus(read);
    });
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(side)));
    let handled = rig.chord(&["x"]);
    assert!(handled.surfaces_reached().is_empty(), "{:?}", handled.0);
    rig.take_trace();
    // 고른 팝업이 바뀐 뒤 첫 패스는 빈 패스이고 키는 그다음 패스에 실린다(`cut_key_frame` 의 `NodeChange::Focus`).
    let mut seen = Vec::new();
    for _ in 0..2 {
        rig.frame();
        seen.extend(rig.popup_keys(side));
        rig.take_trace();
    }
    assert!(seen.contains(&("X".to_string(), true)), "{seen:?}");
}

/// E2-10 C1·덮개: 팔레트를 여는 host 단축키는 같은 사건 끝에서 팔레트를 열고 포커스를 준다(다음 그리기 전). 그 키는
/// 터미널에 가지 않는다. 다음 키는 팔레트에서 시작해 터미널에 가지 않고, 팔레트가 덮은 창 level 의 바인딩(Ctrl+Shift+B)도
/// 돌지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_10_a_shortcut_that_opens_the_palette_settles_it_within_the_event() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);
    let visible = rig.state().sidebar_visible[0];

    let open = rig.chord(&[CTRL, "Shift_L", "p"]);
    assert!(no_surface(open.press(KeyCode::KeyP)), "{:?}", open.0);
    assert!(rig.state().popups.is_open(COMMAND_PALETTE_POPUP_ID));
    assert!(
        matches!(rig.focus(), FocusNode::Popup(PopupNode::Host(_))),
        "{:?}",
        rig.focus()
    );

    let next = rig.chord(&["a"]);
    assert!(next.surfaces_reached().is_empty(), "{:?}", next.0);
    let covered = rig.chord(&[CTRL, "Shift_L", "b"]);
    assert!(covered.surfaces_reached().is_empty(), "{:?}", covered.0);
    assert_eq!(rig.state().sidebar_visible[0], visible);
}

/// E2-10 C2: App 단계 plugin 명령이 연 plugin 팝업은 같은 사건 끝에서 열리고 포커스를 받는다. 연 키는 view 단계(터미널)로
/// 가지 않고 새 팝업에도 다시 들어가지 않는다(새 팝업이 그 키 누름을 받지 않는다). 다음 키도 surface 로 가지 않고 포커스는
/// 새 팝업에 남는다. 창 범위 plugin 팝업이 그 키를 wire 로 받는지는 이 rig 에서 재지 못했다(그리기 패스에서 이 인스턴스로
/// 가는 wire 요청이 0건). wire 전달은 surface 범위 팝업 장면(E2-2 대조)이 잰다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_10_a_plugin_command_opens_its_popup_without_reentering_the_key() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);

    let open = rig.chord(&[CTRL, "F11"]);
    assert!(no_surface(open.press(KeyCode::F11)), "{:?}", open.0);
    let viewer = rig
        .app
        .plugin_manager
        .as_ref()
        .unwrap()
        .find_open_popup_instance(PLUGIN, "viewer")
        .expect("the command opened its popup within the event");
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(viewer)));
    assert!(ran(&mut rig).is_empty(), "the open request was consumed");
    rig.take_trace();
    rig.frame();
    let first = rig.popup_keys(viewer);
    assert!(
        !first.iter().any(|(key, pressed)| key == "F11" && *pressed),
        "{first:?}"
    );

    let next = rig.chord(&["a"]);
    assert!(next.surfaces_reached().is_empty(), "{:?}", next.0);
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(viewer)));
}

/// E2-10 C3(U2b 인계): 팔레트에서 bare Esc 는 사건 때 수신자를 정하고 넘김을 기록할 뿐 사건 안에서 닫지 않는다. 키는
/// surface 로 가지 않는다. 닫기는 그리기 패스의 중앙 단계 몫인데, 이 rig 에서는 그리기를 3번 돌려도 넘긴 Esc 가
/// 소비되지 않아 그 몫은 재지 못했다(U2b 인계). 이 시험은 사건 때 몫을 고정해 U2b 가 Esc 를 일반 버블로 옮길 때의 기준이다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn e2_10_a_bare_escape_on_the_palette_is_handed_on_and_not_closed_within_the_event() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);
    rig.chord(&[CTRL, "Shift_L", "p"]);
    rig.take_trace();
    rig.frame();
    // The palette and the OS input context may open in separate passes. Observe Escape
    // after earlier input settles, before allowing another draw to consume the handoff.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let gpu = &rig.app.view.views.get(&rig.window).unwrap().base().gpu;
        if !gpu.egui_input_pending() && !gpu.edit_keys_busy() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "palette input did not settle"
        );
        rig.take_trace();
        rig.frame();
    }

    assert!(rig.state().popups.is_open(COMMAND_PALETTE_POPUP_ID));

    let escape = rig.chord(&["Escape"]);
    assert!(escape.surfaces_reached().is_empty(), "{:?}", escape.0);
    assert!(
        rig.state().popups.is_open(COMMAND_PALETTE_POPUP_ID),
        "the event alone does not close"
    );
    let main = rig
        .app
        .view
        .views
        .get(&rig.window)
        .unwrap()
        .as_main()
        .unwrap();
    assert!(
        main.state.popups.has_undrawn_handed_escape(),
        "Esc trace {:?}, IME {:?}, modifiers {:?}, pending {}, held {}, focus {:?}",
        escape.0,
        rig.ime_events(),
        main.base.state.modifiers,
        main.base.gpu.egui_input_pending(),
        main.base.gpu.edit_keys_busy(),
        main.state.popups.focus()
    );
}

/// 같은 조합의 level 우선순위(1): T 의 surface level host 복사는 선택이 없어 동작하지 않고 넘긴다. 같은 조합의 창 level
/// host 바인딩(사이드바 숨기기)이 처리하고, 더 위 level 의 전역 plugin 명령(`glob`)은 돌지 않는다. 키는 T 끝 목적지에도
/// 가지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_refused_surface_copy_passes_its_combo_to_the_window_binding_and_stops_before_the_global_command()
 {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig_with(T, |kb| {
        kb.copy = vec!["ctrl+f9".into()];
        kb.toggle_left_sidebar = vec!["ctrl+f9".into()];
    });
    assert_eq!(rig.focus(), FocusNode::Surface(Some(T)));
    let visible = rig.state().sidebar_visible[0];

    let chord = rig.chord(&[CTRL, "F9"]);
    assert!(no_surface(chord.press(KeyCode::F9)), "{:?}", chord.0);
    assert_eq!(rig.state().sidebar_visible[0], !visible);
    assert!(ran(&mut rig).is_empty(), "the global command does not run");
}

/// 같은 조합의 level 우선순위(2): plugin surface P 에서 같은 surface level 에 실행 가능한 plugin 명령(`surf`)과 host
/// 바인딩(surface 세로 분할)이 함께 있으면 plugin 명령만 돈다. 전역 plugin 명령(`glob`)도 돌지 않는다. 대조: 같은 설정에서
/// 터미널 T 는 그 surface 의 plugin 명령이 없어 host 분할이 돌고 전역 명령은 돌지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_surface_plugin_command_takes_its_combo_before_a_host_binding_of_the_same_level() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig_with(P, |kb| {
        kb.split_surface_vertical = vec!["ctrl+f9".into()];
    });
    assert_eq!(rig.focus(), FocusNode::Surface(Some(P)));
    let split = Step::User("split_surface_vertical");

    let plugin = rig.chord(&[CTRL, "F9"]);
    assert_eq!(ran(&mut rig), ["surf"]);
    assert!(
        !plugin.press(KeyCode::F9).contains(&split),
        "{:?}",
        plugin.0
    );
    assert!(no_surface(plugin.press(KeyCode::F9)), "{:?}", plugin.0);

    rig.with_state(|state, read| select(state, read, T));
    let host = rig.chord(&[CTRL, "F9"]);
    assert!(ran(&mut rig).is_empty());
    assert!(host.press(KeyCode::F9).contains(&split), "{:?}", host.0);
}

/// 초안 선택 중 F2·Delete 를 실제 입구로 넣고 그 초안에 걸린 명령 수를 센다. 키가 T(초안의 기준 surface)의 끝 목적지에
/// 가지 않았는지도 본다. 돌려준 값은 (걸린 명령 수, 키마다 지난 surface).
fn held_on_draft(kind: &str) -> (usize, Vec<Vec<u32>>) {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(T);
    let (_draft, id) = rig.with_state(|state, read| {
        let draft = crate::state::tests::select_pending_draft_of_kind(state, read, kind);
        match state.command_surface_target(read) {
            Some(crate::state::attach_pending::deferred::CommandSurfaceTarget::Pending(id)) => {
                (draft, id)
            }
            other => panic!("expected the {kind} draft as the command target, got {other:?}"),
        }
    });
    rig.take_trace();
    rig.frame();
    let reached = ["F2", "Delete"]
        .map(|key| rig.chord(&[key]).surfaces_reached())
        .to_vec();
    let held = rig.with_state(|state, _| state.attach_pending.deferred.waiting_for(id));
    (held, reached)
}

/// 307 감사 A1 의 실제 입구 장면: 탐색기 새 탭 초안을 고른 채 F2(`explorer_rename`)·Delete(`explorer_trash`)를 한 번씩
/// 누르면 둘 다 초안에 걸린다(`held_for_draft`). 키는 기준 surface T 로 가지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn explorer_keys_on_an_explorer_draft_are_held_for_the_draft_and_not_typed() {
    let (held, reached) = held_on_draft("explorer");
    assert_eq!(reached, [Vec::<u32>::new(), Vec::new()]);
    assert_eq!(held, 2);
}

/// 위 장면의 대조: 터미널 초안에는 탐색기 키가 걸리지 않는다. 키는 여기서도 T 로 가지 않는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn explorer_keys_on_a_terminal_draft_are_not_held() {
    let (held, reached) = held_on_draft("terminal");
    assert_eq!(reached, [Vec::<u32>::new(), Vec::new()]);
    assert_eq!(held, 0);
}

/// A popup without the edit-outcome capability declines the copy. Resume its original
/// branch once, including the global plugin command captured before the edit request.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn declined_popup_copy_runs_its_ancestor_binding_once() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig_with(T, |kb| kb.copy = vec!["ctrl+f10".into()]);
    rig.chord(&[CTRL, "F11"]);
    assert!(matches!(
        rig.focus(),
        FocusNode::Popup(PopupNode::Plugin(_))
    ));
    rig.take_trace();
    let chord = rig.chord(&[CTRL, "F10"]);
    assert_eq!(ran(&mut rig), ["glob_only"]);
    assert!(chord.surfaces_reached().is_empty());
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn plugin_popup_receives_native_text_edits_once_without_sending_them_to_a_terminal() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let side = mount_side(&mut rig);
    rig.with_state(|state, read| {
        state.popups.set_focus(Some(PopupNode::Plugin(side)));
        state.normalize_focus(read);
    });
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(side)));
    rig.take_trace();
    rig.frame();
    rig.popup_keys(side);
    for (key, name) in [("a", "A"), ("z", "Z"), ("y", "Y")] {
        let chord = rig.chord(&[CTRL, key]);
        assert!(chord.surfaces_reached().is_empty(), "{:?}", chord.0);
        assert!(ran(&mut rig).is_empty());
        let mut seen = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !seen.contains(&(name.to_owned(), false)) && std::time::Instant::now() < deadline {
            rig.take_trace();
            rig.frame();
            seen.extend(rig.popup_keys(side));
        }
        assert_eq!(
            seen.iter()
                .filter(|(k, _)| k == name)
                .map(|(_, pressed)| *pressed)
                .collect::<Vec<_>>(),
            [true, false],
            "{seen:?}"
        );
    }
}

fn open_search_field(rig: &mut Rig) -> crate::adapters::ui::popup::PopupInstanceId {
    use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
    use crate::adapters::ui::popup::{PopupPayload, PopupScope};
    rig.state()
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(SEARCH_BAR_POPUP_ID, PopupScope::Surface(S))
                .at_top()
                .focused()
                .with_payload(PopupPayload::Search { surface_id: S }),
            true,
        )
        .unwrap()
}

fn focus_popup(rig: &mut Rig, node: PopupNode) {
    rig.with_state(|state, read| {
        state.popups.set_focus(Some(node));
        state.normalize_focus(read);
    });
    assert_eq!(rig.focus(), FocusNode::Popup(node));
}

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn ime_commit_stays_with_the_popup_where_preedit_started() {
    use crate::adapters::ui::chrome::search_bar::SEARCH_BAR_POPUP_ID;
    use winit::event::{Ime, WindowEvent};
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let plugin = mount_side(&mut rig);
    let host = open_search_field(&mut rig);
    let draw = |rig: &mut Rig| {
        for _ in 0..5 {
            assert!(!rig.take_trace().iter().any(|s| s.surface().is_some()));
            rig.frame();
        }
    };
    let send = |rig: &mut Rig, ime| {
        rig.app
            .route_window_input(rig.window, WindowEvent::Ime(ime))
    };
    draw(&mut rig);
    focus_popup(&mut rig, PopupNode::Host(host));
    draw(&mut rig);
    send(&mut rig, Ime::Preedit("ㅁ".into(), Some((3, 3))));
    send(&mut rig, Ime::Commit("말".into()));
    send(&mut rig, Ime::Preedit("ㅎ".into(), Some((3, 3))));
    draw(&mut rig);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while rig.state().search.query != "말ㅎ" {
        draw(&mut rig);
        assert!(
            std::time::Instant::now() < deadline,
            "expected both syllables, got {:?}",
            rig.state().search.query
        );
    }
    focus_popup(&mut rig, PopupNode::Plugin(plugin));
    draw(&mut rig);
    send(&mut rig, Ime::Preedit("하".into(), Some((3, 3))));
    draw(&mut rig);
    assert_eq!(rig.state().search.query, "말하");
    send(&mut rig, Ime::Preedit(String::new(), None));
    send(&mut rig, Ime::Commit("한".into()));
    draw(&mut rig);
    assert_eq!(rig.state().search.query, "말한");
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(plugin)));

    send(&mut rig, Ime::Preedit("ㄱ".into(), Some((3, 3))));
    draw(&mut rig);
    focus_popup(&mut rig, PopupNode::Host(host));
    draw(&mut rig);
    send(&mut rig, Ime::Commit("글".into()));
    draw(&mut rig);
    let commits: Vec<_> = rig
        .popup_events(plugin)
        .into_iter()
        .filter(|e| e["event"]["ime"] == "commit")
        .map(|e| e["event"]["text"].clone())
        .collect();
    assert_eq!(commits, ["글"]);
    assert_eq!(rig.state().search.query, "말한");
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Host(host)));

    focus_popup(&mut rig, PopupNode::Plugin(plugin));
    rig.key_edge("x", true);
    draw(&mut rig);
    assert_eq!(rig.popup_keys(plugin), [("X".into(), true)]);
    focus_popup(&mut rig, PopupNode::Host(host));
    rig.key_edge("x", false);
    draw(&mut rig);
    assert_eq!(rig.popup_keys(plugin), [("X".into(), false)]);
    assert_eq!(rig.state().search.query, "말한");

    send(&mut rig, Ime::Preedit("ㄴ".into(), Some((3, 3))));
    draw(&mut rig);
    rig.state().popups.close(SEARCH_BAR_POPUP_ID);
    focus_popup(&mut rig, PopupNode::Plugin(plugin));
    send(&mut rig, Ime::Commit("늦".into()));
    draw(&mut rig);
    assert!(
        !rig.popup_events(plugin)
            .iter()
            .any(|event| event["event"]["text"] == "늦")
    );

    send(&mut rig, Ime::Preedit("ㅂ".into(), Some((3, 3))));
    send(&mut rig, Ime::Commit("밤".into()));
    draw(&mut rig);
    let phases: Vec<_> = rig
        .popup_events(plugin)
        .into_iter()
        .filter(|e| e["t"] == "ime")
        .map(|e| e["event"]["ime"].clone())
        .collect();
    assert_eq!(phases, ["enabled", "preedit", "commit", "disabled"]);
}

#[test]
#[ignore = "requires a private X11 display with the IBus Hangul engine"]
fn ibus_hangul_continues_in_the_plugin_after_focus_moves_to_search() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let plugin = mount_side(&mut rig);
    let host = open_search_field(&mut rig);
    let wait_ime = |rig: &mut Rig, phase: &str, text: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            rig.take_trace();
            rig.frame();
            if rig
                .popup_events(plugin)
                .iter()
                .any(|event| event["event"]["ime"] == phase && event["event"]["text"] == text)
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "missing {phase} {text}, OS IME events {:?}",
                rig.ime_events()
            );
        }
    };
    focus_popup(&mut rig, PopupNode::Plugin(plugin));
    rig.take_trace();
    rig.frame();
    rig.focus_native();
    let ready = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !matches!(rig.ime_events().last(), Some(winit::event::Ime::Enabled)) {
        rig.take_trace();
        rig.frame();
        assert!(
            std::time::Instant::now() < ready,
            "IME did not enable: {:?}",
            rig.ime_events()
        );
    }
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Plugin(plugin)));
    // XIM enables the window before the asynchronous remote input context is ready.
    // Retry only after the plugin actually received the preceding key as literal ASCII.
    let ready = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut observed = Vec::new();
    rig.type_into_ime("r");
    loop {
        rig.take_trace();
        rig.frame();
        let events = rig.popup_events(plugin);
        if events
            .iter()
            .any(|e| e["event"]["ime"] == "preedit" && e["event"]["text"] == "ㄱ")
        {
            break;
        }
        if events.iter().any(|e| e["t"] == "text" && e["text"] == "r") {
            tasty_utils::time::sleep(std::time::Duration::from_millis(100));
            rig.type_into_ime("r");
        }
        observed.extend(events);
        assert!(
            std::time::Instant::now() < ready,
            "no native preedit: OS {:?}, wire {:?}",
            rig.ime_events(),
            observed
        );
    }
    focus_popup(&mut rig, PopupNode::Host(host));
    rig.take_trace();
    rig.frame();
    rig.type_into_ime("k");
    wait_ime(&mut rig, "preedit", "가");
    rig.type_into_ime("space");
    wait_ime(&mut rig, "commit", "가");
    assert!(!rig.state().search.query.contains('가'));
    assert_eq!(rig.focus(), FocusNode::Popup(PopupNode::Host(host)));
}

/// 실제 창의 같은 바인딩을 네이티브 누름과 WebView 전달 경로에 넣는다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn forwarded_candidates_match_the_window_command_order() {
    use crate::host_api::webview::keys::ReceivedBinding;
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(P);
    for (focus, expected) in [(P, "surf"), (T, "glob")] {
        rig.with_state(|state, read| select(state, read, focus));
        let _trace = rig.chord(&[CTRL, "F9"]);
        assert_eq!(ran(&mut rig), [expected]);
        let app = &mut rig.app;
        let (main, engine) = crate::app::window_access::engines_mut!(app)
            .window_pair(rig.window)
            .unwrap();
        let state = &mut main.state;
        let target =
            crate::app::webview::webview_keys::forwarded_key_target(state, &engine, false, focus)
                .unwrap();
        let mgr = app.plugin_manager.as_mut().unwrap();
        let kb = &engine.runtime.settings.keybindings;
        let policy = crate::adapters::ui::input::shortcuts::webview_shortcut_policy(
            kb,
            crate::plugin_bridge::key_dispatch::webview_command_bindings(mgr, kb),
            false,
        );
        let owner = crate::plugin_bridge::key_dispatch::plugin_surface(&engine.read(), focus);
        let captured = policy
            .capture(
                &Key::Named(NamedKey::F9),
                ModifiersState::CONTROL,
                owner.as_ref().map(|(id, _)| id.as_str()),
                false,
            )
            .unwrap();
        assert!(captured.ordered().any(|binding| match binding {
            ReceivedBinding::Plugin(scope, command) =>
                crate::app::plugins::plugin_glue::shortcut::run_forwarded_plugin_binding(
                    state,
                    &engine,
                    Some(mgr),
                    scope,
                    command,
                    target
                ),
            _ => false,
        }));
        assert_eq!(ran(&mut rig), [expected]);
    }
}
