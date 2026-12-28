//! stream.open 연결의 handshake v2 수락: 정상 attach, 거절 뒤 등록·점유 요청 0, 연결별 시간 제한, 요청 채널.

use std::sync::Arc;
use std::sync::mpsc;

use super::*;
use tasty_ipc::connection_record::ConnectionToken;
use tasty_ipc::remote_link::{AttachTarget, AttemptCancel};
use tasty_ipc::remote_link::{
    DialConfig, HandshakeError, LinkTimeouts, RejectReason, loopback_endpoint,
};
use tasty_ipc::stream_hub::{StreamHub, StreamInbound};

const WAIT: Duration = Duration::from_secs(10);

struct Server {
    ctx: StreamContext,
    inbound: mpsc::Receiver<StreamInbound>,
    /// 요청 채널이 주 스레드에 넣는 IPC 명령 큐. 시험이 가짜 주 스레드로 꺼낸다.
    commands: (mpsc::Sender<IpcCommand>, mpsc::Receiver<IpcCommand>),
    admission: Arc<CommandAdmission>,
    token: ConnectionToken,
    remote: Option<stream_accept::RemoteAccept>,
    listener: std::net::TcpListener,
    _key_dir: tempfile::TempDir,
}

fn server() -> Server {
    let (inbound_tx, inbound) = mpsc::channel();
    let ctx = StreamContext {
        hub: StreamHub::new(),
        inbound_tx,
        waker: Arc::new(|| {}),
        heartbeat_timeout: Default::default(),
    };
    let key_dir = tempfile::tempdir().expect("key dir");
    let key = remote_link::device_key_in(key_dir.path()).expect("key");
    let token = ConnectionToken::issue().expect("token");
    let remote = Some(stream_accept::RemoteAccept::new(
        key,
        token.clone(),
        ctx.hub.clone(),
    ));
    Server {
        ctx,
        inbound,
        commands: mpsc::channel(),
        admission: CommandAdmission::new(QueueLimits::DEFAULT),
        token,
        remote,
        listener: std::net::TcpListener::bind("127.0.0.1:0").expect("bind"),
        _key_dir: key_dir,
    }
}

impl Server {
    fn port(&self) -> u16 {
        self.listener.local_addr().expect("addr").port()
    }

    /// 연결 하나를 받아 첫 줄을 읽고 stream.open 분기를 연결 스레드에서 돌린다.
    fn serve_one(&self) -> thread::JoinHandle<()> {
        let (server, peer) = self.listener.accept().expect("accept");
        let side = StreamSide {
            local_token: super::test_token(),
            ctx: self.ctx.clone(),
            remote: self.remote.clone(),
        };
        let queue = CommandQueue {
            tx: self.commands.0.clone(),
            admission: self.admission.clone(),
        };
        thread::spawn(move || {
            let mut reader = BufReader::new(server.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("first line");
            TcpIpcServer::handle_stream_connection(
                reader,
                server,
                &line,
                side,
                (&queue, &None),
                Some(peer),
            );
        })
    }

    /// 거는 쪽과 함께 연결 하나를 돌린다.
    fn dial<T: Send + 'static>(
        &self,
        dial: impl FnOnce(u16, ConnectionToken) -> T + Send + 'static,
    ) -> (T, thread::JoinHandle<()>) {
        let port = self.port();
        let token = self.token.clone();
        let client = thread::spawn(move || dial(port, token));
        let served = self.serve_one();
        (client.join().expect("client"), served)
    }
}

/// 같은 프로세스의 받는 쪽과 인스턴스 ID가 다른 거는 쪽. 읽기 제한이 길고 Ping이 드물어 받는 쪽의
/// 읽기 제한만 연결을 끝낸다.
fn quiet_dialer() -> (tempfile::TempDir, DialConfig) {
    let dir = tempfile::tempdir().expect("key dir");
    let key = remote_link::device_key_in(dir.path()).expect("key");
    let long = Duration::from_secs(600);
    let config = DialConfig::new(key, "another-instance")
        .expect("id")
        .with_timeouts(
            LinkTimeouts::new()
                .with_read_timeout(long)
                .with_write_timeout(long)
                .with_heartbeat_interval(long),
        );
    (dir, config)
}

fn dial(
    port: u16,
    token: ConnectionToken,
    target: AttachTarget,
) -> Result<remote_link::Link, remote_link::LinkError> {
    let (_dir, config) = quiet_dialer();
    remote_link::dial_link(
        &loopback_endpoint(port, token, remote_link::LOCAL_CONNECT_TIMEOUT),
        &config,
        target,
        &AttemptCancel::new(),
    )
}

/// 링크가 `within` 안에 끝나는지. 끝나지 않으면 읽는 스레드는 링크와 함께 남는다(시험 끝에 정리).
fn ends_within(link: &mut remote_link::Link, within: Duration) -> bool {
    let (mut reader, _writer) = link.take_ordered().expect("ordered");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ended = tx.send(reader.read_frame().is_err());
    });
    rx.recv_timeout(within).unwrap_or(false)
}

#[test]
fn a_workspace_attach_registers_and_asks_the_main_loop_after_the_ack() {
    let server = server();
    let (link, _served) = server.dial(|port, token| dial(port, token, AttachTarget::Workspace(7)));
    let link = link.expect("attach");
    let client_id = link.client_id().expect("client id");
    match server.inbound.recv_timeout(WAIT).expect("inbound") {
        StreamInbound::AttachWorkspaceRequest {
            client_id: asked,
            target_workspace_id: 7,
            ..
        } => assert_eq!(asked, client_id),
        _ => panic!("the main loop was not asked to attach workspace 7"),
    }
    assert_eq!(server.ctx.hub.client_count(), 1);
}

/// 거절된 handshake는 StreamHub 등록도 점유 요청도 남기지 않는다. 같은 받는 쪽에 맞는 토큰과
/// 대상 하나로 건 양성 대조는 등록된다.
#[test]
fn refused_handshakes_leave_no_registration_and_no_attach_request() {
    let server = server();
    let wrong = ConnectionToken::issue().expect("token");
    let (refused, served) =
        server.dial(move |port, _| dial(port, wrong, AttachTarget::Workspace(7)));
    served.join().expect("served");
    let error = refused.expect_err("a wrong token");
    assert!(
        matches!(
            error.handshake_error(),
            HandshakeError::Rejected {
                reason: RejectReason::TokenInvalid,
                ..
            }
        ),
        "{error}"
    );

    let (conflicting, served) = server.dial(|port, token| {
        let (_dir, config) = quiet_dialer();
        let endpoint = loopback_endpoint(port, token, remote_link::LOCAL_CONNECT_TIMEOUT);
        let channel = endpoint
            .connect_more(&AttemptCancel::new())
            .expect("channel");
        remote_link::dial_handshake(
            remote_link::Connection { channel, endpoint },
            &config,
            remote_link::Holder::Dialer,
            Some(r#"{"target":1,"target_workspace":7}"#),
            &AttemptCancel::new(),
        )
        .map(drop)
    });
    served.join().expect("served");
    match conflicting.expect_err("two targets") {
        HandshakeError::Rejected {
            reason: RejectReason::Domain,
            ext: Some(ext),
            ..
        } => assert_eq!(
            remote_link::domain_code(&ext).as_deref(),
            Some(remote_link::CONFLICTING_TARGETS)
        ),
        other => panic!("not a domain refusal: {other}"),
    }

    assert_eq!(server.ctx.hub.client_count(), 0);
    assert!(server.inbound.try_recv().is_err());

    let (accepted, _served) =
        server.dial(|port, token| dial(port, token, AttachTarget::Workspace(7)));
    let _link = accepted.expect("the right token and one target");
    assert!(server.inbound.recv_timeout(WAIT).is_ok());
    assert_eq!(server.ctx.hub.client_count(), 1);
}

/// proto 1 client(옛 판)는 `legacy_protocol`로 거절된다. 옛 client는 ACK의 `error`를 그대로 보인다.
#[test]
fn a_proto_1_client_is_refused_as_legacy() {
    let server = server();
    let (ack, served) = server.dial(|port, _| {
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let open = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "stream.open",
            "params": {"proto": 1, "target_workspace": 7},
            "id": 1,
        });
        writeln!(client, "{open}").expect("write");
        client.set_read_timeout(Some(WAIT)).expect("timeout");
        let frame = stream::read_frame(&mut client).expect("ack");
        serde_json::from_slice::<serde_json::Value>(&frame.payload).expect("json")
    });
    served.join().expect("served");
    assert_eq!(ack["ok"], false);
    assert_eq!(ack["reason"], "legacy_protocol");
    assert_eq!(ack["error"], remote_link::LEGACY_PROTOCOL_ERROR);
    assert_eq!(server.ctx.hub.client_count(), 0);
    assert!(server.inbound.try_recv().is_err());
}

/// 끝 줄바꿈(`ending`)까지 `total` 바이트인 stream.open 첫 줄을 보내고 받은 ACK의 거절 사유를 돌려준다.
/// 줄은 토큰 없이 보내므로 길이 상한을 통과하면 `token_missing`으로 거절된다.
fn refusal_of_a_line(server: &Server, total: usize, ending: &'static str) -> String {
    let base = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "stream.open",
        "params": {"proto": 2, "pad": ""},
    })
    .to_string();
    let pad = total - base.len() - ending.len();
    let line = base.replace(r#""pad":"""#, &format!(r#""pad":"{}""#, "x".repeat(pad))) + ending;
    assert_eq!(line.len(), total);
    let (ack, served) = server.dial(move |port, _| {
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
        client.write_all(line.as_bytes()).expect("write");
        client.set_read_timeout(Some(WAIT)).expect("timeout");
        let frame = stream::read_frame(&mut client).expect("ack");
        serde_json::from_slice::<serde_json::Value>(&frame.payload).expect("json")
    });
    served.join().expect("served");
    ack["reason"].as_str().expect("a refusal reason").to_owned()
}

/// handshake 첫 줄 상한은 받은 줄의 실제 길이(끝 LF와 그 앞 CR 포함)로 잰다. 상한과 같은 줄은 길이 검사를
/// 지나 토큰 검사에서 거절되고, 한 바이트 넘는 줄은 CR이 있든 없든 `malformed`로 거절된다.
#[test]
fn the_first_line_limit_counts_the_bytes_received() {
    let server = server();
    let max = remote_link::MAX_HANDSHAKE_LINE;
    for ending in ["\n", "\r\n"] {
        assert_eq!(
            refusal_of_a_line(&server, max, ending),
            "token_missing",
            "a line of exactly the limit with {ending:?}"
        );
        assert_eq!(
            refusal_of_a_line(&server, max + 1, ending),
            "malformed",
            "a line one byte over the limit with {ending:?}"
        );
    }
    assert_eq!(server.ctx.hub.client_count(), 0);
}

fn dial_request_on(
    port: u16,
    token: ConnectionToken,
    config: &DialConfig,
) -> Result<remote_link::RequestClient, HandshakeError> {
    let endpoint = loopback_endpoint(port, token, remote_link::LOCAL_CONNECT_TIMEOUT);
    let channel = endpoint
        .connect_more(&AttemptCancel::new())
        .expect("channel");
    remote_link::dial_request(
        remote_link::Connection { channel, endpoint },
        config,
        &AttemptCancel::new(),
    )
}

/// Given 레코드 토큰으로 연 요청 채널 When `workspace.overview`를 부르면 Then 받는 쪽은 `net.request`를
/// 광고하고, 요청은 봉투 필드 없이 id와 연결 기한을 단 채 IPC 명령 큐로 가며, 주 스레드의 결과가 그대로
/// 돌아온다. 허용 목록 밖의 이름은 한 프레임에 가까운 길이여도 정수 −32601로 오고 큐에 닿지 않는다.
/// attach 등록은 없다. 이 시험은 큐까지만 보고 GUI 목록 경로는 실행하지 않는다.
#[test]
fn a_request_channel_reaches_the_command_queue_with_workspace_overview() {
    let server = server();
    let (client, served) = server.dial(|port, token| {
        let (dir, config) = quiet_dialer();
        (dial_request_on(port, token, &config), dir)
    });
    let (client, _dir) = (client.0.expect("a request channel"), client.1);
    assert!(
        client
            .peer()
            .caps()
            .iter()
            .any(|cap| cap == remote_link::NET_REQUEST_CAPABILITY),
        "caps: {:?}",
        client.peer().caps()
    );
    let result = serde_json::json!({ "workspaces": [], "capabilities": [] });
    let answered = result.clone();
    let main = {
        let call = thread::spawn(move || {
            let got = client.call("workspace.overview", serde_json::json!({}), WAIT);
            (client, got)
        });
        let mut cmd = server
            .commands
            .1
            .recv_timeout(WAIT)
            .expect("the overview reached the command queue");
        cmd.mark_dequeued();
        assert_eq!(cmd.request.method, "workspace.overview");
        assert!(cmd.request.id.is_some());
        assert_eq!(cmd.request.session_token, None);
        assert_eq!(cmd.request.caller_agent_id, None);
        assert_eq!(cmd.request.idempotency_key, None);
        assert_eq!(
            cmd.request.response_timeout_ms,
            Some(u64::try_from(server.ctx.heartbeat_timeout.get().as_millis()).expect("ms"))
        );
        let id = cmd.request.id.clone().unwrap_or_default();
        cmd.response_tx
            .send(JsonRpcResponse::success(id, answered))
            .expect("the waiter");
        call
    };
    let (client, got) = main.join().expect("call");
    assert_eq!(got.expect("the host result"), result);

    let long = "x".repeat(1024 * 1024 - 256);
    for method in ["workspace.list", long.as_str()] {
        match client.call(method, serde_json::json!({}), WAIT) {
            Err(remote_link::RequestError::Remote(error)) => {
                assert_eq!(error["code"].as_i64(), Some(-32601), "{:.40}", method);
            }
            other => panic!("{:.40}: not a remote error: {other:?}", method),
        }
    }
    assert!(
        server.commands.1.try_recv().is_err(),
        "a refused method reached the queue"
    );
    assert_eq!(server.ctx.hub.client_count(), 0);
    drop(client);
    served.join().expect("served");
}

#[test]
fn a_browse_rejection_preserves_the_authenticated_peer_error() {
    let server = server();
    let (client, served) = server.dial(|port, token| {
        let (dir, config) = quiet_dialer();
        (dial_request_on(port, token, &config), dir)
    });
    let (client, _dir) = (client.0.expect("a request channel"), client.1);
    let request = thread::spawn(move || tasty_remote::browse::list_on(&client));
    let mut cmd = server
        .commands
        .1
        .recv_timeout(WAIT)
        .expect("workspace overview");
    cmd.mark_dequeued();
    assert_eq!(cmd.request.method, "workspace.overview");
    let id = cmd.request.id.clone().unwrap_or_default();
    cmd.response_tx
        .send(JsonRpcResponse::error(id, -32001, "permission_denied"))
        .unwrap();
    let error = request.join().unwrap().expect_err("remote rejection");
    let Some(remote_link::RequestError::Remote(payload)) = error.downcast_ref() else {
        panic!("{error:#}")
    };
    assert_eq!(payload["message"], "permission_denied");
    served.join().expect("served");
}

/// Given 거는 쪽이 Ping을 보내지 않는 요청 채널 When 받는 쪽의 읽기 제한이 지나 받는 쪽이 채널을 끝내면
/// Then 연결 스레드가 끝나고, 클라이언트의 다음 호출은 `Closed` 또는 `Io`다. 수신 스레드가 종료를
/// 게시하기 전에 쓰기가 먼저 실패할 수 있어 둘 중 어느 쪽인지는 정하지 않는다.
#[test]
fn a_request_channel_the_host_ends_fails_the_next_call_as_ended() {
    let server = server();
    server.ctx.heartbeat_timeout.set(Duration::from_secs(1));
    let (client, served) = server.dial(|port, token| {
        let (dir, config) = quiet_dialer();
        (dial_request_on(port, token, &config), dir)
    });
    let (client, _dir) = (client.0.expect("a request channel"), client.1);
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let _joined = served.join().is_ok();
        let _sent = done_tx.send(());
    });
    done_rx
        .recv_timeout(WAIT)
        .expect("the host ended the idle channel within its read timeout");
    match client.call("workspace.overview", serde_json::json!({}), WAIT) {
        Err(remote_link::RequestError::Closed(_) | remote_link::RequestError::Io(_)) => {}
        other => panic!("the call on an ended channel: {other:?}"),
    }
    assert!(server.commands.1.try_recv().is_err());
}

/// 원격 attach 신원이 없으면(기기 키 없음) 아무 응답 없이 닫는다.
#[test]
fn without_a_remote_identity_the_connection_is_closed() {
    let mut server = server();
    server.remote = None;
    let (result, served) = server.dial(|port, token| dial(port, token, AttachTarget::Workspace(7)));
    served.join().expect("served");
    assert!(result.is_err());
    assert_eq!(server.ctx.hub.client_count(), 0);
}

// client는 handshake 뒤 아무것도 보내지 않고 Ping도 드물다. 서버는 연결을 받은 때의 설정값으로
// 읽기 제한을 건다. 기본값(30초)이 아니라 설정값(1초)이 걸려야 먼저 연 연결이 10초 안에 끝난다.
#[test]
fn a_settings_change_reaches_only_connections_opened_after_it() {
    let server = server();
    server.ctx.heartbeat_timeout.set(Duration::from_secs(1));
    let (first, _first_served) = server.dial(|port, token| dial(port, token, AttachTarget::None));
    let mut first = first.expect("first");

    server.ctx.heartbeat_timeout.set(Duration::from_secs(60));
    let (second, _second_served) = server.dial(|port, token| dial(port, token, AttachTarget::None));
    let mut second = second.expect("second");

    assert!(
        ends_within(&mut first, WAIT),
        "먼저 연 연결이 열 때의 설정(1초)으로 끊기지 않았다"
    );
    assert!(
        !ends_within(&mut second, Duration::from_secs(2)),
        "설정 변경 뒤에 연 연결이 바뀐 설정(60초)을 받지 않았다"
    );
}

/// 첫 줄과 같은 패킷으로 들어온 바이트는 reader 버퍼에 남는다. 채널 앞에 붙일 바이트로 그대로 꺼낸다.
#[test]
fn bytes_that_arrived_with_the_first_line_are_kept() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let mut client =
        std::net::TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
    let (server, _) = listener.accept().expect("accept");
    client
        .write_all(b"{\"method\":\"stream.open\"}\nNEXT-MESSAGE")
        .expect("write");
    client.shutdown(std::net::Shutdown::Write).expect("eof");
    let mut reader = BufReader::new(server);
    let mut line = String::new();
    reader.read_line(&mut line).expect("first line");
    assert_eq!(line, "{\"method\":\"stream.open\"}\n");
    // 한 번에 쓴 짧은 loopback 쓰기라 첫 채움이 줄 뒤 바이트까지 읽는다.
    assert_eq!(
        TcpIpcServer::bytes_after_first_line(reader),
        b"NEXT-MESSAGE"
    );
}

/// 링크 아래 bulk를 `ext`의 부모 번호로 연다. 서버는 그 채널 연결 하나를 받는다.
fn open_bulk_under(
    server: &Server,
    link: remote_link::Link,
    target: remote_link::BulkTarget,
) -> (
    remote_link::Link,
    Result<remote_link::BulkChannel, HandshakeError>,
) {
    let opener = thread::spawn(move || {
        let opened = link.open_bulk(Some(&remote_link::bulk_ext(target)));
        (link, opened)
    });
    let _served = server.serve_one();
    opener.join().expect("opener")
}

/// Given 서버에 등록된 workspace 7 attach 링크 둘, When 한 링크 아래 bulk가 다른 연결의 번호를 부모로
/// 대면 domain(`bulk_outside_parent`)으로 거절되고, Then 자기 부모 번호로 연 bulk만 받아져 StreamHub에
/// workspace와 부모 번호로 결속된다. 수락 경계는 부모가 등록된 attach 연결인지(grant의 부모 번호)뿐이고
/// 점유(holder)는 보지 않는다. 이 시험은 engine을 돌리지 않아 부모에게 점유가 없지만 bulk는 수락된다.
/// 점유는 engine 루프의 상태라 연결 스레드에서 볼 수 없으므로 holder 대조는 업로드 시작·청크·commit이
/// 한다(transfer_spool).
#[test]
fn a_bulk_is_accepted_only_under_the_parent_its_grant_names() {
    let server = server();
    let (link, _served) = server.dial(|port, token| dial(port, token, AttachTarget::Workspace(7)));
    let link = link.expect("attach");
    let parent = link.client_id().expect("client id");
    server
        .inbound
        .recv_timeout(WAIT)
        .expect("the attach reached the main loop");
    // 점유 요청은 메인 루프 채널에 닿기만 하고 처리하지 않는다. 수락은 점유가 아니라 등록을 본다.
    // 같은 workspace에 붙은 다른 등록 연결. 그 번호를 대는 bulk는 등록 여부가 아니라 grant 대조로 거절된다.
    let (another, _served) =
        server.dial(|port, token| dial(port, token, AttachTarget::Workspace(7)));
    let another = another.expect("another attach");
    let other = another.client_id().expect("client id");
    server
        .inbound
        .recv_timeout(WAIT)
        .expect("the second attach reached the main loop");

    let (link, refused) = open_bulk_under(
        &server,
        link,
        remote_link::BulkTarget {
            workspace: 7,
            parent: other,
        },
    );
    match refused.expect_err("a bulk naming another parent") {
        HandshakeError::Rejected {
            reason: RejectReason::Domain,
            ext: Some(ext),
            ..
        } => assert_eq!(
            remote_link::domain_code(&ext).as_deref(),
            Some(remote_link::BULK_OUTSIDE_PARENT)
        ),
        other => panic!("not a domain refusal: {other}"),
    }

    let (_link, opened) = open_bulk_under(
        &server,
        link,
        remote_link::BulkTarget {
            workspace: 7,
            parent,
        },
    );
    let _bulk = opened.expect("a bulk under its registered parent, though it holds no occupancy");
    let bound = tasty_utils::test_wait::holds_by(std::time::Instant::now() + WAIT, || {
        (0..other + 8).any(|id| server.ctx.hub.bulk_binding(id) == Some((7, parent)))
    });
    assert!(
        bound,
        "the accepted bulk was not bound to workspace 7 under its parent"
    );
    assert!(
        (0..other + 8).all(|id| server.ctx.hub.bulk_binding(id) != Some((7, other))),
        "the refused bulk left a binding"
    );
}

#[test]
fn approved_reverse_workspace_sends_the_provider_descriptor_and_releases_on_drop() {
    reverse_workspace_round(true);
}

#[test]
fn a_mirror_detach_does_not_restart_the_offer() {
    reverse_workspace_round(false);
}

fn reverse_workspace_round(interrupt: bool) {
    let server = server();
    let provider = self::server();
    let (_state, mut session) = crate::state::tests::test_state();
    let mut engine = session.borrow_mut();
    let workspace = engine.workspace_at(0).unwrap().id;
    let port = server.port();
    let token = server.token.clone();
    let ctx = provider.ctx.clone();
    let dialer = thread::spawn(move || {
        let (_dir, config) = quiet_dialer();
        let endpoint = loopback_endpoint(port, token, WAIT);
        let cancel = AttemptCancel::new();
        let channel = endpoint.connect_more(&cancel).unwrap();
        let offer = remote_link::ProviderLink::offer(
            remote_link::Connection { channel, endpoint },
            &config,
            AttachTarget::Workspace(workspace),
            &cancel,
            &ctx.hub,
        )
        .unwrap();
        TcpIpcServer::run_stream_link(offer, &ctx, WAIT, None)
    });
    let (socket, _) = server.listener.accept().unwrap();
    let mut channel = remote_link::RawChannel::from_tcp(socket).unwrap();
    let line = remote_link::read_first_line(
        &mut channel,
        remote_link::MAX_HANDSHAKE_LINE,
        std::time::Instant::now() + WAIT,
    )
    .unwrap();
    let config = server
        .remote
        .as_ref()
        .unwrap()
        .config_for(WAIT)
        .with_role_proposals(|proposal| proposal.accept());
    let remote_link::Accepted::Link(mirror) =
        remote_link::accept_handshake(channel, &line, Vec::new(), &config, &AttemptCancel::new())
            .unwrap()
    else {
        panic!("no link")
    };
    assert!(mirror.peer().local_holds());

    let StreamInbound::AttachWorkspaceRequest {
        client_id,
        target_workspace_id,
        ..
    } = provider.inbound.recv_timeout(WAIT).unwrap()
    else {
        panic!("missing attach")
    };
    assert_eq!(workspace, target_workspace_id);
    assert!(engine.attach_workspace_for_stream(workspace, client_id, &provider.ctx.hub));
    let mirror = tasty_remote::transport::PreparedConnection::from_offer(
        *mirror,
        Arc::new(|| {}),
        |_| None,
        WAIT,
    )
    .unwrap();
    assert_eq!(mirror.remote_workspace, workspace);
    assert!(!mirror.surfaces.is_empty());
    assert!(mirror.transport.endpoint.is_none());
    assert_eq!(
        engine.live.occupancy.workspace_holder(workspace),
        Some(client_id)
    );
    assert_eq!(server.ctx.hub.client_count(), 0);
    if interrupt {
        reverse_bulk_round(
            &server,
            &provider,
            &config,
            mirror.transport.workers.bulk_opener(),
            workspace,
            client_id,
        );
        mirror.transport.workers.close_socket();
    } else {
        mirror
            .transport
            .frame_tx
            .send(tasty_remote::client_session::OutFrame {
                tag: tasty_ipc::stream::StreamTag::Detach,
                payload: Vec::new(),
            })
            .expect("queue intentional detach");
    }
    assert_eq!(dialer.join().unwrap(), interrupt);
    drop(mirror);
    assert!(
        provider.inbound.try_iter().any(
            |msg| matches!(msg,StreamInbound::Disconnected{client_id:ended} if ended==client_id)
        )
    );
    engine.live.occupancy.release_all_for_client(client_id);
    assert_eq!(engine.live.occupancy.workspace_holder(workspace), None);
    assert_eq!(provider.ctx.hub.client_count(), 0);
}

fn reverse_bulk_round(
    server: &Server,
    provider: &Server,
    config: &remote_link::AcceptConfig,
    opener: tasty_ipc::client::BulkOpener,
    workspace: u32,
    client_id: u32,
) {
    use tasty_ipc::stream::{StreamFrame, StreamTag};

    assert!(
        opener
            .open(workspace.wrapping_add(1), &AttemptCancel::new())
            .is_err()
    );
    let cancelled = AttemptCancel::new();
    cancelled.cancel();
    assert!(opener.open(workspace, &cancelled).is_err());
    let task = thread::spawn(move || opener.open(workspace, &AttemptCancel::new()));
    server.listener.set_nonblocking(true).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    let socket = loop {
        if let Ok((socket, _)) = server.listener.accept() {
            break socket;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "provider did not open bulk"
        );
        tasty_utils::time::sleep(Duration::from_millis(10));
    };
    socket.set_nonblocking(false).unwrap();
    let mut channel = remote_link::RawChannel::from_tcp(socket).unwrap();
    let line =
        remote_link::read_first_line(&mut channel, remote_link::MAX_HANDSHAKE_LINE, deadline)
            .unwrap();
    let remote_link::Accepted::Bulk(reply) =
        remote_link::accept_handshake(channel, &line, Vec::new(), config, &AttemptCancel::new())
            .unwrap()
    else {
        panic!("expected bulk")
    };
    tasty_ipc::client::stream::reverse::deliver(reply);
    let mut bulk = task.join().unwrap().unwrap();
    bulk.send(StreamTag::Data, b"from mirror").unwrap();
    let id = loop {
        if let StreamInbound::Frame {
            client_id: id,
            frame,
        } = provider.inbound.recv_timeout(WAIT).unwrap()
            && frame.tag == StreamTag::Data
        {
            assert_eq!(frame.payload, b"from mirror");
            break id;
        }
    };
    assert_eq!(
        provider.ctx.hub.bulk_binding(id),
        Some((workspace, client_id))
    );
    provider.ctx.hub.push(
        id,
        StreamFrame {
            tag: StreamTag::Data,
            payload: b"from provider".to_vec(),
        },
    );
    assert_eq!(bulk.recv().unwrap().payload, b"from provider");
    bulk.send(StreamTag::Detach, &[]).unwrap();
    drop(bulk);
    let deadline = std::time::Instant::now() + WAIT;
    while provider.ctx.hub.bulk_binding(id).is_some() {
        assert!(std::time::Instant::now() < deadline);
        tasty_utils::time::sleep(Duration::from_millis(10));
    }
}
