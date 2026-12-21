//! 실제 mirror 구조 delta 가 plugin 팝업의 부모 surface 를 잇거나 지울 때의 경계를 잰다.
//!
//! Parked roots and native X11 windows exercise the App boundaries alongside the shared delta application.

use super::*;
use crate::app::attach::attach_client::projection::mirror_id_needs;
use crate::app::attach::attach_client::tests::test_session_with_frames;
use crate::plugin::PluginManager;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tasty_host_plugin::manager::CallerStub;

const PLUGIN: &str = "com.example.mirror-popup";
const ROW: u32 = 9_000;
const KEPT_REMOTE: u32 = 42;
const KEPT_LOCAL: u32 = 9_003;
const GONE_REMOTE: u32 = 43;

/// surface 범위 선언 둘(`kept`, `gone`)을 가진 연결된 stub plugin.
fn manager() -> (PluginManager, CallerStub) {
    let mut mgr = PluginManager::with_registries(
        Arc::new(tasty_terminal::waker_factory::NoopWakerFactory),
        Arc::new(crate::file::format::FileFormatRegistry::new()),
        Arc::new(crate::file::handler::FileHandlerRegistry::new()),
    );
    let manifest = toml::from_str(&format!(
        "manifest_version = 1\nid = \"{PLUGIN}\"\nname = \"Mirror popup\"\nversion = \"1.0.0\"\n\
         api_version = \"{}\"\n[entry]\ntype = \"process\"\ncommand = \"echo\"\n",
        crate::plugin::manifest::HOST_API_VERSION
    ))
    .expect("manifest");
    mgr.install_packages_for_test(vec![tasty_host_plugin::PluginPackage {
        dir: std::path::PathBuf::from("/nonexistent/mirror-popup"),
        manifest,
    }]);
    let stub = mgr.attach_caller_stub_for_test(PLUGIN);
    for name in ["kept", "gone"] {
        let decl = serde_json::from_value::<tasty_plugin_protocol::PopupDeclSpec>(
            json!({ "scope_kind": "surface", "size": { "width": 200, "height": 100 } }),
        )
        .expect("spec")
        .to_decl();
        mgr.declare_popup(PLUGIN, name, decl).expect("declare");
    }
    (mgr, stub)
}

/// 원격 surface 들을 잎으로 둔 탭 하나의 구조 delta.
fn delta(remotes: &[u32]) -> MirrorEvent {
    event(shape(remotes))
}

/// 같은 구조에 구조와 무관한 큰 배열을 붙인 delta. ID 예약 필요량은 트리의 JSON 값 수로 어림하므로, 앞 delta 가
/// 쓰고 은행에 돌려준 몫보다 커서 예약 대기가 된다.
fn heavy_delta(remotes: &[u32]) -> MirrorEvent {
    event(heavy(remotes))
}

fn heavy(remotes: &[u32]) -> (Value, Vec<Value>) {
    let (mut tree, surfaces) = shape(remotes);
    tree["padding"] = Value::Array(vec![Value::from(0); 2_048]);
    (tree, surfaces)
}

fn event((tree, surfaces): (Value, Vec<Value>)) -> MirrorEvent {
    MirrorEvent::StructuralDelta {
        workspace_id: 3,
        tree,
        surfaces,
    }
}

fn shape(remotes: &[u32]) -> (Value, Vec<Value>) {
    let leaf = |id: u32| json!({ "type": "Leaf", "id": id, "kind": "terminal" });
    let layout = match remotes {
        [one] => leaf(*one),
        [first, second] => json!({
            "type": "Split", "direction": "vertical", "ratio": 0.5, "focus_second": false,
            "first": leaf(*first), "second": leaf(*second)
        }),
        _ => unreachable!("one or two leaves"),
    };
    let tree = json!({
        "id": 3, "name": "mirror", "focused_pane": 70,
        "panes": [{ "id": 70, "tabs": [{
            "id": 30, "name": "Shell", "active": true, "focused_surface": remotes[0],
            "layout": layout
        }]}]
    });
    let surfaces = remotes
        .iter()
        .map(|id| json!({ "remote_id": id, "role": "terminal", "cols": 80, "rows": 24 }))
        .collect();
    (tree, surfaces)
}

/// 이 모양의 delta 하나가 예약하는 ID 만큼 은행에 넣는다.
fn supply_for(
    ids: &crate::runtime::journaling::id_reservations::IdReservations,
    (tree, surfaces): (Value, Vec<Value>),
    base: u64,
) {
    let ranges = mirror_id_needs(&tree, surfaces.len(), false)
        .expect("needs")
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(kind, count)| tasty_event_store::IdRange {
            kind: kind.label().into(),
            start: base,
            end: base + u64::from(count),
        })
        .collect();
    ids.supply(ranges).expect("supply");
}

#[cfg(target_os = "linux")]
fn requests(stub: &CallerStub, method: &str) -> Vec<Value> {
    stub.drain_requests()
        .into_iter()
        .filter_map(|(name, params)| (name == method).then_some(params))
        .collect()
}

#[cfg(target_os = "linux")]
fn closed(id: u64) -> Value {
    json!({ "instance_id": id, "reason": "host_shutdown" })
}

/// Given 창 루트의 mirror 에 살아남는 surface 와 지워질 surface 의 plugin 팝업, When 한 적용 호출이 지운
/// delta 와 같은 원격 id 를 되살리는 delta 를 받고 뒤 delta 가 ID 예약 대기에 걸리면, Then 경계가 읽는
/// 미해결 집합은 적용된 앞부분이 지운 팝업 하나이고, 남은 delta 를 나중에 적용해도 집합은 늘지 않으며
/// 원격 id 는 새 로컬 id 로 돌아온다. 살아남은 팝업은 같은 키로 남는다.
#[test]
fn a_windowed_mirror_reports_only_the_popup_its_applied_prefix_removed() {
    let (mut state, mut session) = crate::state::tests::test_state();
    let mut row = crate::model::Workspace::new_with_terminal_marker(
        ROW,
        "mirror".into(),
        9_001,
        9_002,
        KEPT_LOCAL,
    );
    row.mirror = true;
    session.borrow_mut().push_mirror_workspace(row);
    // 프레임 수신단을 쥐고 있어야 delta 가 보내는 프레임이 실패해 연결 epoch 가 끝나지 않는다.
    let (mut sess, _frames) =
        test_session_with_frames(ROW, HashMap::from([(KEPT_REMOTE, KEPT_LOCAL)]));
    let (mut mgr, _stub) = manager();
    let mut engine = session.borrow_mut();
    fn apply(
        sess: &mut AttachClientSession,
        state: &mut crate::state::MainViewState,
        engine: &mut EngineMut<'_>,
        events: Vec<MirrorEvent>,
    ) -> bool {
        for event in events {
            assert!(sess.transport.output.push(event));
        }
        apply_pending_mirror_output(sess, Some(MirrorHost::windowed(state, engine)), &mut None)
    }

    supply_for(
        &engine.runtime.ids,
        shape(&[KEPT_REMOTE, GONE_REMOTE]),
        20_000,
    );
    assert!(apply(
        &mut sess,
        &mut state,
        &mut engine,
        vec![delta(&[KEPT_REMOTE, GONE_REMOTE])]
    ));
    let first_local = sess.state.remote_to_local[&GONE_REMOTE];
    let mut open = |name: &str, surface: u32| {
        let id = mgr
            .open_popup_instance(PLUGIN, name, Value::Null)
            .expect("open");
        crate::plugin_bridge::popup_scope::mount_opened_popup(
            &mut state,
            &mut mgr,
            id,
            Some(surface),
        );
        id
    };
    let kept = open("kept", KEPT_LOCAL);
    let gone = open("gone", first_local);
    let kept_key = state.popups.plugin_node_key(kept).expect("kept key");
    assert!(state.popups.unresolved_plugin_ids().is_empty());

    supply_for(&engine.runtime.ids, shape(&[KEPT_REMOTE]), 21_000);
    apply(
        &mut sess,
        &mut state,
        &mut engine,
        vec![
            delta(&[KEPT_REMOTE]),
            heavy_delta(&[KEPT_REMOTE, GONE_REMOTE]),
        ],
    );
    assert!(
        sess.transport.output.has_pending(),
        "the second delta waits for its identity reservation"
    );
    assert!(!sess.state.remote_to_local.contains_key(&GONE_REMOTE));
    assert_eq!(state.popups.unresolved_plugin_ids(), [gone]);
    assert_eq!(state.popups.plugin_node_key(kept), Some(kept_key));

    supply_for(
        &engine.runtime.ids,
        heavy(&[KEPT_REMOTE, GONE_REMOTE]),
        22_000,
    );
    apply(&mut sess, &mut state, &mut engine, Vec::new());
    assert!(!sess.transport.output.has_pending());
    let second_local = sess.state.remote_to_local[&GONE_REMOTE];
    assert_ne!(
        second_local, first_local,
        "a returning remote id gets a new local id"
    );
    assert_eq!(sess.state.remote_to_local[&KEPT_REMOTE], KEPT_LOCAL);
    assert_eq!(state.popups.unresolved_plugin_ids(), [gone]);
    assert_eq!(state.popups.plugin_node_key(kept), Some(kept_key));
}

#[cfg(target_os = "linux")]
#[path = "popup_boundary_tests/active.rs"]
mod active;

#[cfg(target_os = "linux")]
mod parked {
    use super::*;
    use crate::app::App;
    use crate::app::attach::auto_attach::test_rig::{app_with_saved_row, binding, event_loop};
    use winit::event_loop::EventLoop;
    use winit::window::WindowId;

    /// 세션이 보낸 프레임의 수신단. 쥐고 있는 동안 송신이 실패하지 않아 연결 epoch 가 이어진다.
    type Frames = std::sync::mpsc::Receiver<tasty_remote::connection::QueuedFrame>;

    /// 저장 행 `ROW` 의 engine 을 parked 로 두고 그 행에 붙은 연결된 mirror 세션을 둔 `App`.
    fn parked_app(events: &EventLoop<crate::AppEvent>) -> (App, EngineId, CallerStub, Frames) {
        let mut app = app_with_saved_row(events, None);
        let window = WindowId::from(u64::MAX - 2);
        let id = app.engines.of_window(window).expect("row engine");
        let (mut state, _) = crate::state::tests::test_state();
        state
            .popups
            .refresh_layout(state.window_key.get(), &app.engines.read(id).unwrap());
        assert_eq!(app.engines.park(window, state), Some(id));
        let (mgr, stub) = manager();
        app.plugin_manager = Some(mgr);
        let (mut session, frames) =
            test_session_with_frames(ROW, HashMap::from([(KEPT_REMOTE, KEPT_LOCAL)]));
        session.state.saved_row = Some(ROW);
        session.state.remote_workspace = binding().remote_workspace;
        app.remote.sessions.push(session);
        (app, id, stub, frames)
    }

    fn round(app: &mut App, events: Vec<MirrorEvent>) {
        for event in events {
            assert!(app.remote.sessions[0].transport.output.push(event));
        }
        app.apply_attach_client_output();
    }

    fn supply(app: &mut App, engine: EngineId, shape: (Value, Vec<Value>), base: u64) {
        let engine = app.engines.get_mut(engine).expect("parked engine");
        supply_for(&engine.runtime.ids, shape, base);
    }

    fn open(app: &mut App, engine: EngineId, name: &str, surface: u32) -> u64 {
        let mgr = app.plugin_manager.as_mut().unwrap();
        let id = mgr
            .open_popup_instance(PLUGIN, name, Value::Null)
            .expect("open");
        let state = app.engines.parked_view_mut(engine).unwrap();
        crate::plugin_bridge::popup_scope::mount_opened_popup(state, mgr, id, Some(surface));
        id
    }

    fn local(app: &App, remote: u32) -> Option<u32> {
        app.remote.sessions[0]
            .state
            .remote_to_local
            .get(&remote)
            .copied()
    }

    fn row_surfaces(app: &App, engine: EngineId) -> Vec<u32> {
        let read = app.engines.read(engine).unwrap();
        let ws = read
            .workspaces()
            .into_iter()
            .find(|ws| ws.id == ROW)
            .expect("row");
        let mut ids = ws.all_surface_ids();
        ids.sort_unstable();
        ids
    }

    /// 열린 두 팝업을 둔 parked 행. 두 번째 원격 surface 는 첫 delta 가 만든 로컬 id 에 있다.
    fn with_two_popups(app: &mut App, engine: EngineId, stub: &CallerStub) -> (u64, u64, u32) {
        supply(app, engine, shape(&[KEPT_REMOTE, GONE_REMOTE]), 20_000);
        round(app, vec![delta(&[KEPT_REMOTE, GONE_REMOTE])]);
        let first_local = local(app, GONE_REMOTE).expect("mapped");
        let kept = open(app, engine, "kept", KEPT_LOCAL);
        let gone = open(app, engine, "gone", first_local);
        let opened: Vec<_> = requests(stub, tasty_plugin_protocol::METHOD_POPUP_OPEN)
            .iter()
            .map(|params| params["instance_id"].clone())
            .collect();
        assert_eq!(opened, [json!(kept), json!(gone)]);
        (kept, gone, first_local)
    }

    /// 살아남은 팝업이 같은 인스턴스·같은 키로 같은 surface 에 남는지 본다.
    fn assert_kept(app: &mut App, engine: EngineId, kept: u64, key: tasty_model::NodeKey) {
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_instance(kept).is_some());
        assert_eq!(mgr.popup_node_key(kept), Some(key));
        assert_eq!(mgr.popup_decl_node_key(PLUGIN, "kept"), Some(key));
        let state = app.engines.parked_view_mut(engine).unwrap();
        assert_eq!(state.popups.plugin_node_key(kept), Some(key));
        assert!(state.popups.unresolved_plugin_ids().is_empty());
    }

    /// 닫힌 팝업이 매니저·선언 색인·그림자 어디에도 남지 않는지 본다.
    fn assert_gone(app: &mut App, engine: EngineId, gone: u64) {
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_instance(gone).is_none());
        assert_eq!(mgr.popup_node_key(gone), None);
        assert_eq!(mgr.popup_decl_node_key(PLUGIN, "gone"), None);
        let state = app.engines.parked_view_mut(engine).unwrap();
        assert!(state.popups.plugin_scope(gone).is_none());
    }

    /// Given parked 행의 두 원격 surface 위 plugin 팝업, When 한 출력 회차가 한 surface 를 지운 delta 와 같은
    /// 원격 id 를 되살리는 delta 를 함께 적용하면, Then 매핑이 이어진 surface 의 팝업은 같은 id·키로 남고,
    /// 되살아난 원격 id 는 새 로컬 id 라 옛 팝업은 그 회차에 `HostShutdown` 송신 1번으로 닫힌다. 뒤 회차는
    /// 더 보내지 않고, 같은 선언 재요청은 새 id 의 `popup.open` 이다.
    #[test]
    fn a_parked_delta_keeps_mapped_popups_and_closes_one_whose_remote_id_returns_as_a_new_local() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_parked_delta_keeps_mapped_popups_and_closes_one_whose_remote_id_returns_as_a_new_local",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = event_loop();
        let (mut app, engine, stub, _frames) = parked_app(&events);
        let (kept, gone, first_local) = with_two_popups(&mut app, engine, &stub);
        let kept_key = app
            .plugin_manager
            .as_ref()
            .unwrap()
            .popup_node_key(kept)
            .unwrap();
        let gone_key = app
            .plugin_manager
            .as_ref()
            .unwrap()
            .popup_node_key(gone)
            .unwrap();

        supply(&mut app, engine, shape(&[KEPT_REMOTE]), 21_000);
        supply(&mut app, engine, shape(&[KEPT_REMOTE, GONE_REMOTE]), 21_500);
        round(
            &mut app,
            vec![delta(&[KEPT_REMOTE]), delta(&[KEPT_REMOTE, GONE_REMOTE])],
        );
        assert!(!app.remote.sessions[0].transport.output.has_pending());
        let second_local = local(&app, GONE_REMOTE).expect("mapped again");
        assert_ne!(second_local, first_local);
        assert_eq!(local(&app, KEPT_REMOTE), Some(KEPT_LOCAL));
        let mut expected = vec![KEPT_LOCAL, second_local];
        expected.sort_unstable();
        assert_eq!(row_surfaces(&app, engine), expected);
        let sent = stub.drain_requests();
        assert_eq!(
            sent,
            [(
                tasty_plugin_protocol::METHOD_POPUP_CLOSED.to_string(),
                closed(gone)
            )],
            "one close for the popup whose surface got a new local id, nothing else"
        );
        assert_kept(&mut app, engine, kept, kept_key);
        assert_gone(&mut app, engine, gone);

        supply(&mut app, engine, shape(&[KEPT_REMOTE, GONE_REMOTE]), 22_000);
        round(&mut app, Vec::new());
        round(&mut app, vec![delta(&[KEPT_REMOTE, GONE_REMOTE])]);
        assert_eq!(local(&app, GONE_REMOTE), Some(second_local));
        assert!(
            stub.drain_requests().is_empty(),
            "later rounds send nothing"
        );
        assert_kept(&mut app, engine, kept, kept_key);

        let reopened = open(&mut app, engine, "gone", second_local);
        assert_ne!(reopened, gone);
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert_ne!(mgr.popup_node_key(reopened), Some(gone_key));
        assert_eq!(
            mgr.popup_decl_node_key(PLUGIN, "gone"),
            mgr.popup_node_key(reopened)
        );
        let opens = requests(&stub, tasty_plugin_protocol::METHOD_POPUP_OPEN);
        assert_eq!(opens.len(), 1);
        assert_eq!(opens[0]["instance_id"], json!(reopened));
        assert_eq!(opens[0]["popup_id"], "gone");
    }

    /// Given parked 행의 두 원격 surface 위 plugin 팝업, When 한 출력 회차에서 surface 를 지운 delta 만 적용되고
    /// 그 원격 id 를 되살리는 뒤 delta 가 ID 예약 대기로 남으면, Then 적용된 앞부분이 지운 팝업은 그 회차
    /// 반환에서 `HostShutdown` 송신 1번으로 닫힌다. 대기가 이어지는 회차와 뒤 delta 가 적용되는 회차는 더
    /// 보내지 않고, 원격 id 는 새 로컬 id 로 돌아오며 살아남은 팝업은 같은 키로 남는다.
    #[test]
    fn a_reservation_wait_settles_only_the_applied_prefix_and_sends_once() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_reservation_wait_settles_only_the_applied_prefix_and_sends_once",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = event_loop();
        let (mut app, engine, stub, _frames) = parked_app(&events);
        let (kept, gone, first_local) = with_two_popups(&mut app, engine, &stub);
        let kept_key = app
            .plugin_manager
            .as_ref()
            .unwrap()
            .popup_node_key(kept)
            .unwrap();

        supply(&mut app, engine, shape(&[KEPT_REMOTE]), 21_000);
        round(
            &mut app,
            vec![
                delta(&[KEPT_REMOTE]),
                heavy_delta(&[KEPT_REMOTE, GONE_REMOTE]),
            ],
        );
        assert!(
            app.remote.sessions[0].transport.output.has_pending(),
            "the second delta waits for its identity reservation"
        );
        assert_eq!(local(&app, GONE_REMOTE), None);
        assert_eq!(row_surfaces(&app, engine), [KEPT_LOCAL]);
        assert_eq!(
            requests(&stub, tasty_plugin_protocol::METHOD_POPUP_CLOSED),
            [closed(gone)]
        );
        assert_kept(&mut app, engine, kept, kept_key);
        assert_gone(&mut app, engine, gone);

        round(&mut app, Vec::new());
        assert!(app.remote.sessions[0].transport.output.has_pending());
        assert!(
            stub.drain_requests().is_empty(),
            "the waiting round sends nothing"
        );

        supply(&mut app, engine, heavy(&[KEPT_REMOTE, GONE_REMOTE]), 22_000);
        round(&mut app, Vec::new());
        assert!(!app.remote.sessions[0].transport.output.has_pending());
        let second_local = local(&app, GONE_REMOTE).expect("mapped again");
        assert_ne!(second_local, first_local);
        assert!(
            stub.drain_requests().is_empty(),
            "the resumed delta sends nothing"
        );
        assert_kept(&mut app, engine, kept, kept_key);
    }

    /// Given parked 행의 두 원격 surface 위 plugin 팝업, When 한 출력 회차가 surface 하나를 지운 delta 를 적용한 뒤
    /// 서버 닫기 회신으로 그 mirror 를 정리하면, Then 팝업마다 그 경계(delta 적용, mirror 정리)에서
    /// `HostShutdown` 송신 1번이고 그 뒤 회차는 더 보내지 않는다.
    #[test]
    fn a_round_that_applies_a_delta_and_ends_the_mirror_closes_each_popup_once() {
        if crate::test_support::rerun_alone(
            module_path!(),
            "a_round_that_applies_a_delta_and_ends_the_mirror_closes_each_popup_once",
        ) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
        let events = event_loop();
        let (mut app, engine, stub, _frames) = parked_app(&events);
        let (kept, gone, _) = with_two_popups(&mut app, engine, &stub);

        supply(&mut app, engine, shape(&[KEPT_REMOTE]), 21_000);
        app.remote.sessions[0].state.workspace_close =
            tasty_remote::client_session::WorkspaceClose::Closed;
        round(&mut app, vec![delta(&[KEPT_REMOTE])]);
        assert!(
            app.remote.sessions.is_empty(),
            "the server close ends the mirror"
        );
        assert!(
            !app.engines.read(engine).unwrap().has_workspace(ROW),
            "the mirror workspace is removed from the parked root"
        );
        assert_eq!(
            requests(&stub, tasty_plugin_protocol::METHOD_POPUP_CLOSED),
            [closed(gone), closed(kept)]
        );
        assert_gone(&mut app, engine, gone);
        let mgr = app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_instance(kept).is_none());
        assert_eq!(mgr.popup_decl_node_key(PLUGIN, "kept"), None);
        assert!(
            app.plugin_manager
                .as_ref()
                .unwrap()
                .popup_instances()
                .next()
                .is_none()
        );
        let state = app.engines.parked_view_mut(engine).unwrap();
        assert!(state.popups.plugin_scope(kept).is_none());

        round(&mut app, Vec::new());
        assert!(
            stub.drain_requests().is_empty(),
            "a later round sends nothing"
        );
    }
}
