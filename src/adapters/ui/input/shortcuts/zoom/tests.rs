//! 플러그인이 등록한 확대 가능 kind 는 설정을 바꾸지 않고 `surface.zoom_requested` 를 내고, 터미널·host 내장 kind 는
//! 지금처럼 글꼴 설정을 바꾸는지 본다.

use super::ZoomAction;
use crate::app::engine_action::SettingsPatch;
use crate::intent::{Intent, RefreshTrigger, UiIntent};
use crate::state::PendingHostEvent;
use crate::view::main::MainView;

const PLUGIN: &str = "com.example.zoomdoc";

/// WebView 설정 출처 전역 표를 읽거나 쓰는 시험이 끝까지 쥐는 락. 등록부터 이벤트 확인까지 다른 시험이 표를 비우지 못한다.
type KindLock = std::sync::MutexGuard<'static, ()>;

fn kind_lock() -> KindLock {
    crate::runtime::surfaces::surface_registry::webview_kind::WEBVIEW_KIND_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// `kind` 를 `rendering`·`zoomable` 로 이 engine 의 레지스트리에 플러그인 kind 로 등록한다. WebView 면 설정 출처도 기록한다.
/// 호출자는 [`kind_lock`] 을 쥐고 있어야 한다.
fn register(
    engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    kind: &str,
    rendering: &str,
    zoomable: bool,
) {
    let decl: tasty_plugin_manifest::SurfaceKindDecl = serde_json::from_value(serde_json::json!({
        "kind": kind,
        "display_name_i18n_key": "surface.kind.markdown",
        "rendering": rendering,
        "zoomable": zoomable,
    }))
    .expect("test SurfaceKindDecl");
    if rendering == "egui-mesh" {
        assert!(
            crate::runtime::surfaces::surface_registry::egui_mesh::register_egui_mesh_kind(
                &engine.runtime.surface_registry,
                PLUGIN,
                &decl,
                tasty_plugin_manifest::HOST_API_VERSION,
            )
        );
        return;
    }
    if rendering == "webview" {
        crate::runtime::surfaces::surface_registry::webview_kind::register_webview_kind(
            PLUGIN,
            &decl,
            &[],
        );
    }
    let (tx, _rx) = std::sync::mpsc::channel();
    crate::plugin_bridge::remote_kind::register_remote_kind(
        &engine.runtime.surface_registry,
        PLUGIN,
        &decl,
        tx,
    );
}

/// `kind` surface(`SID`) 하나뿐인 엔진. surface 객체는 그 플러그인의 RemoteSurface 다. 돌려주는 락은 시험 끝까지 쥔다.
const SID: u32 = 801;

fn plugin_surface(
    kind: &'static str,
    rendering: &str,
    zoomable: bool,
) -> (
    crate::state::MainViewState,
    crate::runtime::engine::engine_session::EngineSession,
    KindLock,
) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let (state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: SID,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: SID,
            },
            E::TabCreated {
                id: SID,
                pane: SID,
                index: 0,
                name: kind.into(),
                surface: SurfaceSpec {
                    id: SID,
                    kind: kind.into(),
                    data: None,
                },
            },
        ]));
    session.install_surface_object(
        SID,
        Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
            SID,
            kind,
            PLUGIN.into(),
            kind.into(),
        )),
    );
    let lock = kind_lock();
    register(&session.borrow_mut(), kind, rendering, zoomable);
    (state, session, lock)
}

fn zoom(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    action: ZoomAction,
    trigger: RefreshTrigger,
) -> bool {
    let target = state.command_target(&engine.read());
    MainView::apply_zoom(state, &engine.read(), action, &target, trigger)
}

/// 쌓인 intent 를 처리해 낸 확대 요청 (surface, change, trigger, zoom). 설정 변경 intent 가 없어야 한다.
fn requests(
    state: &mut crate::state::MainViewState,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) -> Vec<(u32, &'static str, &'static str, Option<f64>)> {
    let intents = state.take_pending_intents();
    assert!(
        !intents
            .iter()
            .any(|i| matches!(i.body, Intent::PatchSettings(_))),
        "플러그인 kind 의 줌은 설정을 바꾸지 않는다"
    );
    drop(engine.take_pending_host_events());
    for intent in &intents {
        assert!(matches!(
            intent.body,
            Intent::Ui(UiIntent::RequestSurfaceZoom { .. })
        ));
        assert!(intent.origin.is_user());
        crate::intent::popup::handle(state, engine, intent);
    }
    crate::app::dispatch::host_events::take_current_host_events(engine)
        .into_iter()
        .filter_map(|e| match e {
            PendingHostEvent::SurfaceZoomRequested {
                target,
                change,
                trigger,
                zoom,
                ..
            } => Some((target.surface_id(), change, trigger, zoom)),
            _ => None,
        })
        .collect()
}

/// WebView kind: 누를 때마다 순서대로 요청 하나. `zoom` 은 해석한 요청 배율(설정 값, plugin 값이 있으면 그 값)이고
/// 설정 값은 그대로다.
#[test]
fn a_plugin_webview_kind_sends_requests_and_keeps_its_setting() {
    use crate::settings::PluginSettingValue;
    let (mut state, mut session, _lock) = plugin_surface("zoomdoc-web", "webview", true);
    let mut engine = session.borrow_mut();
    engine
        .runtime
        .settings
        .set_plugin_setting(PLUGIN, "zoom", PluginSettingValue::Number(130.0));
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::Out,
        RefreshTrigger::Palette
    ));
    assert_eq!(
        requests(&mut state, &mut engine),
        vec![
            (SID, "in", "shortcut", Some(130.0)),
            (SID, "in", "shortcut", Some(130.0)),
            (SID, "out", "palette", Some(130.0)),
        ]
    );
    assert!(matches!(
        engine.runtime.settings.plugin_setting(PLUGIN, "zoom"),
        Some(PluginSettingValue::Number(n)) if *n == 130.0
    ));
    let held = engine
        .surface_object(SID)
        .and_then(|s| {
            s.as_any()
                .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
        })
        .expect("remote surface");
    held.set_plugin_zoom(Some(150.0));
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::Reset,
        RefreshTrigger::Shortcut
    ));
    assert_eq!(
        requests(&mut state, &mut engine),
        vec![(SID, "reset", "shortcut", Some(150.0))],
        "이벤트의 기준은 화면 배율과 같은 해석 함수에서 온다"
    );
}

/// WebView 가 아닌 플러그인 kind(remote)도 글꼴 설정을 쓰지 않고 요청을 낸다. `zoom` 은 null 이다.
#[test]
fn a_plugin_remote_kind_sends_a_request_without_a_zoom() {
    let (mut state, mut session, _lock) = plugin_surface("zoomdoc-remote", "remote", true);
    let mut engine = session.borrow_mut();
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    assert_eq!(
        requests(&mut state, &mut engine),
        vec![(SID, "in", "shortcut", None)]
    );
    assert!(
        !engine
            .runtime
            .settings
            .appearance
            .plugin_font_overrides
            .contains_key("zoomdoc-remote")
    );
}

/// egui-mesh 플러그인 kind 도 글꼴 설정을 쓰지 않고 요청을 낸다. `zoom` 은 null 이다.
#[test]
fn a_plugin_mesh_kind_sends_a_request_without_a_zoom() {
    let (mut state, mut session, _lock) = plugin_surface("zoomdoc-mesh", "egui-mesh", true);
    let mut engine = session.borrow_mut();
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    assert_eq!(
        requests(&mut state, &mut engine),
        vec![(SID, "in", "shortcut", None)]
    );
    assert!(
        !engine
            .runtime
            .settings
            .appearance
            .plugin_font_overrides
            .contains_key("zoomdoc-mesh")
    );
}

/// `zoomable` 이 아닌 플러그인 kind 는 지금처럼 아무 일도 없다(요청도 없다).
#[test]
fn a_plugin_kind_that_does_not_zoom_sends_nothing() {
    let (mut state, mut session, _lock) = plugin_surface("zoomdoc-flat", "webview", false);
    let engine = session.borrow_mut();
    assert!(!zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    assert!(state.take_pending_intents().is_empty());
}

/// 에이전트 출처의 같은 intent 는 요청을 내지 않는다.
#[test]
fn an_agent_origin_zoom_request_emits_nothing() {
    let (mut state, mut session, _lock) = plugin_surface("zoomdoc-agent", "webview", true);
    let mut engine = session.borrow_mut();
    drop(engine.take_pending_host_events());
    let target =
        crate::runtime::surfaces::surface_binding::SurfaceBinding::capture(&engine.read(), SID)
            .unwrap();
    let intent = UiIntent::RequestSurfaceZoom {
        target,
        kind: "zoomdoc-agent".into(),
        change: crate::app::engine_action::ZoomChange::In,
        trigger: RefreshTrigger::Shortcut,
    }
    .from_agent_ipc();
    crate::intent::popup::handle(&mut state, &mut engine, &intent);
    assert!(engine.take_pending_host_events().is_empty());
}

/// host 내장 탐색기는 지금처럼 `explorer` 글꼴 설정을 바꾼다. 플러그인이 `explorer` 이름의 WebView 를 선언해 설정 출처가
/// 남아 있어도 판정은 kind 출처라 플러그인 설정을 쓰지 않는다.
#[test]
fn the_builtin_explorer_still_changes_its_font_setting() {
    let (mut state, mut session, _sid, _dir) = crate::state::tests::explorer_fixture(false);
    let _lock = crate::runtime::surfaces::surface_registry::webview_kind::WEBVIEW_KIND_TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let decl: tasty_plugin_manifest::SurfaceKindDecl = serde_json::from_value(serde_json::json!({
        "kind": "explorer",
        "display_name_i18n_key": "surface.kind.markdown",
        "rendering": "webview",
        "zoomable": true,
    }))
    .expect("test SurfaceKindDecl");
    crate::runtime::surfaces::surface_registry::webview_kind::register_webview_kind(
        PLUGIN,
        &decl,
        &[],
    );
    assert!(
        crate::runtime::surfaces::surface_registry::webview_kind::webview_settings_source(
            "explorer"
        )
        .is_some(),
        "전제: explorer 이름의 WebView 설정 출처가 있다"
    );
    let engine = session.borrow_mut();
    assert!(zoom(
        &mut state,
        &engine,
        ZoomAction::In,
        RefreshTrigger::Shortcut
    ));
    let intents = state.take_pending_intents();
    assert!(matches!(
        intents.as_slice(),
        [i] if matches!(&i.body, Intent::PatchSettings(SettingsPatch::FontSize { kind: Some(k), .. }) if k == "explorer")
    ));
}

/// 초안에 건 줌은 생성된 플러그인 surface 로 요청이 되고, 팔레트에서 왔다는 출처가 남는다.
#[test]
fn a_zoom_held_for_a_plugin_draft_keeps_its_trigger() {
    let kind = "zoomdoc-draft";
    let (mut state, mut session, _lock) = plugin_surface(kind, "webview", true);
    {
        // 초안은 attach mirror 작업 공간에서만 생긴다. 같은 surface 를 mirror 작업 공간으로 옮긴다.
        session.core_state = crate::core::CoreState::new_base();
        let pane = crate::model::Pane::new_with_surface(
            SID,
            SID,
            kind.into(),
            crate::model::SurfaceDescriptor::new(SID, kind),
        );
        let mut workspace = crate::model::Workspace::new_with_pane(SID, "w".into(), pane);
        workspace.mirror = true;
        session.core_state.push_mirror_workspace(workspace);
        session.install_surface_object(
            SID,
            Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
                SID,
                kind,
                PLUGIN.into(),
                kind.into(),
            )),
        );
    }
    let mut engine = session.borrow_mut();
    let read = engine.read();
    let _draft = crate::state::tests::select_pending_draft_of_kind(&mut state, &read, kind);
    let target = state.command_target(&read);
    assert!(MainView::apply_zoom(
        &mut state,
        &read,
        ZoomAction::In,
        &target,
        RefreshTrigger::Palette
    ));
    assert!(state.take_pending_intents().is_empty(), "초안에 걸어 둔다");
    crate::state::attach_pending::deferred::settle_first_created(&mut state, engine.core, SID);
    crate::adapters::ui::menus::tools_menu::run_deferred_tools(&mut state, &read);
    drop(read);
    assert_eq!(
        requests(&mut state, &mut engine),
        vec![(SID, "in", "palette", Some(100.0))]
    );
}
