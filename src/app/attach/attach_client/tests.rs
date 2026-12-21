//! Shared fixtures for attach regression scenarios.

use crate::model::Workspace;
use crate::runtime::engine::engine_session::{EngineId, EngineSession};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tasty_remote::client_session::{
    AttachClientSession, ClientSessionState, ClientTransport, MirrorOutbox, SessionState,
};
use tasty_terminal::Terminal;
/// 다른 모듈 시험용: 원격 제어 이벤트 하나를 실제 적용 경로(`output`)로 반영한다.
pub(crate) fn apply_control_event_in_window(
    sess: &mut AttachClientSession,
    state: &mut crate::state::MainViewState,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
    event: &Value,
) {
    super::output::tests::apply_control_event_in_window(sess, state, engine, event);
}

pub(crate) fn supply_ids(engine: &crate::runtime::engine::engine_access::EngineMut<'_>) {
    engine
        .runtime
        .ids
        .supply(
            [
                tasty_core::IdKind::Workspace,
                tasty_core::IdKind::Pane,
                tasty_core::IdKind::Tab,
                tasty_core::IdKind::Surface,
            ]
            .map(|kind| tasty_event_store::IdRange {
                kind: kind.label().into(),
                start: 20000,
                end: 30000,
            })
            .to_vec(),
        )
        .unwrap();
}

pub(super) fn test_ids() -> crate::runtime::journaling::id_reservations::ReservedIds {
    let bank = crate::runtime::journaling::id_reservations::IdReservations::default();
    let kinds = [
        tasty_core::IdKind::Workspace,
        tasty_core::IdKind::Pane,
        tasty_core::IdKind::Tab,
        tasty_core::IdKind::Surface,
    ];
    bank.supply(
        kinds
            .iter()
            .map(|kind| tasty_event_store::IdRange {
                kind: kind.label().into(),
                start: 10000,
                end: 20000,
            })
            .collect(),
    )
    .unwrap();
    bank.lease(&kinds.map(|kind| (kind, 10000))).unwrap()
}

/// 순수 함수 시험용 parked 항목. registry 없이 id·View 복원 자료·engine만 묶는다.
pub(super) struct ParkedEngine {
    pub(super) view_restore: crate::state::MainViewState,
    pub(super) session: EngineSession,
}

impl ParkedEngine {
    pub(super) fn from_test_state(
        (view_restore, core_state): (crate::state::MainViewState, EngineSession),
    ) -> Self {
        Self {
            view_restore,
            session: core_state,
        }
    }
}

/// writer 없는 시험 세션. 입력 전송은 실패해도 forwarder가 다음 입력을 기다린다.
pub(crate) fn test_session(
    local_workspace: u32,
    remote_to_local: HashMap<u32, u32>,
) -> AttachClientSession {
    test_session_with_frames(local_workspace, remote_to_local).0
}

/// 보낸 프레임을 받는 쪽을 함께 돌려주는 시험 세션. 받는 쪽을 버리면 전송이 실패한다.
pub(crate) fn test_session_with_frames(
    local_workspace: u32,
    remote_to_local: HashMap<u32, u32>,
) -> (
    AttachClientSession,
    std::sync::mpsc::Receiver<tasty_remote::connection::QueuedFrame>,
) {
    let (tx, rx) = tasty_remote::connection::channel();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let control = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (_peer, _) = listener.accept().unwrap();
    // handshake 없는 프레임 연결이다. 시험 세션은 이 링크로 아무것도 읽지 않는다.
    let (_, _, control) = tasty_ipc::client::StreamConnection::from_framed(
        tasty_ipc::remote_link::RawChannel::from_tcp(control).unwrap(),
        &tasty_ipc::remote_link::ChannelConfig::default(),
    )
    .unwrap()
    .into_parts();
    let session = AttachClientSession {
        transport: ClientTransport {
            offer_key: None,
            offer_queries: Vec::new(),
            workers: tasty_remote::transport::ConnectionWorkers::new(control, Vec::new()),
            output: MirrorOutbox::new(tx.epoch()),
            end: Arc::new(tasty_remote::transport_end::TransportEnd::new()),
            frame_tx: tx,
            endpoint: None,
            explorer_write: true,
            favorite_support: true,
            favorites_requested: None,
            workspace_close: true,
            split_placement: true,
            file_workspace: true,
            agent_children: true,
            terminal_read: true,
            // This fixture has no peer reading graph negotiation frames.
            graph_hop: false,
            graph_hop_workflow: false,
            file_download: true,
            inherit_cwd: true,
            mesh_edit_relay: true,
            mesh_input_chunks: true,
            notification_sounds: false,
            resize_redraw: false,
            path_syntax: tasty_remote::remote_path_syntax::RemoteSyntax::Announced(
                tasty_utils::host_path::PathSyntax::Posix,
            ),
            agent_hello_sent: false,
            explorer_inbox: Vec::new(),
            html: Default::default(),
        },
        state: ClientSessionState {
            structure_ids: Default::default(),
            local_workspace,
            remote_to_local,
            phase: SessionState::Connected,
            client_id: 1,
            remote_workspace: 7,
            bulk_port: 0,
            saved_row: None,
            op_seq: 0,
            created_workspaces: Vec::new(),
            pending_op_focus: HashMap::new(),
            agent_requests: Default::default(),
            next_delta_focus: None,
            resize_origin: tasty_model::banner_kind::BannerOrigin::User,
            resize_sync: Default::default(),
            markdown_requests: Default::default(),
            remote_label: "127.0.0.1:0".to_string(),
            notification_sounds: 0,
            profile: None,
            pending_list_dir_consumers: HashMap::new(),
            git_query_requesters: HashMap::new(),
            capture_uploads: HashMap::new(),
            html_locals: Default::default(),
            markdown_locals: HashSet::new(),
            resync_pending: None,
            resync_awaiting_window: false,
            workspace_close: Default::default(),
            sent_surface_closes: HashSet::new(),
            observed_end: None,
            stop_after_events: None,
        },
    };
    (session, rx)
}

// 실제 `App` 을 만드는 시험(X11, Linux 전용)만 쓴다.
#[cfg(target_os = "linux")]
impl crate::app::App {
    /// 시험 보조: 출력 회차의 관측과 설치 단계만 돈다. 이벤트 적용과 처리는 하지 않는다.
    pub(crate) fn run_install_stage(&mut self) {
        let intake = self.observe_round();
        self.poll_pending_mirror_installs(&intake);
    }
}

#[cfg(target_os = "linux")]
/// 시험이 재연결 성공을 흉내 낸다. 확정된 끝은 되돌릴 수 없으므로 끝이 열린 새 전송과 epoch 로 바꾼다.
pub(crate) fn replace_with_open_transport(session: &mut AttachClientSession) {
    let fresh = test_session(session.state.local_workspace, HashMap::new());
    session.transport = fresh.transport;
}

/// 시험이 전송의 끝을 확정한다. 제품 경로에서는 reader·쓰기 스레드·로컬 해제가 한다.
pub(crate) fn settle_transport_end(
    session: &AttachClientSession,
    reason: tasty_remote::transport_end::EndReason,
) {
    session.transport.end.raise(reason);
    assert!(
        session.transport.end.settle(),
        "the test settles an open end"
    );
}

/// 실제 kind 등록 경로를 사용하며 플러그인 프로세스 대신 채널 수신자로 명령을 확인한다.
pub(super) fn register_markdown_kind(
    engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    plugin_id: &str,
) -> std::sync::mpsc::Receiver<crate::plugin_bridge::host_cmd::HostCmd> {
    let decl: crate::plugin::manifest::SurfaceKindDecl =
        serde_json::from_value(serde_json::json!({
            "kind": "markdown",
            "mirror_content": plugin_id == MARKDOWN_PLUGIN_ID,
            "display_name_i18n_key": "surface.kind.markdown",
            "rendering": "webview",
        }))
        .expect("test SurfaceKindDecl");
    let (tx, rx) = std::sync::mpsc::channel();
    crate::plugin_bridge::remote_kind::register_remote_kind(
        &engine.runtime.surface_registry,
        plugin_id,
        &decl,
        tx,
    );
    rx
}

pub(super) fn created_surfaces(
    rx: &std::sync::mpsc::Receiver<crate::plugin_bridge::host_cmd::HostCmd>,
) -> Vec<(u32, Value)> {
    rx.try_iter()
        .filter_map(|cmd| match cmd {
            crate::plugin_bridge::host_cmd::HostCmd::RemoteSurfaceCreated {
                surface_id,
                params,
                ..
            } => Some((surface_id, params)),
            _ => None,
        })
        .collect()
}

pub(super) fn markdown_descriptor(remote_id: u32) -> Value {
    serde_json::json!({
        "remote_id": remote_id,
        "role": "markdown",
        "kind": "markdown",
        "file": "/remote/docs/README.md",
        "display_name": "README.md",
    })
}

pub(super) fn single_leaf_tree(remote_id: u32) -> Value {
    serde_json::json!({
        "id": 9, "name": "mirror", "focused_pane": 7,
        "panes": [ {
            "id": 7,
            "tabs": [ {
                "id": 3, "name": "README.md", "active": true, "focused_surface": remote_id,
                "layout": { "type": "Leaf", "id": remote_id, "kind": "markdown" }
            } ]
        } ]
    })
}

pub(super) fn parked_ids(
    parked: &[ParkedEngine],
) -> impl Iterator<Item = (EngineId, &crate::core::CoreState)> {
    parked.iter().map(|p| (p.session.id, &p.session.core_state))
}

/// 첫 항목만 보는 오류를 잡도록 mirror는 두 번째 parked engine에만 둔다.
pub(super) fn parked_with_mirror(ws_id: u32, local_surface: u32) -> Vec<ParkedEngine> {
    let mut parked: Vec<ParkedEngine> = (0..2)
        .map(|_| ParkedEngine::from_test_state(crate::state::tests::test_state()))
        .collect();
    let mut mirror_ws = Workspace::new_with_terminal_marker(
        ws_id,
        "mirror".to_string(),
        9_001,
        9_002,
        local_surface,
    );
    mirror_ws.mirror = true;
    let mut engine = parked[1].session.borrow_mut();
    engine.push_mirror_workspace(mirror_ws);
    engine.install_surface_object(
        local_surface,
        Box::new(crate::model::TerminalSurface { id: local_surface }),
    );
    engine
        .runtime
        .terminals
        .insert(local_surface, Terminal::new_detached(80, 24), None);
    parked
}

pub(super) const MARKDOWN_PLUGIN_ID: &str = "com.tasty.markdown";

/// 제품 attach 호출과 같이 `MirrorObjects`를 열어 병합하고 그 시점 매핑으로 마무리한다. 매핑 id인데 잎이
/// 없는 객체는 engine 미배치 보관에 남는다. 실패하면 매핑이 바뀌지 않았으므로 `old_map`으로 나눈다.
pub(super) fn merge_through_unplaced(
    old_map: &HashMap<u32, u32>,
    surfaces: &[Value],
    ids: &crate::runtime::journaling::id_reservations::ReservedIds,
    frame_tx: &tasty_remote::client_session::SharedFrameSender,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) -> anyhow::Result<super::survivors::SurvivorMapping> {
    let mut objects = super::mirror_objects::MirrorObjects::open(engine, old_map);
    let mapping = super::survivors::merge_survivor_mapping(
        old_map,
        surfaces,
        ids,
        frame_tx,
        &mut objects,
        engine,
    );
    let mapped = mapping
        .as_ref()
        .map_or(old_map, |mapping| &mapping.remote_to_local);
    objects.finish(engine, mapped);
    mapping
}

/// [`merge_through_unplaced`]의 재연결 설치판. 마무리는 설치가 바꾼 `remote_to_local`로 나눈다.
// 이유: 제품 재연결 설치의 인수를 그대로 받아 넘기는 시험 도우미다.
#[allow(clippy::too_many_arguments)]
pub(super) fn reconnect_through_unplaced(
    remote_to_local: &mut HashMap<u32, u32>,
    resize_sync: &mut tasty_remote::resize_sync::ResizeSync,
    resize_acks: bool,
    surfaces: &[Value],
    ids: &crate::runtime::journaling::id_reservations::ReservedIds,
    frame_tx: &tasty_remote::client_session::SharedFrameSender,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) -> anyhow::Result<super::survivors::SurvivorMapping> {
    let mut objects = super::mirror_objects::MirrorObjects::open(engine, remote_to_local);
    let mapping = super::survivors::install_reconnected_survivors(
        remote_to_local,
        resize_sync,
        resize_acks,
        surfaces,
        ids,
        frame_tx,
        &mut objects,
        engine,
    );
    objects.finish(engine, remote_to_local);
    mapping
}

/// 제품 attach 호출이 workspace를 트리에 넣기 직전에 하듯, engine 미배치 보관의 객체를 그 workspace의 같은
/// id 빈 칸으로 옮기고 남은 것을 그 매핑으로 나눈다.
pub(super) fn place_through_unplaced(
    workspace: &mut Workspace,
    remote_to_local: &HashMap<u32, u32>,
    engine: &mut crate::runtime::engine::engine_access::EngineMut<'_>,
) {
    let mut objects = super::mirror_objects::MirrorObjects::open(engine, remote_to_local);
    objects.place(engine, workspace);
    objects.finish(engine, remote_to_local);
}
