//! Compare bytes leaving the server, independently of client decode defaults.
use super::*;
use crate::remote::host_jobs::HostJobs;
use tasty_ipc::stream_hub::{GitQueryKind, SinkReceiver};

fn control(sink: &SinkReceiver, expected: &str) {
    // 조회의 거절은 worker가 보내므로 도착을 기다린다.
    let frame = sink
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("server must send a reply");
    assert_eq!(frame.tag, StreamTag::Control);
    assert_eq!(std::str::from_utf8(&frame.payload).unwrap(), expected);
}

#[test]
fn rejection_sends_the_reason_and_nullable_holder_before_detach() {
    let hub = StreamHub::new();
    for (reason, holder, bytes) in [
        (
            "workspace_not_found",
            None,
            r#"{"event":"attach_error","holder":null,"reason":"workspace_not_found"}"#,
        ),
        (
            "already_attached",
            Some(41),
            r#"{"event":"attach_error","holder":41,"reason":"already_attached"}"#,
        ),
    ] {
        let client = hub.alloc_id();
        let sink = hub.register(client);
        reject_attach(&hub, client, reason, holder);
        control(&sink, bytes);
        let last = sink.try_recv().unwrap();
        assert_eq!(last.tag, StreamTag::Detach);
        assert!(last.payload.is_empty() && sink.try_recv().is_err());
    }
}

#[test]
fn descriptor_precedes_the_initial_terminal_snapshot() {
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    let workspace = engine.workspace_at(0).unwrap();
    let (ws, sid) = (workspace.id, workspace.all_surface_ids()[0]);
    let mut term = tasty_terminal::Terminal::new_detached(20, 4);
    term.feed_bytes(b"snapshot");
    engine.runtime.terminals.insert(sid, term, None);
    let hub = StreamHub::new();
    let client = hub.alloc_id();
    let sink = hub.register(client);
    assert!(engine.attach_workspace_for_stream(ws, client, &hub));
    let first = sink.try_recv().unwrap();
    assert_eq!(first.tag, StreamTag::Control);
    let body: serde_json::Value = serde_json::from_slice(&first.payload).unwrap();
    assert_eq!(body["event"], "attached_workspace");
    assert_eq!(body["workspace_id"], ws);
    assert_eq!(body["surfaces"][0]["remote_id"], sid);
    assert_eq!(body["surfaces"][0]["role"], "terminal");
    let second = sink.try_recv().unwrap();
    assert_eq!(second.tag, StreamTag::Data);
    let (target, bytes) = tasty_ipc::stream::decode_mux(&second.payload).unwrap();
    assert_eq!(target, sid);
    assert!(bytes.windows(8).any(|s| s == b"snapshot"));
}

#[test]
fn control_rejections_preserve_their_wire_bytes() {
    let mut session = crate::state::tests::test_state().1;
    let mut engine = session.borrow_mut();
    let hub = StreamHub::new();
    let id = hub.alloc_id();
    let sink = hub.register(id);
    let jobs = HostJobs::default();
    attach_resize::finish_resize_request(&hub, id, 3, 91, 43, None);
    control(
        &sink,
        r#"{"event":"resize_rejected","surface_id":3,"cols":91,"rows":43}"#,
    );
    content_queries::handle_list_dir_request(&mut engine, &jobs, &hub, id, 5, ".");
    control(
        &sink,
        r#"{"event":"list_dir_result","ok":false,"reason":"client does not hold a workspace attach","request_id":5}"#,
    );
    content_queries::handle_git_query_request(
        &mut engine,
        &jobs,
        &hub,
        id,
        6,
        3,
        GitQueryKind::Snapshot,
        None,
        None,
    );
    control(
        &sink,
        r#"{"event":"git_query_result","kind":"snapshot","ok":false,"reason":"client does not hold a workspace attach","request_id":6}"#,
    );
    content_queries::handle_markdown_content_request(&mut engine, &jobs, &hub, id, 7, 3);
    control(
        &sink,
        r#"{"event":"markdown_content_result","ok":false,"reason":"client does not hold a workspace attach","request_id":7,"surface_id":3}"#,
    );
    let failed = capture_result_payload(8, Err("full".to_owned()));
    assert_eq!(
        serde_json::to_string(&failed).unwrap(),
        r#"{"event":"capture_result","ok":false,"reason":"full","upload_id":8}"#
    );
}

#[test]
fn role_descriptor_bytes() {
    let (mut session, idx) = mesh_descriptor_display_name_tests::engine_with_mesh_surface(
        "image",
        "org.fixture.image",
        "screenshot.png",
    );
    let engine = session.borrow_mut();
    let (sender, _receiver) = std::sync::mpsc::channel();
    let decl = serde_json::json!({"kind":"markdown","display_name_i18n_key":"surface.kind.markdown","rendering":"webview","mirror_content":true});
    crate::plugin_bridge::remote_kind::register_remote_kind(
        &engine.runtime.surface_registry,
        "org.fixture.markdown",
        &serde_json::from_value(decl).unwrap(),
        sender,
    );
    let class = AttachSurfaceClass {
        terminals: vec![1],
        mesh_candidates: vec![(100, "image".into(), "org.fixture.image".into())],
        explorers: vec![(3, "root".into())],
        content_candidates: vec![(
            4,
            "markdown".into(),
            "org.fixture.markdown".into(),
            Some("file.md".into()),
        )],
        non_terminals: vec![5],
    };
    let (_, surfaces) = engine.build_workspace_tree_surfaces(idx, &class);
    assert_eq!(
        serde_json::to_string(&surfaces).unwrap(),
        concat!(
            r#"[{"cols":80,"remote_id":1,"role":"terminal","rows":24},"#,
            r#"{"bed_focus":true,"display_name":"screenshot.png","kind":"image","plugin_id":"org.fixture.image","remote_id":100,"role":"mesh"},"#,
            r#"{"remote_id":3,"role":"explorer","root":"root"},"#,
            r#"{"display_name":"markdown","file":"file.md","kind":"markdown","remote_id":4,"role":"markdown"},"#,
            r#"{"kind":"unknown","remote_id":5,"role":"placeholder"}]"#,
        )
    );
}

/// 첫 Control 전에 풀린 점유는 `force_detached`가 아니라 `attach_error`로 끝난다. 사유 바이트를 고정한다.
#[test]
fn a_release_before_the_first_control_queues_an_attach_error_before_detach() {
    for (reason, refusal) in [
        (
            "force_detach_workspace",
            r#"{"event":"attach_error","holder":null,"reason":"force_detached"}"#,
        ),
        (
            "force_detach",
            r#"{"event":"attach_error","holder":null,"reason":"force_detached"}"#,
        ),
        (
            "workspace_gone",
            r#"{"event":"attach_error","holder":null,"reason":"workspace_not_found"}"#,
        ),
    ] {
        let mut session = crate::state::tests::test_state().1;
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let sink = hub.register(client);
        session.remote.set_notifier(hub);
        assert!(session.remote.notify_detached(client, reason, false));
        control(&sink, refusal);
        let end = sink.try_recv().unwrap();
        assert_eq!(end.tag, StreamTag::Detach);
        assert!(end.payload.is_empty() && sink.try_recv().is_err());
    }
}

#[test]
fn forced_release_queues_reason_before_detach() {
    let mut session = crate::state::tests::test_state().1;
    let hub = StreamHub::new();
    let client = hub.alloc_id();
    let sink = hub.register(client);
    session.remote.set_notifier(hub);
    assert!(
        session
            .remote
            .notify_detached(client, "workspace_gone", true)
    );
    control(
        &sink,
        r#"{"event":"force_detached","reason":"workspace_gone"}"#,
    );
    let end = sink.try_recv().unwrap();
    assert_eq!(end.tag, StreamTag::Detach);
    assert!(end.payload.is_empty() && sink.try_recv().is_err());
}
