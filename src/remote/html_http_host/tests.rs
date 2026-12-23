mod fixture;
mod reload;
use super::*;
use base64::Engine;
use fixture::Fixture;
use sha2::{Digest, Sha256};
use tasty_ipc::{
    html_http::{BodyIdentity, HttpReply},
    html_transfer::{CAPABILITY, HtmlRequest, VIEWER_CAPABILITY},
    stream::{StreamFrame, StreamTag},
    stream_hub::{SinkReceiver, StreamInbound},
};
/// Setup threads and their limit are process-wide: hosts of tests that run beside each other use up
/// the limit, and a host's drop cannot tell its own setup from theirs. One host exists at a time.
/// A failed test is reported by its own panic, so the next one ignores the poison.
static HOSTS: Mutex<()> = Mutex::new(());
fn id() -> TransferId {
    TransferId {
        epoch: 1,
        surface_id: 1,
        binding: 2,
        document: 3,
        request: 4,
        transfer: 5,
    }
}
fn identity(body: &[u8]) -> BodyIdentity {
    BodyIdentity {
        bytes: body.len() as u64,
        sha256: Sha256::digest(body).into(),
    }
}
/// HttpReply has no Debug; its wire form names the event and any failure reason.
fn describe(reply: &HttpReply) -> String {
    serde_json::to_string(reply).unwrap()
}
struct Host {
    session: Option<crate::runtime::engine::engine_session::EngineSession>,
    hub: StreamHub,
    rx: SinkReceiver,
    wake: Arc<std::sync::atomic::AtomicUsize>,
    /// Released after `drop` has seen this host's setup end.
    _only: std::sync::MutexGuard<'static, ()>,
}
impl Host {
    fn new(url: &str) -> Self {
        let only = HOSTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wake = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let notified = wake.clone();
        let mut session = crate::runtime::engine::engine_session::EngineSession::new(
            80,
            24,
            Arc::new(move || {
                notified.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }),
        )
        .unwrap();
        let surface = crate::plugin_bridge::remote_surface::RemoteSurface::new(
            1,
            "html",
            "com.tasty.html".into(),
            "fixture".into(),
        )
        .with_capabilities(
            crate::runtime::surfaces::surface_registry::KindCapabilities::fixture(
                "html",
                "com.tasty.html",
            ),
        );
        surface.set_webview_url(Some(url.into()), None, true);
        session.install_surface_object_in_new_leaf(1, Box::new(surface));
        session
            .live
            .occupancy
            .acquire_workspace(7, &[], &[1], 41)
            .unwrap();
        let hub = StreamHub::new();
        let rx = hub.register(41);
        let (tx, input) = mpsc::channel();
        let cap = HtmlRequest::HtmlCapabilities {
            capabilities: vec![
                CAPABILITY.into(),
                VIEWER_CAPABILITY.into(),
                wire::CAPABILITY.into(),
                wire::HTTPS_CAPABILITY.into(),
                wire::RELOAD_CAPABILITY.into(),
            ],
        };
        tx.send(StreamInbound::Frame {
            client_id: 41,
            frame: StreamFrame::new(StreamTag::Control, serde_json::to_vec(&cap).unwrap()),
        })
        .unwrap();
        session.remote.set_notifier(hub.clone());
        for (client, control) in hub.pump_inbound(&input).html_requests {
            session
                .borrow_mut()
                .handle_html_control(&hub, client, control);
        }
        Self {
            session: Some(session),
            hub,
            rx,
            wake,
            _only: only,
        }
    }
    fn begin(&self, url: &str, upload: &[u8]) -> HttpRequest {
        HttpRequest::Begin {
            id: id(),
            source_generation: 1,
            method: "POST".into(),
            logical_url: url.into(),
            headers: vec![],
            upload: identity(upload),
            allow_remote_content: false,
        }
    }
    fn send(&mut self, request: HttpRequest) {
        let (tx, input) = mpsc::channel();
        tx.send(StreamInbound::Frame {
            client_id: 41,
            frame: request.frame().unwrap(),
        })
        .unwrap();
        for (client, control) in self.hub.pump_inbound(&input).html_requests {
            self.session
                .as_mut()
                .unwrap()
                .borrow_mut()
                .handle_html_control(&self.hub, client, control);
        }
    }
    fn tick(&mut self) {
        self.session
            .as_mut()
            .unwrap()
            .borrow_mut()
            .poll_html_transfers();
    }
    #[track_caller]
    fn receive(&mut self) -> HttpReply {
        let until = std::time::Instant::now() + Duration::from_secs(10);
        let mut frame = None;
        // 원래 순서(tick → 읽기 → 기한 검사 → 1ms) 그대로, 기한 뒤 읽기는 tick 없이 이미 온 답만 꺼낸다.
        let held =
            tasty_utils::test_wait::holds_by_every(until, Duration::from_millis(1), |last| {
                if !last {
                    self.tick();
                }
                frame = self.rx.try_recv().ok();
                frame.is_some()
            });
        assert!(held, "host reply timeout");
        serde_json::from_slice(&frame.unwrap().payload).unwrap()
    }
    fn commit(&mut self, url: &str, upload: &[u8]) -> wire::ResponseId {
        self.send(self.begin(url, upload));
        let reply = self.receive();
        assert!(
            matches!(reply, HttpReply::UploadReady { offset: 0, .. }),
            "expected the upload window, got {}",
            describe(&reply)
        );
        if !upload.is_empty() {
            self.send(HttpRequest::Upload {
                id: id(),
                source_generation: 1,
                offset: 0,
                data_b64: base64::engine::general_purpose::STANDARD.encode(upload),
            });
            // The final upload consumes its window; Commit needs no further UploadReady.
        }
        self.send(HttpRequest::Commit {
            id: id(),
            source_generation: 1,
        });
        match self.receive() {
            HttpReply::Head { head } => head.id,
            other => panic!("expected head, got {}", describe(&other)),
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        drop(self.session.take());
        let until = std::time::Instant::now() + Duration::from_secs(10);
        assert!(
            tasty_utils::test_wait::holds_by(until, setup::reaped_for_tests),
            "owned runtime retirement"
        );
    }
}
#[test]
fn actual_host_preserves_binary_post_credit_rejection_and_exact_reuse() {
    let fixture = Fixture::new();
    let url = fixture.url();
    let mut host = Host::new(&url);
    let response = host.commit(&url, b"\0owned\xffPOST");
    let credit = HttpRequest::Credit {
        response,
        offset: 0,
        max_bytes: 16,
        allow_large: false,
    };
    host.send(credit.clone());
    host.send(credit);
    assert!(
        matches!(host.receive(),HttpReply::CommandRejected{response:Some(r),command:wire::CommandKind::Credit,code:wire::FailureCode::InProgress,..} if r==response)
    );
    let baseline = host.wake.load(std::sync::atomic::Ordering::Acquire);
    fixture.release();
    let until = std::time::Instant::now() + Duration::from_secs(5);
    assert!(
        tasty_utils::test_wait::holds_by(until, || host
            .wake
            .load(std::sync::atomic::Ordering::Acquire)
            != baseline),
        "backend event must wake the actual engine callback"
    );
    let HttpReply::Chunk {
        response: r,
        offset: 0,
        data_b64,
    } = host.receive()
    else {
        panic!("chunk")
    };
    assert_eq!(r, response);
    let body = wire::decode_chunk(&data_b64).unwrap();
    assert_eq!(body, b"owned body");
    host.send(HttpRequest::Credit {
        response,
        offset: body.len() as u64,
        max_bytes: 1,
        allow_large: false,
    });
    let HttpReply::Complete {
        encoded, decoded, ..
    } = host.receive()
    else {
        panic!("complete")
    };
    assert_eq!(encoded, identity(&body));
    assert_eq!(decoded, encoded);
    host.send(HttpRequest::Reuse { response });
    assert!(matches!(host.receive(),HttpReply::Head{head} if head.id==response));
    assert!(
        matches!(host.receive(),HttpReply::Complete{encoded:e,decoded:d,..}if e==encoded&&d==decoded)
    );
    assert_eq!(fixture.count(), 1);
    assert_eq!(fixture.upload(), b"\0owned\xffPOST");
    assert_stop_preserves_reuse(&mut host, &url, response);
    assert_eq!(fixture.count(), 1);
}
fn assert_stop_preserves_reuse(host: &mut Host, url: &str, response: wire::ResponseId) {
    host.send(HttpRequest::Stop {
        entry: id(),
        source_generation: 1,
    });
    let mut new = host.begin(url, &[]);
    if let HttpRequest::Begin { id, .. } = &mut new {
        id.request += 1;
        id.transfer += 1;
    }
    let next = new.id();
    host.send(new);
    assert!(matches!(
        host.receive(),
        HttpReply::CommandRejected {
            code: wire::FailureCode::Closed,
            ..
        }
    ));
    assert!(
        host.hub
            .admit_html_request(41, &host.hub.client_binding(41).unwrap(), next)
    );
    host.send(HttpRequest::Reuse { response });
    assert!(matches!(host.receive(), HttpReply::Head { .. }));
    assert!(matches!(host.receive(), HttpReply::Complete { .. }));
}
#[test]
fn wrong_workspace_source_and_missing_native_capability_never_admit_or_contact() {
    for mode in 0..3 {
        let fixture = Fixture::new();
        let url = fixture.url();
        let mut host = Host::new(&url);
        let mut request = host.begin(&url, &[]);
        if mode == 0 {
            let session = host.session.as_mut().unwrap();
            session.live.occupancy.force_detach_workspace(7);
            session
                .live
                .occupancy
                .acquire_workspace(8, &[], &[99], 41)
                .unwrap();
        }
        if mode == 1
            && let HttpRequest::Begin {
                source_generation, ..
            } = &mut request
        {
            *source_generation = 999;
        }
        if mode == 2 {
            let (tx, rx) = mpsc::channel();
            tx.send(StreamInbound::Frame {
                client_id: 41,
                frame: StreamFrame::new(
                    StreamTag::Control,
                    serde_json::to_vec(&HtmlRequest::HtmlCapabilities {
                        capabilities: vec![CAPABILITY.into(), wire::CAPABILITY.into()],
                    })
                    .unwrap(),
                ),
            })
            .unwrap();
            host.hub.pump_inbound(&rx);
        }
        host.send(request);
        assert!(matches!(host.receive(), HttpReply::CommandRejected { .. }));
        assert!(
            host.session
                .as_ref()
                .unwrap()
                .remote
                .host
                .html_http
                .documents
                .is_empty()
        );
        assert!(
            host.hub
                .admit_html_request(41, &host.hub.client_binding(41).unwrap(), id())
        );
        assert_eq!(fixture.count(), 0);
    }
}
#[test]
fn queued_positive_response_loses_actual_grant_membership_or_source_before_writer() {
    for mode in 0..3 {
        let fixture = Fixture::new();
        let url = fixture.url();
        let mut host = Host::new(&url);
        host.send(host.begin(&url, &[]));
        assert!(matches!(host.receive(), HttpReply::UploadReady { .. }));
        host.send(HttpRequest::Commit {
            id: id(),
            source_generation: 1,
        });
        let until = std::time::Instant::now() + Duration::from_secs(10);
        let mut frame = None;
        // 원래 순서(tick → 1ms 수신 → 기한 검사) 그대로, 기한 뒤 읽기는 tick 없이 이미 온 프레임만 꺼낸다.
        assert!(tasty_utils::test_wait::holds_by_every(
            until,
            Duration::ZERO,
            |last| {
                let wait = if last {
                    Duration::ZERO
                } else {
                    host.tick();
                    Duration::from_millis(1)
                };
                frame = host.rx.recv_held_timeout(wait).ok();
                frame.is_some()
            }
        ));
        let frame = frame.unwrap();
        assert!(frame.is_current());
        let reply: HttpReply = serde_json::from_slice(&frame.payload).unwrap();
        assert!(
            matches!(reply, HttpReply::Head { .. }),
            "expected head, got {}",
            describe(&reply)
        );
        let session = host.session.as_mut().unwrap();
        if mode == 0 {
            session
                .surface_object(1)
                .unwrap()
                .as_any()
                .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
                .unwrap()
                .set_webview_url(Some(format!("{url}changed")), None, true);
        }
        if mode == 1 {
            session.live.occupancy.force_detach_workspace(7);
        }
        if mode == 2 {
            session
                .live
                .occupancy
                .acquire_workspace(8, &[], &[], 42)
                .unwrap();
            assert!(!session.live.occupancy.add_workspace_member(8, 1, false));
            assert!(
                frame.is_current(),
                "rejected transfer keeps the original grant"
            );
            let departed = session
                .live
                .occupancy
                .remove_departed_members(7, &Default::default());
            assert!(departed.contains(&1));
            assert!(
                !frame.is_current(),
                "departure revokes a queued body before reattachment"
            );
            assert!(session.live.occupancy.add_workspace_member(8, 1, false));
        }
        assert!(
            !frame.is_current(),
            "queued body authority must end synchronously"
        );
        drop(frame);
        host.tick();
        assert!(
            host.session
                .as_ref()
                .unwrap()
                .remote
                .host
                .html_http
                .documents
                .is_empty()
        );
        fixture.release();
        assert_eq!(fixture.count(), 1);
    }
}

/// 저널 중단은 끝나지 않은 요청에만 실패를 한 번 보낸다. 보내기를 기다리는 완료 프레임은 그대로 나가고, 뒤따르는
/// 중지와 닫기는 다 받은 응답을 실패로 바꾸지 않는다.
#[test]
fn a_halt_ends_unfinished_requests_once_and_keeps_a_queued_completion() {
    let fixture = Fixture::new();
    let url = fixture.url();
    let mut host = Host::new(&url);
    let response = host.commit(&url, &[]);
    fixture.release();
    let credit = |offset, max_bytes| HttpRequest::Credit {
        response,
        offset,
        max_bytes,
        allow_large: false,
    };
    host.send(credit(0, 16));
    assert!(matches!(host.receive(), HttpReply::Chunk { .. }));
    host.send(credit(10, 1));
    let mut queued = None;
    let until = std::time::Instant::now() + Duration::from_secs(10);
    assert!(tasty_utils::test_wait::holds_by(until, || {
        host.tick();
        queued = host.rx.recv_held_timeout(Duration::ZERO).ok();
        queued.is_some()
    }));
    let queued = queued.unwrap();
    assert!(matches!(
        serde_json::from_slice(&queued.payload).unwrap(),
        HttpReply::Complete { .. }
    ));
    let mut next = host.begin(&url, &[]);
    if let HttpRequest::Begin { id, .. } = &mut next {
        id.request += 1;
        id.transfer += 1;
    }
    let next_id = next.id();
    host.send(next);
    for _ in 0..2 {
        let mut engine = host.session.as_mut().unwrap().borrow_mut();
        engine.fail_http_transfers(&host.hub, "halted\nhere");
    }
    let mut replies: Vec<HttpReply> = std::iter::from_fn(|| host.rx.try_recv().ok())
        .map(|frame| serde_json::from_slice(&frame.payload).unwrap())
        .collect();
    replies.retain(|reply| !matches!(reply, HttpReply::UploadReady { .. }));
    assert!(
        matches!(replies.as_slice(), [HttpReply::Failure { id, response: None, code: wire::FailureCode::Closed, reason, .. }] if *id == next_id && reason == "halted here"),
        "{:?}",
        replies.iter().map(describe).collect::<Vec<_>>()
    );
    assert!(
        queued.is_current(),
        "the finished response is still written"
    );
    for follow_up in [
        HttpRequest::Stop {
            entry: id(),
            source_generation: 1,
        },
        HttpRequest::Close {
            entry: id(),
            source_generation: 1,
        },
    ] {
        let control = tasty_ipc::stream_hub::HtmlControl::Http(follow_up);
        let kept = crate::remote::html_transfer::refuse_halted(&host.hub, 41, control, "halted");
        assert!(kept.is_none());
    }
    assert!(host.rx.try_recv().is_err(), "a follow-up has no answer");
    let mut engine = host.session.as_mut().unwrap().borrow_mut();
    engine.forget_http_transfers(41);
    assert!(engine.remote.host.html_http.documents.is_empty());
}

/// 받은 본문을 다시 달라는 요청은 중단 뒤에 새로 기다리므로 거절을 한 번 받는다.
#[test]
fn a_reuse_sent_after_a_halt_is_refused_once() {
    let hub = StreamHub::new();
    let rx = hub.register(41);
    let response = wire::ResponseId {
        request: id(),
        source_generation: 1,
        serial: 1,
    };
    let reuse = tasty_ipc::stream_hub::HtmlControl::Http(HttpRequest::Reuse { response });
    assert!(crate::remote::html_transfer::refuse_halted(&hub, 41, reuse, "halted").is_none());
    let answer = rx.try_recv().expect("a reuse is answered");
    assert!(
        matches!(serde_json::from_slice(&answer.payload).unwrap(), HttpReply::Failure { id: refused, code: wire::FailureCode::Closed, .. } if refused == id())
    );
    assert!(rx.try_recv().is_err(), "answered once");
}

/// 응답을 받던 요청의 실패에는 그 응답의 번호가 있고, 업스트림 작업은 끝난다.
#[test]
fn a_halt_ends_a_response_in_progress() {
    let fixture = Fixture::new();
    let url = fixture.url();
    let mut host = Host::new(&url);
    let expected = host.commit(&url, &[]);
    let mut engine = host.session.as_mut().unwrap().borrow_mut();
    engine.fail_http_transfers(&host.hub, "halted");
    assert!(
        matches!(host.receive(), HttpReply::Failure { response: Some(response), code: wire::FailureCode::Closed, .. } if response == expected)
    );
}

#[test]
fn rejected_document_replacement_preserves_the_accepted_post() {
    let fixture = Fixture::new();
    let url = fixture.url();
    let mut host = Host::new(&url);
    let response = host.commit(&url, &[]);
    let mut replacement = host.begin(&url, &[]);
    if let HttpRequest::Begin { id, .. } = &mut replacement {
        id.document += 1;
        // A new document cannot reuse either registration-scoped freshness cursor.
    }
    host.send(replacement);
    assert!(matches!(
        host.receive(),
        HttpReply::CommandRejected {
            code: wire::FailureCode::Stale,
            ..
        }
    ));
    assert!(
        host.session
            .as_ref()
            .unwrap()
            .remote
            .host
            .html_http
            .documents
            .contains_key(&key(41, id()))
    );
    host.send(HttpRequest::Credit {
        response,
        offset: 0,
        max_bytes: 16,
        allow_large: false,
    });
    fixture.release();
    assert!(
        matches!(host.receive(), HttpReply::Chunk { response: actual, .. } if actual == response)
    );
    assert_eq!(fixture.count(), 1);
}

#[test]
fn negotiated_html_descriptor_bytes() {
    let mut host = Host::new("https://example.org/page");
    let engine = host.session.as_mut().unwrap().borrow_mut();
    let mut entries = [serde_json::json!({"role":"placeholder","remote_id":1,"kind":"html"})];
    engine.as_ref().project_html_entry_roles(7, &mut entries);
    assert_eq!(
        entries[0].to_string(),
        r#"{"display_name":"fixture","kind":"html","plugin_id":"com.tasty.html","remote_id":1,"role":"html","source":{"kind":"http","url":"https://example.org/page"},"source_generation":1}"#
    );
}
