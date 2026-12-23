//! 중단 뒤 원격 client가 보내는 요청과 중단 전에 남긴 점유·버퍼의 표본. GUI와 헤드리스 시험이 같은 것을 쓴다.
use crate::app::App;
use crate::remote::server;
use crate::runtime::engine::engine_access::EngineMut;
use serde_json::{Value, json};
use tasty_ipc::html_http;
use tasty_ipc::html_transfer::{self, HtmlRequest, TransferId};
use tasty_ipc::stream::{StreamFrame, StreamTag};
use tasty_ipc::stream_hub::{SinkReceiver, StreamHub, StreamInbound};
use tasty_utils::local_path::LocalPathExt as _;

fn send(app: &App, message: StreamInbound) {
    app.stream_inbound_tx.send(message).expect("the host");
    app.stream_wake.notify();
}

fn control(app: &App, client_id: u32, message: &Value) {
    let payload = serde_json::to_vec(message).expect("control frame");
    let frame = StreamFrame::new(StreamTag::Control, payload);
    send(app, StreamInbound::Frame { client_id, frame });
}

fn received(frames: &SinkReceiver) -> Vec<Value> {
    std::iter::from_fn(|| frames.try_recv().ok())
        .filter_map(|frame| serde_json::from_slice(&frame.payload).ok())
        .collect()
}

/// 한 번의 답으로 끝나는 전송과 조회.
pub(crate) struct Queries {
    attached: SinkReceiver,
    bulk: SinkReceiver,
    id: TransferId,
}

impl Queries {
    pub(crate) fn send(app: &App) -> Self {
        let hub = app.stream_hub.clone();
        let [client, bulk_client] = [(); 2].map(|()| hub.alloc_id());
        let [attached, bulk] = [client, bulk_client].map(|id| hub.register(id));
        hub.register_bulk(bulk_client, 1, client);
        assert!(hub.enable_input_receipt(client));
        let id = TransferId {
            epoch: 1,
            surface_id: 101,
            binding: 2,
            document: 3,
            request: 4,
            transfer: 5,
        };
        let value = |request: &HtmlRequest| serde_json::to_value(request).expect("request");
        let instance = tasty_ipc::instance::instance_id();
        let begin = html_http::HttpRequest::Begin {
            id,
            source_generation: 7,
            method: "GET".into(),
            logical_url: "http://127.0.0.1:9/".into(),
            headers: vec![],
            upload: html_http::BodyIdentity {
                bytes: 0,
                sha256: [0; 32],
            },
            allow_remote_content: false,
        };
        let stop = html_http::HttpRequest::Stop {
            entry: id,
            source_generation: 7,
        };
        let capabilities = vec![
            html_transfer::CAPABILITY.into(),
            html_http::CAPABILITY.into(),
        ];
        for message in [
            json!({"event": "receipted_paste", "epoch": 8, "sequence": 9, "surface_id": 101,
                "target_token": 1, "path": "/tmp/shot.png"}),
            value(&HtmlRequest::HtmlCapabilities { capabilities }),
            value(&HtmlRequest::HtmlEntryRequest { id }),
            value(&HtmlRequest::HtmlCancel { id }),
            serde_json::to_value(begin).expect("request"),
            serde_json::to_value(stop).expect("request"),
            json!({"event": "graph_hop_request", "request_id": 10, "instance": instance,
                "depth": 0, "query": {"op": "tree", "surface": 101, "full_tree": false}}),
            json!({"event": "graph_workflow_request", "request_id": 11, "instance": instance,
                "workspace": 1}),
        ] {
            control(app, client, &message);
        }
        let commit = json!({"event": "bulk_commit", "transfer_id": 12});
        control(app, bulk_client, &commit);
        Self { attached, bulk, id }
    }

    /// 요청마다 거절이 정확히 한 번 왔는지 본다.
    pub(crate) fn assert_refused(&self, refusal: &str) {
        let id = serde_json::to_value(self.id).expect("id");
        let instance = tasty_ipc::instance::instance_id();
        assert_eq!(
            received(&self.bulk),
            [
                json!({"event": "bulk_result", "transfer_id": 12, "ok": false,
                "reason": refusal})
            ],
            "bulk"
        );
        assert_eq!(
            received(&self.attached),
            [
                json!({"event": "input_receipt", "epoch": 8, "sequence": 9, "accepted": false,
                    "reason": "input_closed"}),
                json!({"event": "html_failure", "id": id, "reason": refusal}),
                json!({"event": "html_http_failure", "id": id, "source_generation": 7,
                    "response": null, "code": "closed", "reason": refusal}),
                json!({"event": "graph_hop_result", "request_id": 10, "instance": instance,
                    "result": {"Err": "refused"}}),
                json!({"event": "graph_workflow_result", "request_id": 11, "instance": instance,
                    "result": {"Err": "refused"}}),
            ]
        );
    }
}

/// 중단 전에 workspace를 점유하고 업로드를 절반 올린 원격 client.
pub(crate) struct Uploader {
    client: u32,
    bulk: u32,
    workspace: u32,
    _frames: [SinkReceiver; 2],
}

/// commit을 보낼 업로드와 보내지 않을 업로드.
const COMMITTED: u64 = 1;
const LEFT: u64 = 2;

impl Uploader {
    pub(crate) fn attach(engine: &mut EngineMut<'_>, hub: &StreamHub) -> Self {
        let workspace = engine.local_workspaces()[0].id;
        let surfaces = engine.local_workspaces()[0].all_surface_ids();
        let [client, bulk] = [(); 2].map(|()| hub.alloc_id());
        let frames = [client, bulk].map(|id| hub.register(id));
        hub.register_bulk(bulk, workspace, client);
        let occupancy = &mut engine.live.occupancy;
        let lock = occupancy
            .acquire_workspace(workspace, &surfaces, &surfaces, client)
            .expect("the workspace is free");
        occupancy.set_attachment_ready(client, lock.granted_seq, true);
        let now = std::time::Instant::now();
        for id in [COMMITTED, LEFT] {
            server::append_capture_upload(engine, hub, client, id, b"x", now);
            server::begin_bulk_transfer(
                engine,
                &Default::default(),
                hub,
                bulk,
                id,
                "a.png".into(),
                1,
            );
            let added = server::append_bulk_transfer(engine, hub, bulk, id, 0, b"x");
            assert!(added, "the transfer is registered");
        }
        Self {
            client,
            bulk,
            workspace,
            _frames: frames,
        }
    }

    pub(crate) fn commit(&self, app: &App) {
        let capture = json!({"event": "capture_commit", "upload_id": COMMITTED, "file_name": "a"});
        control(app, self.client, &capture);
        let bulk = json!({"event": "bulk_commit", "transfer_id": COMMITTED});
        control(app, self.bulk, &bulk);
    }

    pub(crate) fn disconnect(&self, app: &App) {
        for client_id in [self.client, self.bulk] {
            send(app, StreamInbound::Disconnected { client_id });
        }
    }

    /// 거절한 업로드의 버퍼만 회수했다. 점유와 다른 업로드는 연결이 살아 있는 동안 남는다.
    pub(crate) fn assert_commits_released(&self, engine: &mut EngineMut<'_>) {
        let host = &mut engine.remote.host;
        let capture = host.capture_uploads.take(self.client, COMMITTED);
        assert!(capture.is_none(), "the refused capture keeps its buffer");
        let bulk = host.bulk_transfers.take(self.bulk, COMMITTED);
        assert!(bulk.is_none(), "the refused transfer keeps its buffer");
        let holder = engine.live.occupancy.workspace_holder(self.workspace);
        assert_eq!(holder, Some(self.client));
    }

    pub(crate) fn assert_released(&self, engine: &mut EngineMut<'_>) {
        let holder = engine.live.occupancy.workspace_holder(self.workspace);
        assert_eq!(holder, None, "a gone client keeps the workspace");
        let host = &mut engine.remote.host;
        assert!(host.capture_uploads.take(self.client, LEFT).is_none());
        assert!(host.bulk_transfers.take(self.bulk, LEFT).is_none());
    }
}

/// 중단 전에 HTTP 문서 하나와 파일 문서 둘을 연 원격 화면.
pub(crate) struct Viewer {
    client: u32,
    frames: SinkReceiver,
    http: html_http::HttpRequest,
    read: TransferId,
    cancelled: TransferId,
    _dir: tempfile::TempDir,
}

impl Viewer {
    pub(crate) fn open(engine: &mut EngineMut<'_>, hub: &StreamHub) -> Self {
        const WORKSPACE: u32 = 9000;
        const SURFACES: [u32; 3] = [9001, 9002, 9003];
        const URL: &str = "http://127.0.0.1:9/";
        let dir = tempfile::tempdir().expect("tempdir");
        let page = dir.path().join_local("page.html");
        std::fs::write(&page, b"page").expect("page");
        let page = reqwest::Url::from_file_path(&page).expect("an absolute path");
        let page = page.as_str();
        for (surface, url) in SURFACES.into_iter().zip([URL, page, page]) {
            let capabilities = crate::runtime::surfaces::surface_registry::KindCapabilities {
                address_band: true,
                remote_http_serve: true,
                ..Default::default()
            };
            let html = crate::plugin_bridge::remote_surface::RemoteSurface::new(
                surface,
                "html",
                "com.test.page".into(),
                "page".into(),
            )
            .with_capabilities(capabilities);
            html.set_webview_url(Some(url.into()), None, true);
            engine.install_surface_object_in_new_leaf(surface, Box::new(html));
        }
        let client = hub.alloc_id();
        let frames = hub.register(client);
        let occupancy = &mut engine.live.occupancy;
        let lock = occupancy
            .acquire_workspace(WORKSPACE, &[], &SURFACES, client)
            .expect("the workspace is free");
        occupancy.set_attachment_ready(client, lock.granted_seq, true);
        let [http, read, cancelled] = [0, 1, 2].map(|index| TransferId {
            epoch: 1,
            surface_id: SURFACES[index],
            binding: 1,
            document: 1,
            request: index as u64 + 1,
            transfer: index as u64 + 1,
        });
        let http = html_http::HttpRequest::Begin {
            id: http,
            source_generation: 1,
            method: "GET".into(),
            logical_url: URL.into(),
            headers: vec![],
            upload: html_http::BodyIdentity {
                bytes: 0,
                sha256: [0; 32],
            },
            allow_remote_content: false,
        };
        let capabilities = vec![
            html_transfer::CAPABILITY.into(),
            html_transfer::VIEWER_CAPABILITY.into(),
            html_http::CAPABILITY.into(),
        ];
        let (tx, inbound) = std::sync::mpsc::channel();
        for message in [
            serde_json::to_value(HtmlRequest::HtmlCapabilities { capabilities }),
            serde_json::to_value(&http),
            serde_json::to_value(HtmlRequest::HtmlEntryRequest { id: read }),
            serde_json::to_value(HtmlRequest::HtmlEntryRequest { id: cancelled }),
        ] {
            let payload = serde_json::to_vec(&message.expect("request")).expect("frame");
            let frame = StreamFrame::new(StreamTag::Control, payload);
            let client_id = client;
            tx.send(StreamInbound::Frame { client_id, frame })
                .expect("the hub");
        }
        for (client, message) in hub.pump_inbound(&inbound).html_requests {
            engine.handle_html_control(hub, client, message);
        }
        // 두 파일 문서가 첫 읽기를 기다릴 때까지 간다.
        let mut opened = 0;
        while opened < 2 {
            let frame = frames
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("the pages open");
            let reply: Value = serde_json::from_slice(&frame.payload).expect("json");
            match reply["event"].as_str() {
                Some("html_metadata") => opened += 1,
                Some("html_http_upload_ready") => {}
                _ => panic!("the pages open: {reply}"),
            }
        }
        Self {
            client,
            frames,
            http,
            read,
            cancelled,
            _dir: dir,
        }
    }

    /// 중단을 모르는 원격 화면이 이어서 보내는 명령.
    pub(crate) fn continue_after_halt(&self, app: &App) {
        let entry = self.http.id();
        let source_generation = self.http.source_generation();
        let read = HtmlRequest::HtmlRead {
            id: self.read,
            offset: 0,
            allow: false,
        };
        let cancel = |id| HtmlRequest::HtmlCancel { id };
        for message in [
            serde_json::to_value(&read),
            serde_json::to_value(&read),
            serde_json::to_value(cancel(self.read)),
            serde_json::to_value(cancel(self.cancelled)),
            serde_json::to_value(html_http::HttpRequest::Commit {
                id: entry,
                source_generation,
            }),
            serde_json::to_value(html_http::HttpRequest::Stop {
                entry,
                source_generation,
            }),
            serde_json::to_value(html_http::HttpRequest::Close {
                entry,
                source_generation,
            }),
        ] {
            control(app, self.client, &message.expect("request"));
        }
    }

    /// 접수한 HTTP 요청이 실패를 한 번 받았다.
    pub(crate) fn assert_http_ended(&self, refusal: &str) {
        let mut replies = received(&self.frames);
        replies.retain(|reply| reply["event"] != "html_http_upload_ready");
        assert_eq!(
            replies,
            [
                json!({"event": "html_http_failure", "id": self.http.id(), "source_generation": 1,
                "response": null, "code": "closed", "reason": refusal})
            ],
            "the accepted request"
        );
    }

    /// 내용을 기다리던 파일 문서만 실패를 한 번 받았다.
    pub(crate) fn assert_read_ended(&self, refusal: &str) {
        assert_eq!(
            received(&self.frames),
            [json!({"event": "html_failure", "id": self.read, "reason": refusal})],
            "the opened pages"
        );
    }
}

/// 앞 조회가 끝나지 않아 시작하지 못한 조회 하나와 그 연결.
pub(crate) struct WaitingQuery {
    client: u32,
    _frames: SinkReceiver,
    _earlier: crate::remote::host_jobs::Hold,
    /// 기다리는 조회가 송신 쪽을 쥔다. 버려지면 끊긴다.
    held: std::sync::mpsc::Receiver<()>,
}

impl WaitingQuery {
    pub(crate) fn new(app: &App) -> Self {
        let hub = &app.stream_hub;
        let client = hub.alloc_id();
        let frames = hub.register(client);
        let earlier = app.host_jobs.hold_queries(client);
        let (kept, held) = std::sync::mpsc::channel::<()>();
        let work = move || {
            drop(kept);
            Ok(())
        };
        app.host_jobs.query(hub, client, work, |_, _| {});
        assert_eq!(held.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
        Self {
            client,
            _frames: frames,
            _earlier: earlier,
            held,
        }
    }

    pub(crate) fn disconnect(&self, app: &App) {
        app.stream_hub.unregister(self.client);
        let client_id = self.client;
        send(app, StreamInbound::Disconnected { client_id });
    }

    pub(crate) fn assert_dropped(&self) {
        let gone = Err(std::sync::mpsc::TryRecvError::Disconnected);
        assert_eq!(self.held.try_recv(), gone, "the query still waits");
    }
}
