//! 첫 줄이 요청이 아닌 연결은 아무것도 실행하지 않고 닫힌다. 일반 요청 큐와 스트림 진입을 따로 본다.

use super::first_request::{FirstLine, classify, is_http_request_line};
use super::*;
use tasty_ipc::remote_link::{AttachTarget, AttemptCancel, RawChannel};
use tasty_ipc::stream_hub::StreamInbound;

const WAIT: Duration = Duration::from_secs(5);
const PUT: &str =
    r#"{"jsonrpc":"2.0","id":7,"method":"memory.put","params":{"key":"k","value":"v"}}"#;

/// 스트림 업그레이드 첫 줄 모양(handshake v2 메시지 1, 토큰 없음). HTTP 본문으로 보내 실행되지 않는지 본다.
fn open_line() -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "stream.open",
        "params": { "proto": remote_link::PROTO, "purpose": "attach", "target_workspace": 1 },
    })
    .to_string()
}

struct Served1 {
    client: std::net::TcpStream,
    stats: Arc<ConnectionStats>,
    done: mpsc::Receiver<()>,
    cmd_rx: mpsc::Receiver<IpcCommand>,
    inbound_rx: mpsc::Receiver<StreamInbound>,
}

/// `handle_connection` 을 실제 소켓 쌍 위에서 돌린다. 요청 큐와 스트림 수신 측을 함께 돌려준다.
fn serve() -> Served1 {
    serve_after_arrival(&[], false)
}

/// 원격 attach 신원(임시 기기 키와 `token`)을 가진 서버로 [`serve`]한다.
fn serve_remote(
    token: &tasty_ipc::connection_record::ConnectionToken,
) -> (Served1, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("key dir");
    let key = remote_link::device_key_in(dir.path()).expect("key");
    (serve_with(&[], false, Some((key, token.clone()))), dir)
}

/// `sent` 를 먼저 보내고 그 바이트가 모두 서버 소켓에 도착한 뒤에 `handle_connection` 을 돌린다.
/// `close_write` 면 보낸 뒤 클라이언트의 쓰기 쪽을 닫는다. 읽기 쪽은 열어 두므로 서버가 쓰는 응답은
/// 연결 재설정을 부르지 않는다.
fn serve_after_arrival(sent: &[u8], close_write: bool) -> Served1 {
    serve_with(sent, close_write, None)
}

fn serve_with(
    sent: &[u8],
    close_write: bool,
    remote: Option<(
        remote_link::DeviceKey,
        tasty_ipc::connection_record::ConnectionToken,
    )>,
) -> Served1 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let mut client =
        std::net::TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
    client.set_read_timeout(Some(WAIT)).expect("timeout");
    let (server_side, _) = listener.accept().expect("accept");
    if !sent.is_empty() {
        client.write_all(sent).expect("send");
        if close_write {
            client
                .shutdown(std::net::Shutdown::Write)
                .expect("close the write side");
        }
        server_side.set_nonblocking(true).expect("nonblocking");
        let mut peeked = vec![0u8; sent.len()];
        assert!(
            tasty_utils::test_wait::holds_by(std::time::Instant::now() + WAIT, || matches!(
                server_side.peek(&mut peeked),
                Ok(n) if n == sent.len()
            )),
            "the sent bytes did not all reach the server socket"
        );
    }
    let stats = Arc::new(ConnectionStats::default());
    let slot = ConnectionSlot::try_acquire(&stats, &AtomicBool::new(false)).expect("seat");
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let queue = CommandQueue {
        tx: cmd_tx,
        admission: CommandAdmission::new(QueueLimits::DEFAULT),
    };
    let (inbound_tx, inbound_rx) = mpsc::channel();
    let ctx = StreamContext {
        hub: tasty_ipc::stream_hub::StreamHub::new(),
        inbound_tx,
        waker: Arc::new(|| {}),
        heartbeat_timeout: Default::default(),
    };
    let remote =
        remote.map(|(key, token)| stream_accept::RemoteAccept::new(key, token, ctx.hub.clone()));
    let (done_tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        TcpIpcServer::handle_connection(
            server_side,
            queue,
            None,
            StreamSide {
                ctx,
                remote,
                local_token: test_token(),
            },
            slot,
            WAIT,
        );
        if done_tx.send(()).is_err() {
            // 받는 쪽 시험이 이미 끝났다. 그 시험은 자기 실패문으로 끝났으므로 알릴 곳이 없다.
        }
    });
    Served1 {
        client,
        stats,
        done,
        cmd_rx,
        inbound_rx,
    }
}

/// HTTP 요청. 본문 줄은 그대로 첫 줄로 보내면 실행될 JSON-RPC 요청이다.
fn http_request(body_line: &str) -> Vec<u8> {
    let body = format!("\n{body_line}\n");
    format!(
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// 상대가 닫을 때까지 읽는다. `reset_ends` 면 연결 재설정도 닫힘으로 본다. 기한 안에 안 닫히면 실패다.
fn read_until_closed(client: &mut std::net::TcpStream, reset_ends: bool) -> Vec<u8> {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match client.read(&mut buf) {
            Ok(0) => return got,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if reset_ends && e.kind() == std::io::ErrorKind::ConnectionReset => return got,
            Err(e) => panic!(
                "the connection did not end with EOF{} within {WAIT:?} ({e}); read so far: {:?}",
                if reset_ends { " or a reset" } else { "" },
                String::from_utf8_lossy(&got)
            ),
        }
    }
}

/// 응답 없이 닫는 연결은 남은 요청 바이트를 비우지 않으므로 EOF 나 연결 재설정으로 끝난다.
fn read_until_closed_unanswered(client: &mut std::net::TcpStream) -> Vec<u8> {
    read_until_closed(client, true)
}

/// 거절 응답을 쓰는 연결은 받은 바이트를 비운 뒤 닫으므로 응답 뒤 EOF 로 끝나야 한다.
fn read_until_eof(client: &mut std::net::TcpStream) -> Vec<u8> {
    read_until_closed(client, false)
}

/// 서버 연결 스레드가 끝난 뒤 자리 반환과 두 수신 측이 비었음을 본다.
fn assert_ended_with_nothing_run(s: &Served1) {
    s.done
        .recv_timeout(WAIT)
        .expect("the connection thread did not end — the connection was kept");
    assert_eq!(s.stats.snapshot().live, 0, "the seat was not returned");
    let ran: Vec<_> = s.cmd_rx.try_iter().map(|c| c.request.method).collect();
    assert!(
        ran.is_empty(),
        "a request reached the command queue: {ran:?}"
    );
    assert_eq!(
        s.inbound_rx.try_iter().count(),
        0,
        "the connection entered the stream channel"
    );
}

#[test]
fn an_http_request_runs_nothing_and_gets_no_reply() {
    for body in [PUT.to_string(), open_line()] {
        let mut s = serve();
        s.client.write_all(&http_request(&body)).expect("send");
        let got = read_until_closed_unanswered(&mut s.client);
        assert!(
            got.is_empty(),
            "an HTTP client was answered: {:?}",
            String::from_utf8_lossy(&got)
        );
        assert_ended_with_nothing_run(&s);
    }
}

#[test]
fn a_client_that_closes_right_after_sending_an_http_request_runs_nothing() {
    // 서버는 클라이언트가 요청을 다 보내고 쓰기 쪽을 닫은 뒤에야 연결을 읽기 시작한다. 본문 줄까지
    // 모두 도착해 있으므로, 첫 줄 판정이 없으면 그 줄이 요청으로 실행된다.
    for body in [PUT.to_string(), open_line()] {
        let s = serve_after_arrival(&http_request(&body), true);
        assert_ended_with_nothing_run(&s);
    }
}

#[test]
fn a_lone_http_request_line_is_closed_without_a_reply() {
    // 더 보낸 바이트가 없으므로 닫힘은 연결 재설정이 아니라 EOF 로 와야 한다.
    let mut s = serve();
    s.client.write_all(b"GET / HTTP/1.1\r\n").expect("send");
    let mut got = Vec::new();
    let n = s.client.read_to_end(&mut got).expect("a plain EOF");
    assert_eq!(n, 0, "{:?}", String::from_utf8_lossy(&got));
    assert_ended_with_nothing_run(&s);
}

/// 요청이 아닌 첫 줄 뒤의 유효 요청은 실행되지 않고, 오류 한 줄 뒤 연결이 닫힌다.
fn assert_refused_with_one_line(first: &str) {
    let mut s = serve();
    s.client
        .write_all(format!("{first}{PUT}\n").as_bytes())
        .expect("send");
    let got = read_until_eof(&mut s.client);
    let text = String::from_utf8(got).expect("utf-8");
    let mut lines = text.lines();
    let resp: JsonRpcResponse =
        serde_json::from_str(lines.next().expect("one refusal line")).expect("JSON line");
    assert_eq!(resp.id, serde_json::Value::Null);
    let err = resp.error.expect("error response");
    assert_eq!(err.code, -32700);
    assert!(
        err.message.contains("nothing ran") && err.message.contains("closed"),
        "{}",
        err.message
    );
    assert_eq!(lines.next(), None, "more than the refusal was written");
    assert_ended_with_nothing_run(&s);
}

#[test]
fn a_first_line_that_is_not_a_request_is_refused_and_closed() {
    assert_refused_with_one_line("hello there\n");
}

/// 낱말 셋에 HTTP 비슷한 끝을 단 일반 문장은 HTTP 요청줄이 아니므로 응답 없이 닫지 않고 거절을 알린다.
#[test]
fn text_shaped_like_a_request_line_gets_a_refusal_reply() {
    for first in ["hello world HTTP-ish\n", "say hello HTTP/1.1x\n"] {
        assert_refused_with_one_line(first);
    }
}

/// 거절한 연결은 상대가 이미 보낸 바이트를 비운 뒤 닫는다. 연결 읽기 버퍼보다 많은 바이트가 수신 큐에
/// 남아 있어도 거절 응답 뒤 연결 재설정이 아니라 EOF 로 끝나야 한다.
#[test]
fn a_refused_first_line_discards_what_followed_before_closing() {
    let mut sent = b"hello there\n".to_vec();
    sent.resize(sent.len() + 32 * 1024, b'x');
    let mut s = serve_after_arrival(&sent, false);
    let got = read_until_eof(&mut s.client);
    let text = String::from_utf8(got).expect("utf-8");
    let resp: JsonRpcResponse =
        serde_json::from_str(text.lines().next().expect("one refusal line")).expect("JSON line");
    assert_eq!(resp.error.expect("error response").code, -32700);
    assert_ended_with_nothing_run(&s);
}

#[test]
fn an_empty_first_line_is_refused_and_closed() {
    assert_refused_with_one_line("\n");
}

#[test]
fn an_unauthenticated_first_request_discards_the_following_request() {
    let mut s = serve();
    s.client
        .write_all(format!("{PUT}\n{PUT}\n").as_bytes())
        .expect("send");
    assert!(read_until_closed_unanswered(&mut s.client).is_empty());
    assert_ended_with_nothing_run(&s);
}

#[test]
fn authenticated_first_line_runs() {
    let mut s = serve();
    let req = serde_json::from_str(PUT).unwrap();
    let mut line = tasty_ipc::local_auth::encode_first(&req, &test_token()).unwrap();
    line.push(10);
    s.client.write_all(&line).expect("send");
    let cmd = s
        .cmd_rx
        .recv_timeout(WAIT)
        .expect("the request reached the queue");
    assert_eq!(cmd.request.method, "memory.put");
    tasty_ipc::server::send_response(
        &cmd.response_tx,
        JsonRpcResponse::success(serde_json::json!(7), serde_json::json!("ok")),
    );
    let mut line = String::new();
    BufReader::new(s.client.try_clone().expect("clone"))
        .read_line(&mut line)
        .expect("read");
    let resp: JsonRpcResponse = serde_json::from_str(line.trim()).expect("JSON line");
    assert_eq!(resp.result, Some(serde_json::json!("ok")));
}

/// 첫 줄이 stream.open이면 handshake v2로 간다. 레코드 토큰으로 건 attach가 점유 요청까지 간다.
#[test]
fn a_stream_open_first_line_attaches_through_handshake_v2() {
    let token = tasty_ipc::connection_record::ConnectionToken::issue().expect("token");
    let (s, _key_dir) = serve_remote(&token);
    let client_dir = tempfile::tempdir().expect("key dir");
    let config = remote_link::DialConfig::new(
        remote_link::device_key_in(client_dir.path()).expect("key"),
        "another-instance",
    )
    .expect("id");
    let port = s.client.peer_addr().expect("peer").port();
    let channel = RawChannel::from_tcp(s.client.try_clone().expect("clone")).expect("channel");
    let link = remote_link::dial_handshake(
        remote_link::Connection {
            channel,
            endpoint: remote_link::loopback_endpoint(port, token, WAIT),
        },
        &config,
        remote_link::Holder::Dialer,
        AttachTarget::Workspace(1).ext().as_deref(),
        &AttemptCancel::new(),
    )
    .expect("handshake");
    match s.inbound_rx.recv_timeout(WAIT) {
        Ok(StreamInbound::AttachWorkspaceRequest {
            target_workspace_id,
            ..
        }) => assert_eq!(target_workspace_id, 1),
        Ok(_) => panic!("the first stream event was not the workspace attach request"),
        Err(e) => panic!("no attach request reached the stream channel: {e}"),
    }
    drop(link);
}

/// 첫 줄이 stream.open인 요청 채널은 연결 슬롯 하나를 쓰고, 클라이언트가 채널을 닫으면 연결 스레드가
/// 끝나며 슬롯을 돌려준다. 대조: 채널이 열려 overview를 답한 동안에는 슬롯이 하나 쓰인다.
#[test]
fn a_request_channel_returns_its_seat_when_the_client_closes_it() {
    let token = tasty_ipc::connection_record::ConnectionToken::issue().expect("token");
    let (s, _key_dir) = serve_remote(&token);
    let client_dir = tempfile::tempdir().expect("key dir");
    let config = remote_link::DialConfig::new(
        remote_link::device_key_in(client_dir.path()).expect("key"),
        "another-instance",
    )
    .expect("id");
    let port = s.client.peer_addr().expect("peer").port();
    let channel = RawChannel::from_tcp(s.client.try_clone().expect("clone")).expect("channel");
    let client = remote_link::dial_request(
        remote_link::Connection {
            channel,
            endpoint: remote_link::loopback_endpoint(port, token, WAIT),
        },
        &config,
        &AttemptCancel::new(),
    )
    .expect("a request channel");
    let call = std::thread::spawn(move || {
        let got = client.call("workspace.overview", serde_json::json!({}), WAIT);
        (client, got)
    });
    let mut cmd = s
        .cmd_rx
        .recv_timeout(WAIT)
        .expect("the overview was queued");
    cmd.mark_dequeued();
    let id = cmd.request.id.clone().unwrap_or_default();
    cmd.response_tx
        .send(JsonRpcResponse::success(id, serde_json::json!("ok")))
        .expect("the waiter");
    let (client, got) = call.join().expect("call");
    assert_eq!(got.expect("answered"), serde_json::json!("ok"));
    assert_eq!(s.stats.snapshot().live, 1, "the open channel holds a seat");

    drop(client);
    s.done
        .recv_timeout(WAIT)
        .expect("the connection thread ended after the client closed the channel");
    assert_eq!(s.stats.snapshot().live, 0, "the seat came back");
}

#[test]
fn http_request_lines_are_told_apart_from_other_lines() {
    for line in [
        "GET / HTTP/1.1\r\n",
        "POST /x?y=1 HTTP/1.0\n",
        "PRI * HTTP/2.0\r\n",
        "OPTIONS * HTTP/1.1\r\n",
        "CONNECT 127.0.0.1:1 HTTP/1.1\r\n",
        "GET http://127.0.0.1:1/ HTTP/1.1\r\n",
        "M-SEARCH * HTTP/1.1\r\n",
        "GET / HTTP/1.1",
    ] {
        assert!(
            is_http_request_line(line),
            "{line:?} is an HTTP request line"
        );
        assert!(
            matches!(classify(line), FirstLine::HttpRequestLine),
            "{line:?}"
        );
    }
    for line in [
        "GET / HTTP/11\r\n",
        "GET / HTTP/1\r\n",
        "GET / HTTP/x.1\r\n",
        "GET  / HTTP/1.1\r\n",
        " GET / HTTP/1.1\r\n",
        "GET\t/ HTTP/1.1\r\n",
        "GET / HTTP/1.1 \r\n",
        "GET HTTP/1.1\r\n",
        "G{T / HTTP/1.1\r\n",
        "hello world HTTP-ish\n",
        "say hello HTTP/1.1x\n",
        "\n",
        "",
    ] {
        assert!(
            !is_http_request_line(line),
            "{line:?} is not an HTTP request line"
        );
        assert!(
            matches!(classify(line), FirstLine::NotARequest(_)),
            "{line:?}"
        );
    }
    assert!(matches!(
        classify(&format!("{PUT}\r\n")),
        FirstLine::Request(_)
    ));
}
