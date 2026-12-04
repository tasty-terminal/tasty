//! 같은 surface id 가 두 창에 있을 때 surface 범위 plugin 팝업이 소유 plugin 의 surface 가 있는 창에만 장착·포커스되는지
//! 잰다. 창 둘은 실제 `EngineRegistry` 의 창 engine 둘과 MainViewState 둘이다. 창 고르기·권한·장착·포커스는 App 의
//! 열기 경로(surface 이벤트 `dispatch_pending_surface_popups`, `popup.show`)가 부르는 `surface_sites`·`authorize`·
//! `place_opened_popup` 그대로다. App 은 고른 창의 MainView 를 찾아 넘기기만 한다.

use std::collections::HashMap;
use std::sync::Arc;

use winit::window::WindowId;

use super::*;
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::app::engine_registry::EngineRegistry;

const PLUGIN: &str = "com.example.surface-popup";
const OTHER: &str = "com.example.other";
const SID: u32 = 7;
const A: u64 = 1;
const B: u64 = 2;

/// surface `SID` 하나를 가진 세션. `owner` 가 있으면 그 plugin 의 webview surface, 없으면 plugin 객체가 없는 잎이다.
fn session(owner: Option<&str>) -> (MainViewState, crate::runtime::engine_session::EngineSession) {
    use tasty_core::{DomainEvent as E, SurfaceSpec};
    let events = vec![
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
            name: "doc".into(),
            surface: SurfaceSpec {
                id: SID,
                kind: if owner.is_some() {
                    "markdown"
                } else {
                    "terminal"
                }
                .into(),
                data: None,
            },
        },
    ];
    let (state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
    if let Some(owner) = owner {
        session.install_surface_object(
            SID,
            Box::new(crate::plugin_bridge::remote_surface::RemoteSurface::new(
                SID,
                "markdown",
                owner.into(),
                "doc".into(),
            )),
        );
    }
    (state, session)
}

fn attach(
    reg: &mut EngineRegistry,
    states: &mut HashMap<WindowId, MainViewState>,
    owner: Option<&str>,
    wid: u64,
) {
    let (state, session) = session(owner);
    let id = reg
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("pending engine already present"));
    reg.attach_window(
        WindowId::from(wid),
        id,
        crate::state::focus_node::WindowFocus::new(),
    );
    states.insert(WindowId::from(wid), state);
}

/// 창 A(같은 id 의 `a_owner` surface)와 창 B(PLUGIN 의 surface).
fn two_windows(a_owner: Option<&str>) -> (EngineRegistry, HashMap<WindowId, MainViewState>) {
    let mut reg = EngineRegistry::default();
    let mut states = HashMap::new();
    attach(&mut reg, &mut states, a_owner, A);
    attach(&mut reg, &mut states, Some(PLUGIN), B);
    (reg, states)
}

fn manager() -> (PluginManager, tasty_host_plugin::manager::CallerStub) {
    let mut mgr = stopped_manager();
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    (mgr, stub)
}

/// 팝업을 선언했지만 실행 중이 아닌 plugin 의 관리자.
fn stopped_manager() -> PluginManager {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Surface popup\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/surface-popup"),
        manifest,
    }]);
    // 선언은 실행 중인 plugin 에만 들어가므로 잠시 붙였다 뗀다.
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
        serde_json::json!({ "scope_kind": "surface", "size": { "width": 200, "height": 100 } }),
    )
    .expect("spec")
    .to_decl();
    mgr.declare_popup(PLUGIN, "confirm", decl).expect("declare");
    drop(stub);
    mgr
}

fn event_req() -> PendingSurfacePopup {
    PendingSurfacePopup {
        plugin_id: PLUGIN.into(),
        popup_id: "confirm".into(),
        scope: tasty_plugin_manifest::PopupScopeDecl::Surface,
        context: serde_json::Value::Null,
        publisher: Some(PLUGIN.into()),
        surface_id: SID,
    }
}

/// 열기 경로 한 번: 창 순서 `order` 로 소유 창을 고르고, 인스턴스를 열어 그 창에 장착·포커스한다.
/// `event_surface` 는 surface 이벤트면 `Some(SID)`, `popup.show` 면 `None` 이다.
fn open(
    reg: &EngineRegistry,
    states: &mut HashMap<WindowId, MainViewState>,
    mgr: &mut PluginManager,
    order: &[u64],
    event_surface: Option<u32>,
) -> (WindowId, u64) {
    let sites = surface_sites(
        reg.windows_in(order.iter().map(|w| WindowId::from(*w))),
        SID,
    );
    assert_eq!(sites.len(), 2, "both windows hold surface {SID}: {sites:?}");
    let wid = authorize(&event_req(), &sites).expect("the owner's window");
    let instance_id = mgr
        .open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null)
        .expect("opens");
    let engine = reg.window_engine(wid).expect("window engine");
    place_opened_popup(
        states.get_mut(&wid).expect("window state"),
        &engine,
        mgr,
        OpenedPopup {
            plugin_id: PLUGIN,
            instance_id,
            mount_surface: Some(SID),
            event_surface,
        },
    );
    (wid, instance_id)
}

fn placement(state: &MainViewState, id: u64) -> (Option<PopupScope>, Option<PopupNode>) {
    (state.popups.plugin_scope(id).cloned(), state.popups.focus())
}

/// 창 A 의 같은 id 가 터미널이든 다른 plugin 의 surface 든, 창 순서와 무관하게 B 에만 장착·포커스하고 A 는 그대로다.
/// surface 이벤트와 `popup.show` 둘 다 같다. `popup.show` 의 포커스 판정(포커스 surface 의 소유자)도 B 에서 본다.
#[test]
fn a_surface_popup_is_mounted_and_focused_only_in_the_window_of_the_owners_surface() {
    for a_owner in [None, Some(OTHER)] {
        for order in [[A, B], [B, A]] {
            for event_surface in [Some(SID), None] {
                let case = format!("A={a_owner:?} order={order:?} event={event_surface:?}");
                let (reg, mut states) = two_windows(a_owner);
                let a_before = placement(&states[&WindowId::from(A)], 0);
                let (mut mgr, _stub) = manager();
                let engine_b = reg.window_engine(WindowId::from(B)).expect("B");
                assert_eq!(
                    states[&WindowId::from(B)].focused_surface_id(&engine_b),
                    Some(SID),
                    "{case}"
                );
                let (wid, id) = open(&reg, &mut states, &mut mgr, &order, event_surface);
                assert_eq!(wid, WindowId::from(B), "{case}");
                assert_eq!(
                    placement(&states[&WindowId::from(B)], id),
                    (Some(PopupScope::Surface(SID)), Some(PopupNode::Plugin(id))),
                    "{case}"
                );
                assert_eq!(
                    placement(&states[&WindowId::from(A)], id),
                    a_before,
                    "{case}: window A is left alone"
                );
            }
        }
    }
}

/// 같은 선언을 다시 열면 열린 인스턴스를 돌려받고, 처음 장착한 부모와 포커스를 그대로 둔다. A 가 앞에 와도 같다.
#[test]
fn reopening_the_same_declaration_keeps_its_parent_and_focus_in_the_owners_window() {
    let (reg, mut states) = two_windows(None);
    let (mut mgr, _stub) = manager();
    let (_, first) = open(&reg, &mut states, &mut mgr, &[B, A], Some(SID));
    let b_first = placement(&states[&WindowId::from(B)], first);
    let a_first = placement(&states[&WindowId::from(A)], first);
    let (wid, again) = open(&reg, &mut states, &mut mgr, &[A, B], None);
    assert_eq!((wid, again), (WindowId::from(B), first));
    assert_eq!(placement(&states[&WindowId::from(B)], first), b_first);
    assert_eq!(placement(&states[&WindowId::from(A)], first), a_first);
    assert_eq!(mgr.popup_instances().count(), 1);
}

/// 요청 plugin 의 surface 가 parked engine 에만 있으면 창에 그릴 곳이 없어 거절한다(창의 같은 id 는 쓰지 않는다).
/// 실행 중이 아닌 plugin 은 소유 창을 골라도 인스턴스를 열지 않는다.
#[test]
fn a_parked_owner_or_a_failed_open_places_nothing() {
    let mut reg = EngineRegistry::default();
    let mut states = HashMap::new();
    attach(&mut reg, &mut states, None, A);
    let (parked_state, parked_session) = session(Some(PLUGIN));
    reg.park_for_test(parked_state, parked_session);
    let sites = surface_sites(reg.windows_in([WindowId::from(A)].into_iter()), SID);
    assert_eq!(sites.len(), 1, "{sites:?}");
    let err = authorize(&event_req(), &sites).expect_err("parked owner");
    assert!(err.contains("not a live plugin surface"), "{err}");

    let (reg, states) = two_windows(None);
    let sites = surface_sites(reg.windows_in([A, B].into_iter().map(WindowId::from)), SID);
    assert_eq!(authorize(&event_req(), &sites), Ok(WindowId::from(B)));
    let mut mgr = stopped_manager();
    assert_eq!(
        mgr.open_popup_instance(PLUGIN, "confirm", serde_json::Value::Null),
        None
    );
    for wid in [A, B] {
        assert_eq!(
            states[&WindowId::from(wid)]
                .popups
                .plugin_popup_ids()
                .count(),
            0
        );
    }
}
