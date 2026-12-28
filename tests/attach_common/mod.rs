//! attach 시험들이 공유하는 프레임·handshake 헬퍼다.
//! 클라이언트 GUI 대신 handshake v2 링크(`tasty_ipc::remote_link`)로 프로토콜을 교환한다. 토큰은 서버가
//! 포트 파일 옆에 게시한 연결 레코드에서 읽는다. 연결 유지 Ping 은 라이브러리 채널이 보내고 읽어 버린다.
//! 공유 서버에서는 각 시험이 만든 workspace를 점유해야 서로의 점유 상태에 간섭하지 않는다.

// 이유: 시험 하네스의 정리 실패는 제품 코드의 오류 처리 명부와 구분한다.
#![allow(clippy::let_underscore_must_use)]
// 이유: 바이너리마다 사용하는 헬퍼가 달라 공유 API 일부가 사용되지 않을 수 있다.
#![allow(dead_code)]

use std::io::Write;
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;
use tasty_utils::local_path::LocalPathExt as _;

use serde_json::{Value, json};
use tasty_ipc::connection_record::{
    ConnectionRecord, ConnectionToken, read_record, record_path_for,
};
use tasty_ipc::remote_link::{
    self, AttachOptions, AttachTarget, AttemptCancel, ChannelWriter, DialConfig, Link, LinkError,
    LinkTimeouts,
};
use tasty_ipc::stream::StreamTag;

pub const TAG_DATA: u8 = 0;
pub const TAG_CONTROL: u8 = 1;
pub const TAG_PING: u8 = 2;

/// 조용한 서버에 무한히 기다리지 않도록 프레임 읽기에 적용하는 제한 시간.
pub const FRAME_READ_TIMEOUT: Duration = Duration::from_secs(15);

/// 이 시험 프로세스의 인스턴스 ID. 서버(다른 프로세스)와 달라야 자기 자신 attach 로 거절되지 않는다.
const CLIENT_INSTANCE: &str = "attach-test-client";

/// attach 링크 하나. 읽기 스레드가 프레임을 채널로 넘겨 읽기마다 기다릴 시간을 정할 수 있다(링크의
/// 읽기 제한과 별개다). 버리면 링크가 양방향으로 닫힌다.
pub struct AttachStream {
    frames: Receiver<Result<(u8, Vec<u8>), std::io::ErrorKind>>,
    writer: ChannelWriter,
    read_timeout: Option<Duration>,
    /// 읽기가 끝난 이유. 끝난 뒤의 읽기도 같은 이유로 실패한다.
    ended: Option<std::io::ErrorKind>,
    _link: Link,
}

impl AttachStream {
    pub fn client_id(&self) -> u32 {
        self._link.client_id().expect("negotiated client id")
    }
    /// 다음 읽기들이 프레임을 기다릴 시간. `None`이면 끝없이 기다린다. 지나면 읽기가 `TimedOut`으로
    /// 실패하고 링크는 그대로다.
    pub fn set_read_timeout(&mut self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.read_timeout = timeout;
        Ok(())
    }

    /// 링크 읽기가 끝났는지. 읽기 제한이 지난 `TimedOut`과 링크가 끝난 `TimedOut`을 가른다.
    pub fn has_ended(&self) -> bool {
        self.ended.is_some()
    }

    pub fn detach(&self) {
        self.write(StreamTag::Detach, &[]).expect("detach");
    }

    fn write(&self, tag: StreamTag, payload: &[u8]) -> std::io::Result<()> {
        self.writer.write_frame(tag, payload)
    }
}

/// 서버가 포트 파일(격리 홈 `tasty-test-home-<pid>-<무작위>` 아래) 옆에 게시한 연결 레코드. 이 시험
/// 프로세스가 띄운 서버의 것만 본다(같은 포트를 쓴 지난 실행의 레코드와 섞이지 않게).
pub fn server_record(port: u16) -> ConnectionRecord {
    let prefix = format!("tasty-test-home-{}-", std::process::id());
    let entries = std::fs::read_dir(std::env::temp_dir()).expect("read the temp dir");
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .map(|entry| record_path_for(&entry.path().join_local(super::common::TEST_PORT_FILE)))
        .filter_map(|path| read_record(&path).ok())
        .find(|record| record.port == port)
        .unwrap_or_else(|| panic!("no connection record of this test process is for port {port}"))
}

/// 이 시험 프로세스의 기기 키. 실제 데이터 루트 밖의 고정 폴더에 둔다.
pub fn client_key() -> remote_link::DeviceKey {
    // 이유: 시험 기기 키는 실행마다 같아도 된다. 동시에 처음 만들 때는 라이브러리가 먼저 게시한 키를 함께 읽는다(load_or_create).
    remote_link::device_key_in(&std::env::temp_dir().join_local("tasty-attach-test-client-key"))
        .expect("attach test client key")
}

/// 프레임 교환용 거는 쪽. 읽기 제한 안에 서버 Ping 이 오고, 라이브러리가 Ping 을 보낸다.
fn dial_config() -> DialConfig {
    DialConfig::new(client_key(), CLIENT_INSTANCE)
        .expect("instance id")
        .with_timeouts(remote_link::link_timeouts(FRAME_READ_TIMEOUT))
}

/// `port` 서버에 레코드 토큰으로 요청 채널(handshake v2 `purpose = request`)을 연다.
pub fn open_request_channel(port: u16) -> remote_link::RequestClient {
    let endpoint = remote_link::loopback_endpoint(
        port,
        server_record(port).token,
        remote_link::LOCAL_CONNECT_TIMEOUT,
    );
    let channel = endpoint
        .connect_more(&AttemptCancel::new())
        .expect("a channel to the server");
    remote_link::dial_request(
        remote_link::Connection { channel, endpoint },
        &dial_config(),
        &AttemptCancel::new(),
    )
    .expect("a request channel")
}

/// 침묵을 재는 거는 쪽. 읽기 제한과 Ping 주기가 길어 서버의 읽기 제한(TTL)이 먼저 연결을 끝낸다.
fn quiet_dial_config() -> DialConfig {
    let long = Duration::from_secs(600);
    DialConfig::new(client_key(), CLIENT_INSTANCE)
        .expect("instance id")
        .with_timeouts(
            LinkTimeouts::new()
                .with_read_timeout(long)
                .with_write_timeout(long)
                .with_heartbeat_interval(long),
        )
}

/// `token`으로 `port`에 `target` attach 링크를 연다.
pub fn dial_with_token(
    port: u16,
    token: ConnectionToken,
    target: AttachTarget,
) -> Result<AttachStream, LinkError> {
    dial_as(
        port,
        token,
        target,
        &AttachOptions::default(),
        &dial_config(),
    )
}

fn dial_as(
    port: u16,
    token: ConnectionToken,
    target: AttachTarget,
    options: &AttachOptions,
    config: &DialConfig,
) -> Result<AttachStream, LinkError> {
    let endpoint = remote_link::loopback_endpoint(port, token, remote_link::LOCAL_CONNECT_TIMEOUT);
    let cancel = AttemptCancel::new();
    let connection = remote_link::Connection {
        channel: endpoint.connect_more(&cancel)?,
        endpoint,
    };
    let mut link = remote_link::dial_link_on(connection, config, target, options, &cancel)?;
    let (mut reader, writer) = link
        .take_ordered()
        .expect("the attach link has an ordered channel");
    let (tx, frames) = channel();
    std::thread::spawn(move || {
        loop {
            match reader.read_frame() {
                Ok(frame) => {
                    if tx.send(Ok((frame.tag as u8, frame.payload))).is_err() {
                        return;
                    }
                }
                Err(error) => {
                    // 시험이 이미 스트림을 버렸으면 받는 쪽이 없다. 읽기 스레드는 어느 쪽이든 끝낸다.
                    let _ = tx.send(Err(error.io_kind()));
                    return;
                }
            }
        }
    });
    Ok(AttachStream {
        frames,
        writer,
        read_timeout: Some(FRAME_READ_TIMEOUT),
        ended: None,
        _link: link,
    })
}

/// 서버 레코드의 토큰으로 링크를 연다. 실패하면 panic 한다.
fn open(port: u16, target: AttachTarget, config: &DialConfig) -> AttachStream {
    let token = server_record(port).token;
    dial_as(port, token, target, &AttachOptions::default(), config)
        .unwrap_or_else(|error| panic!("attach link to port {port} failed: {error}"))
}

/// control 프레임을 기다린다. Ping 은 라이브러리가 이미 걸렀다.
pub fn read_control_frame(stream: &mut AttachStream) -> Vec<u8> {
    loop {
        let (tag, payload) = read_frame(stream);
        if tag == TAG_PING {
            continue;
        }
        assert_eq!(tag, TAG_CONTROL, "expected control frame");
        return payload;
    }
}

/// 다음 프레임의 tag 와 payload.
pub fn read_frame(stream: &mut AttachStream) -> (u8, Vec<u8>) {
    read_frame_result(stream).unwrap_or_else(|e| panic!("{}", frame_io_failure("프레임 읽기", &e)))
}

/// 연결 종료 계열 오류와 읽기 타임아웃을 구분한다. 타임아웃만으로 연결 생존을 단정하지 않는다.
fn frame_io_failure(op: &str, e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        UnexpectedEof | BrokenPipe | ConnectionReset | ConnectionAborted => format!(
            "{op} 중 연결 종료 오류가 발생했다: {e:?}\n링크 읽기 제한({}초) 안에 아무 프레임도 오가지 않으면 서버가 연결을 닫을 수 있다.",
            tasty_ipc::stream::DEFAULT_LINK_READ_TIMEOUT.as_secs()
        ),
        WouldBlock | TimedOut => format!(
            "{op} 중 제한 시간 {:?} 안에 프레임을 받지 못했다: {e:?}",
            FRAME_READ_TIMEOUT
        ),
        _ => format!("{op} 실패: {e:?}"),
    }
}

/// 호출자가 종료·타임아웃을 구별할 수 있도록 I/O 오류를 반환한다. 읽기 제한
/// ([`AttachStream::set_read_timeout`])이 지나면 `TimedOut`이고 링크는 그대로다.
pub fn read_frame_result(stream: &mut AttachStream) -> std::io::Result<(u8, Vec<u8>)> {
    if let Some(kind) = stream.ended {
        return Err(std::io::Error::new(kind, "the attach link has ended"));
    }
    let next = match stream.read_timeout {
        Some(wait) => stream.frames.recv_timeout(wait),
        None => stream
            .frames
            .recv()
            .map_err(|_| RecvTimeoutError::Disconnected),
    };
    match next {
        Ok(Ok(frame)) => Ok(frame),
        Ok(Err(kind)) => {
            stream.ended = Some(kind);
            Err(std::io::Error::new(kind, "the attach link has ended"))
        }
        Err(RecvTimeoutError::Timeout) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "no frame within the read timeout",
        )),
        Err(RecvTimeoutError::Disconnected) => {
            stream.ended = Some(std::io::ErrorKind::UnexpectedEof);
            Err(std::io::ErrorKind::UnexpectedEof.into())
        }
    }
}

/// 점유한 surface의 셸 입력은 서버 로컬 IPC 대신 surface ID를 붙인 Data 프레임으로 보낸다.
pub fn write_workspace_input(stream: &mut AttachStream, surface_id: u32, bytes: &[u8]) {
    let payload = tasty_ipc::stream::encode_mux(surface_id, bytes);
    stream
        .write(StreamTag::Data, &payload)
        .unwrap_or_else(|e| panic!("{}", frame_io_failure("프레임 쓰기", &e)));
}

pub fn write_surface_input(stream: &mut AttachStream, bytes: &[u8]) {
    stream
        .write(StreamTag::Data, bytes)
        .unwrap_or_else(|e| panic!("{}", frame_io_failure("surface input", &e)));
}

pub fn write_control_frame(stream: &mut AttachStream, payload: &Value) {
    let bytes = serde_json::to_vec(payload).unwrap();
    stream
        .write(StreamTag::Control, &bytes)
        .unwrap_or_else(|e| panic!("{}", frame_io_failure("프레임 쓰기", &e)));
}

/// workspace attach의 성공 이벤트를 기다려 연결을 반환한다. 초기 스냅샷은 건너뛴다.
pub fn open_workspace_attach(port: u16, workspace_id: u64) -> AttachStream {
    open_workspace_attach_with_descriptor(port, workspace_id).0
}

fn workspace(workspace_id: u64) -> AttachTarget {
    AttachTarget::Workspace(u32::try_from(workspace_id).expect("workspace id fits u32"))
}

/// 성공 이벤트의 트리·surface 역할도 반환한다.
pub fn open_workspace_attach_with_descriptor(
    port: u16,
    workspace_id: u64,
) -> (AttachStream, Value) {
    match try_open_workspace_attach_stream(port, workspace_id) {
        Some(opened) => opened,
        None => panic!("workspace attach rejected: workspace {workspace_id}"),
    }
}

/// attach_error이면 None을 반환한다. handshake·I/O 실패는 다른 헬퍼처럼 panic한다.
pub fn try_open_workspace_attach_stream(
    port: u16,
    workspace_id: u64,
) -> Option<(AttachStream, Value)> {
    let mut stream = open(port, workspace(workspace_id), &dial_config());
    let descriptor = workspace_opening_frame(read_frame(&mut stream), workspace_id)?;
    Some((stream, descriptor))
}

/// 전송 계층의 Ping을 제거한 뒤 첫 프레임을 검사한다. 다른 host도 같은 원시 tag와 payload로 대조한다.
pub use conformance::workspace_opening_frame;
pub mod conformance;

/// surface attach 결과를 그대로 반환한다. TTL 회수를 관측할 수 있도록 Ping 이 드문 거는 쪽으로
/// 연결을 유지한다.
pub fn open_surface_attach(port: u16, surface_id: u64) -> (AttachStream, Value) {
    let surface = u32::try_from(surface_id).expect("surface id fits u32");
    let mut stream = open(port, AttachTarget::Surface(surface), &quiet_dial_config());
    let payload = read_control_frame(&mut stream);
    let ctrl: Value = serde_json::from_slice(&payload).unwrap();
    (stream, ctrl)
}

/// 대상 없이 링크만 연다. handshake 성공이 곧 ack 다.
pub fn open_stream_without_attach(port: u16) -> AttachStream {
    open(port, AttachTarget::None, &dial_config())
}

/// 지정한 control event를 기다리며 무관한 프레임은 건너뛴다.
pub fn wait_for_control_event(stream: &mut AttachStream, event: &str) -> Value {
    loop {
        let (tag, payload) = read_frame(stream);
        if tag != TAG_CONTROL {
            continue;
        }
        let v: Value = serde_json::from_slice(&payload).unwrap();
        if v.get("event").and_then(|e| e.as_str()) == Some(event) {
            return v;
        }
    }
}

/// workspace attach 링크를 열고 디스크립터를 읽지 않은 채 돌려준다. 버리면 링크가 닫힌다.
pub fn open_workspace_attach_no_read(port: u16, workspace_id: u64) -> AttachStream {
    open(port, workspace(workspace_id), &dial_config())
}

/// 양보 의사나 직전 연결을 밝힌 workspace attach 링크를 열고 첫 Control을 함께 돌려준다.
pub fn open_workspace_attach_as(
    port: u16,
    workspace_id: u64,
    options: &AttachOptions,
) -> (AttachStream, Value) {
    let mut stream = open_workspace_attach_as_no_read(port, workspace_id, options);
    let first = serde_json::from_slice(&read_control_frame(&mut stream)).unwrap();
    (stream, first)
}

/// [`open_workspace_attach_as`]와 같되 handshake만 마치고 서버의 답은 읽지 않는다. 버리면 링크가 닫힌다.
pub fn open_workspace_attach_as_no_read(
    port: u16,
    workspace_id: u64,
    options: &AttachOptions,
) -> AttachStream {
    let token = server_record(port).token;
    dial_as(
        port,
        token,
        workspace(workspace_id),
        options,
        &dial_config(),
    )
    .unwrap_or_else(|error| panic!("attach link to port {port} failed: {error}"))
}

/// 옛 판(handshake v1) client 처럼 지정한 proto의 `stream.open` 한 줄만 보내고 응답은 읽지 않는다.
/// 판이 맞지 않는 client 를 재현할 때 쓴다.
pub fn raw_open_workspace_proto(port: u16, workspace_id: u64, proto: u32) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to server");
    stream
        .set_read_timeout(Some(FRAME_READ_TIMEOUT))
        .expect("set read timeout");
    let req = json!({
        "jsonrpc": "2.0",
        "method": "stream.open",
        "params": {"proto": proto, "target_workspace": workspace_id},
        "id": 1,
    });
    let mut msg = serde_json::to_string(&req).unwrap();
    msg.push('\n');
    stream.write_all(msg.as_bytes()).expect("send handshake");
    stream
}

/// attach 결과 이름을 반환하고 연결은 닫는다. attach_error는 문자열로 반환하지만 I/O 실패는 panic한다.
pub fn try_open_workspace_attach(port: u16, workspace_id: u64) -> String {
    let mut stream = open(port, workspace(workspace_id), &dial_config());
    loop {
        let (tag, payload) = read_frame(&mut stream);
        if tag != TAG_CONTROL {
            continue;
        }
        let v: Value = serde_json::from_slice(&payload).unwrap();
        match v.get("event").and_then(|e| e.as_str()) {
            Some("attached_workspace") => return "attached_workspace".into(),
            Some("attach_error") => {
                return format!(
                    "attach_error:{}",
                    v.get("reason").and_then(|r| r.as_str()).unwrap_or("?")
                );
            }
            _ => continue,
        }
    }
}

/// `token`으로 workspace attach 링크를 연다. 레코드와 다른 토큰의 거절을 볼 때 쓴다.
pub fn try_open_workspace_attach_with_token(
    port: u16,
    workspace_id: u64,
    token: ConnectionToken,
) -> Result<AttachStream, LinkError> {
    dial_with_token(port, token, workspace(workspace_id))
}

/// [`raw_open_workspace_proto`]로 연 연결이 받은 거절 응답. handshake v2 서버는 옛 client에게도
/// ACK를 프레임 하나로 보낸다(옛 client가 읽던 형식이다).
pub fn read_refusal_line(stream: &mut TcpStream) -> Value {
    let frame = tasty_ipc::stream::read_frame(stream).expect("read the refusal frame");
    serde_json::from_slice(&frame.payload)
        .unwrap_or_else(|_| panic!("not a JSON reply: {:?}", frame.payload))
}
