//! 점유를 잡고 descriptor를 보내기 전에 생긴 일이 첫 Control보다 앞서지 않고, 빠지지도 않는지 본다.
use super::{PendingAttach, Target, begin, poll};
use crate::app::journal::JournalApplication;
use crate::runtime::engine::engine_session::EngineSession;
use serde_json::{Value, json};
use tasty_ipc::stream::{StreamFrame, StreamTag};
use tasty_ipc::stream_hub::{SinkReceiver, StreamHub};
use tasty_utils::local_path::LocalPathExt as _;

const MARKDOWN: u32 = 2;
const HTML: u32 = 3;

/// 터미널 하나와 markdown·html surface가 한 탭에 나뉘어 있는 workspace. markdown은 `file`을 연다.
fn session_with_documents(
    file: &std::path::Path,
) -> (
    crate::state::RequestContext,
    EngineSession,
    std::sync::mpsc::Receiver<crate::plugin_bridge::host_cmd::HostCmd>,
) {
    use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec, SurfaceSpec};
    use tasty_model::SplitDirection;
    let spec = |id: u32, kind: &str| SurfaceSpec {
        id,
        kind: kind.into(),
        data: None,
    };
    let split = |surface: SurfaceSpec| E::SurfaceSplit {
        target: 1,
        surface,
        split: SplitSpec {
            direction: SplitDirection::Vertical,
            ratio: Ratio::from_f32(0.5),
            placement: Placement::After,
        },
    };
    let (state, mut session) =
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "workspace".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::TabCreated {
                id: 1,
                pane: 1,
                index: 0,
                name: "tab".into(),
                surface: spec(1, "terminal"),
            },
            split(spec(MARKDOWN, "markdown")),
            split(spec(HTML, "html")),
        ]));
    let (tx, commands) = std::sync::mpsc::channel();
    {
        let mut engine = session.borrow_mut();
        for (sid, kind, plugin, capabilities) in [
            (
                MARKDOWN,
                "markdown",
                "com.tasty.markdown",
                json!({"mirror_content": true}),
            ),
            (
                HTML,
                "html",
                "com.tasty.html",
                json!({"mirror_viewer": true, "remote_http_serve": true, "address_band": true}),
            ),
        ] {
            let mut decl = json!({
                "kind": kind, "display_name_i18n_key": "surface.kind.markdown", "rendering": "webview",
            });
            decl.as_object_mut()
                .unwrap()
                .extend(capabilities.as_object().unwrap().clone());
            let registry = &engine.runtime.surface_registry;
            crate::plugin_bridge::remote_kind::register_remote_kind(
                registry,
                plugin,
                &serde_json::from_value(decl).unwrap(),
                tx.clone(),
            );
            let def = registry.get_live(kind).unwrap();
            let surface = (def.create)(sid, None, &json!({ "file": file }))
                .unwrap()
                .publish()
                .unwrap();
            engine.install_surface_object(sid, surface);
        }
    }
    (state, session, commands)
}

/// client 큐에 쌓인 Control JSON.
fn controls(rx: &SinkReceiver) -> Vec<Value> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|frame| frame.tag == StreamTag::Control)
        .map(|frame| serde_json::from_slice(&frame.payload).expect("control payload is JSON"))
        .collect()
}

fn set_url(session: &mut EngineSession, surface: u32, url: &str) {
    let engine = session.borrow_mut();
    let reply = crate::adapters::ipc::handler::webview::handle_set_url(
        &engine.as_ref(),
        &tasty_ipc::caller::CallerContext::local(),
        json!(1),
        &json!({ "surface_id": surface, "url": url }),
    );
    assert!(reply.error.is_none(), "{:?}", reply.error);
}

/// 서버 surface에 기록된 HTML 출처와 세대를 wire 값으로.
fn html_source(session: &mut EngineSession) -> (Value, u64) {
    let engine = session.borrow_mut();
    let (source, generation) = engine
        .surface_object(HTML)
        .and_then(|surface| {
            surface
                .as_any()
                .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
        })
        .expect("html surface")
        .html_source_info();
    (json!(source), generation)
}

/// descriptor나 구조 delta에서 HTML surface의 행.
fn html_row(frame: &Value) -> &Value {
    frame["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .find(|surface| surface["remote_id"] == HTML)
        .expect("html surface row")
}

/// client가 HTML viewer를 지원한다고 알린다. 서버가 처리할 선언을 돌려준다.
fn declare_viewer(hub: &StreamHub, client: u32) -> Vec<(u32, tasty_ipc::stream_hub::HtmlControl)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let declare = tasty_ipc::html_transfer::HtmlRequest::HtmlCapabilities {
        capabilities: vec![
            tasty_ipc::html_transfer::CAPABILITY.into(),
            tasty_ipc::html_transfer::VIEWER_CAPABILITY.into(),
        ],
    };
    tx.send(tasty_ipc::stream_hub::StreamInbound::Frame {
        client_id: client,
        frame: StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&declare).expect("declaration"),
        ),
    })
    .expect("inbound");
    let outcome = hub.pump_inbound(&rx);
    assert!(hub.html_viewer_enabled(client));
    outcome.html_requests
}

/// 점유와 descriptor 사이에 문서가 바뀌면 그 사이의 변경 신호는 보내지 않는다. descriptor와 그 뒤의
/// 원문 조회가 바뀐 문서를 담으므로 빠지는 변경은 없다. descriptor 뒤의 변경은 신호로 간다.
#[test]
fn a_document_change_before_the_descriptor_is_carried_by_it() {
    let _home = crate::test_support::IsolatedHome::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join_local("doc.md");
    std::fs::write(&file, "before").unwrap();
    let mut journal = JournalApplication::new(std::sync::Arc::new(|| {})).expect("journal");
    let (_state, mut session, _commands) = session_with_documents(&file);
    let hub = StreamHub::new();
    session.borrow_mut().remote.set_notifier(hub.clone());
    let client = hub.alloc_id();
    let rx = hub.register(client);
    let id = session.id;
    set_url(&mut session, HTML, "https://example.com/before");

    let mut pending: Vec<PendingAttach> = Vec::new();
    begin(
        &mut pending,
        &journal,
        id,
        &mut session.borrow_mut(),
        Target::Workspace(1),
        super::Requester {
            client,
            options: Default::default(),
        },
        &hub,
    );
    assert_eq!(pending.len(), 1, "attach waits for activation");
    assert_eq!(declare_viewer(&hub, client).len(), 1);

    std::fs::write(&file, "after").unwrap();
    set_url(&mut session, MARKDOWN, "<p>after</p>");
    set_url(&mut session, HTML, "https://example.com/after");
    poll(&mut pending, &mut journal, &mut [&mut session], &hub);
    assert!(pending.is_empty(), "live terminals are ready at once");

    let frames = controls(&rx);
    assert_eq!(
        frames.first().map(|frame| &frame["event"]),
        Some(&json!("attached_workspace")),
        "{frames:?}"
    );
    assert!(
        frames
            .iter()
            .all(|frame| frame["event"] != "markdown_changed"),
        "descriptor가 담은 변경은 따로 알리지 않는다: {frames:?}"
    );
    let (source, generation) = html_source(&mut session);
    assert!(source.to_string().contains("example.com/after"), "{source}");
    let html = html_row(&frames[0]);
    assert_eq!(
        html["source"], source,
        "descriptor는 마지막 HTML 출처를 담는다"
    );
    assert_eq!(html["source_generation"], generation);

    crate::remote::server::handle_markdown_content_request(
        &mut session.borrow_mut(),
        &Default::default(),
        &hub,
        client,
        7,
        MARKDOWN,
    );
    let reply = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("markdown content reply");
    let reply: serde_json::Value = serde_json::from_slice(&reply.payload).unwrap();
    assert_eq!(reply["event"], "markdown_content_result");
    assert_eq!(reply["source"], "after", "{reply}");

    set_url(&mut session, MARKDOWN, "<p>later</p>");
    let later = controls(&rx);
    assert_eq!(later.len(), 1, "{later:?}");
    assert_eq!(later[0]["event"], "markdown_changed");
    assert_eq!(later[0]["surface_id"], MARKDOWN);
}

/// GUI client는 descriptor를 받은 뒤에 HTML viewer 지원을 알린다. 그 전에 바뀐 출처는 descriptor에
/// 실리지 않고, 선언 뒤 이어지는 구조 delta가 바뀐 출처와 그때의 세대를 담는다.
#[test]
fn an_html_change_before_the_descriptor_arrives_after_the_viewer_declaration() {
    let _home = crate::test_support::IsolatedHome::new();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join_local("doc.md");
    std::fs::write(&file, "body").unwrap();
    let mut journal = JournalApplication::new(std::sync::Arc::new(|| {})).expect("journal");
    let (_state, mut session, _commands) = session_with_documents(&file);
    let hub = StreamHub::new();
    session.borrow_mut().remote.set_notifier(hub.clone());
    let client = hub.alloc_id();
    let rx = hub.register(client);
    let id = session.id;
    set_url(&mut session, HTML, "https://example.com/before");
    let (_, before) = html_source(&mut session);

    let mut pending: Vec<PendingAttach> = Vec::new();
    begin(
        &mut pending,
        &journal,
        id,
        &mut session.borrow_mut(),
        Target::Workspace(1),
        super::Requester {
            client,
            options: Default::default(),
        },
        &hub,
    );
    assert_eq!(pending.len(), 1, "attach waits for activation");
    set_url(&mut session, HTML, "https://example.com/after");
    let (source, generation) = html_source(&mut session);
    assert!(source.to_string().contains("example.com/after"), "{source}");
    assert_ne!(generation, before, "출처가 바뀌면 세대도 바뀐다");
    poll(&mut pending, &mut journal, &mut [&mut session], &hub);
    assert!(pending.is_empty(), "live terminals are ready at once");

    let frames = controls(&rx);
    assert_eq!(
        frames.first().map(|frame| &frame["event"]),
        Some(&json!("attached_workspace")),
        "{frames:?}"
    );
    let html = html_row(&frames[0]);
    assert_eq!(html["role"], "placeholder", "{html}");
    assert!(html.get("source").is_none(), "{html}");
    assert!(html.get("source_generation").is_none(), "{html}");
    session.borrow_mut().push_structure_changes();
    let idle = controls(&rx);
    assert!(
        idle.is_empty(),
        "선언 전에는 보낼 구조 변경이 없다: {idle:?}"
    );

    for (from, message) in declare_viewer(&hub, client) {
        session
            .borrow_mut()
            .handle_html_control(&hub, from, message);
    }
    session.borrow_mut().push_structure_changes();
    let frames = controls(&rx);
    let delta = frames
        .iter()
        .find(|frame| frame["event"] == "structural_delta")
        .unwrap_or_else(|| panic!("structural delta after the declaration: {frames:?}"));
    let html = html_row(delta);
    assert_eq!(html["role"], crate::remote::mirror_role::VIEWER, "{html}");
    assert_eq!(html["source"], source);
    assert_eq!(html["source_generation"], generation);
}
