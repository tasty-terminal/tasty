//! handshake v2 로 attach 를 받는 가짜 원격 Tasty. 시험 전용이다.
//!
//! 받는 쪽이 같은 프로세스라 인스턴스 ID 를 이 프로세스와 다르게 둔다(같으면 자기 자신 attach 로
//! 거절된다). 상대의 토큰은 연결 레코드 파일로 넘긴다. 시험은 그 경로를
//! `App::queue_direct_mirror_connection` 에 주거나, 알려진 홈(`TASTY_HOME`)의 레코드 자리에 게시해
//! endpoint 결과 경로가 찾게 한다.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_ipc::connection_record::{ConnectionRecord, ConnectionToken, record_path_for};
use tasty_ipc::remote_link::{
    self, AcceptConfig, Accepted, AttachRequest, AttemptCancel, BulkRequest, ChannelReader,
    ChannelWriter, DomainAccept, DomainPolicy, DomainReject, Link, RawChannel,
};
use tasty_ipc::stream::StreamTag;

/// 가짜 상대의 인스턴스 ID.
const INSTANCE: &str = "fake-remote-tasty";

/// attach 를 그대로 받고 연결 번호 7 을 준다. bulk 는 받지 않는다.
struct AttachAll;

impl DomainPolicy for AttachAll {
    fn accept_attach(&self, _request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        Ok(DomainAccept {
            client_id: Some(7),
            ..DomainAccept::default()
        })
    }

    fn accept_bulk(&self, _request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT))
    }
}

/// 상대가 응답을 미루는 자리. 신호를 받을 때까지 그 자리에서 기다린다. 신호 없이 보내는 쪽이 버려지면
/// 상대는 그 자리에서 조용히 끝난다(연결을 닫는다).
#[derive(Default)]
pub(crate) struct PeerGates {
    /// 첫 줄을 읽은 뒤 handshake 응답 전.
    pub(crate) handshake: Option<Receiver<()>>,
    /// `attached_workspace` 뒤, 상대가 할 일(`then`) 전.
    pub(crate) notice: Option<Receiver<()>>,
}

/// 받은 attach 링크의 받는 쪽. 버리면 링크가 양방향으로 닫힌다.
pub(crate) struct PeerSide {
    reader: ChannelReader,
    writer: ChannelWriter,
    _link: Box<Link>,
}

impl PeerSide {
    /// Control 프레임 하나를 쓴다.
    pub(crate) fn control(&self, payload: &[u8]) {
        self.writer
            .write_frame(StreamTag::Control, payload)
            .expect("write a control frame");
    }

    /// 거는 쪽이 링크를 닫았는지 `within` 안에 본다. 그 사이 온 프레임은 버린다. 닫히지 않았으면 읽는
    /// 스레드는 링크와 함께 남는다(시험 끝에 정리).
    pub(crate) fn closed_within(self, within: Duration) -> bool {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut peer = self;
            while peer.reader.read_frame().is_ok() {}
            let _closed = tx.send(());
        });
        rx.recv_timeout(within).is_ok()
    }
}

/// 가짜 상대의 포트와 그 연결 레코드 파일. 레코드(와 그 임시 폴더)는 상대 스레드가 연결을 받을
/// 때까지 쥔다.
#[derive(Clone, Debug)]
pub(crate) struct PeerAddress {
    pub(crate) port: u16,
    pub(crate) record: PathBuf,
}

/// 시험마다 새로 만들 필요가 없는 가짜 상대의 기기 키. 실제 데이터 루트 밖에 둔다.
pub(super) fn peer_key() -> remote_link::DeviceKey {
    // 이유: 시험 기기 키는 실행마다 같아도 된다. 동시에 처음 만들 때는 라이브러리가 먼저 게시한 키를 함께 읽는다(load_or_create).
    remote_link::device_key_in(&std::env::temp_dir().join_local("tasty-test-fake-peer-key"))
        .expect("fake peer device key")
}

/// 연결 하나를 받아 handshake v2 를 마치고 `attached_workspace` 를 보낸 뒤 `then` 을 하고 받는 쪽을
/// 넘긴다. 레코드는 임시 폴더에 둔다.
pub(crate) fn serve(
    gates: PeerGates,
    then: impl FnOnce(&PeerSide) + Send + 'static,
) -> (PeerAddress, Receiver<PeerSide>) {
    let dir = tempfile::tempdir().expect("record dir");
    let record = record_path_for(&dir.path().join_local("tasty.port"));
    serve_keeping(&record, Some(dir), INSTANCE, descriptor(), gates, then)
}

/// handshake v2 를 마친 뒤 `attached_workspace` 대신 `refusal` 을 첫 Control 로 보내고 받는 쪽을 넘기는
/// 상대(서버의 attach 거절). 레코드는 임시 폴더에 둔다.
pub(crate) fn refusing_peer(refusal: serde_json::Value) -> (PeerAddress, Receiver<PeerSide>) {
    peer_sending(refusal)
}

/// [`refusing_peer`] 와 같되 상대의 인스턴스 ID 를 정한다. 점유 거절이 자기 연결의 것인지는 이 값과 함께 정한다.
pub(crate) fn refusing_peer_as(
    instance: &'static str,
    refusal: serde_json::Value,
) -> (PeerAddress, Receiver<PeerSide>) {
    peer_sending_as(instance, refusal)
}

/// 터미널 하나가 있는 workspace 를 보내는 상대.
pub(crate) fn terminal_peer() -> (PeerAddress, Receiver<PeerSide>) {
    peer_sending(terminal_workspace())
}

/// 터미널 하나가 있는 workspace 의 `attached_workspace`.
pub(super) fn terminal_workspace() -> serde_json::Value {
    serde_json::json!({
        "event": "attached_workspace",
        "name": "remote",
        "tree": {"focused_pane": 11, "panes": [{"id": 11, "tabs": [{
            "id": 12, "active": true, "focused_surface": 13,
            "layout": {"type": "Leaf", "id": 13, "kind": "terminal"},
        }]}]},
        "surfaces": [{"remote_id": 13, "role": "terminal", "cols": 80, "rows": 24}],
    })
}

fn peer_sending(first: serde_json::Value) -> (PeerAddress, Receiver<PeerSide>) {
    peer_sending_as(INSTANCE, first)
}

fn peer_sending_as(
    instance: &'static str,
    first: serde_json::Value,
) -> (PeerAddress, Receiver<PeerSide>) {
    let dir = tempfile::tempdir().expect("record dir");
    let record = record_path_for(&dir.path().join_local("tasty.port"));
    serve_keeping(
        &record,
        Some(dir),
        instance,
        first,
        PeerGates::default(),
        |_| {},
    )
}

/// 상대가 handshake 뒤 보내는 빈 workspace 의 `attached_workspace`.
fn descriptor() -> serde_json::Value {
    serde_json::json!({
        "event": "attached_workspace",
        "name": "remote",
        "tree": null,
        "surfaces": [],
    })
}

/// [`serve`] 와 같되 레코드를 `record` 에 게시한다. 알려진 홈의 레코드 자리(`<home>/tasty.port`
/// 옆)에 두면 레코드 경로 없이 직접 포트로 건 연결이 찾는다.
pub(crate) fn serve_at(
    record: &Path,
    gates: PeerGates,
    then: impl FnOnce(&PeerSide) + Send + 'static,
) -> (PeerAddress, Receiver<PeerSide>) {
    serve_keeping(record, None, INSTANCE, descriptor(), gates, then)
}

fn serve_keeping(
    record: &Path,
    dir: Option<tempfile::TempDir>,
    instance: &'static str,
    first: serde_json::Value,
    gates: PeerGates,
    then: impl FnOnce(&PeerSide) + Send + 'static,
) -> (PeerAddress, Receiver<PeerSide>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let token = ConnectionToken::issue().expect("token");
    let publication = ConnectionRecord {
        port,
        token: token.clone(),
        instance_id: instance.into(),
    }
    .publish(record)
    .expect("publish the fake peer record");
    let config = AcceptConfig::new(peer_key(), instance, Some(token), Arc::new(AttachAll))
        .expect("instance id");
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (socket, _) = listener.accept().expect("accept");
        // 거는 쪽은 연결하기 전에 레코드를 읽었다.
        drop((publication, dir));
        let mut channel = RawChannel::from_tcp(socket).expect("channel");
        let Ok(line) = remote_link::read_first_line(
            &mut channel,
            remote_link::MAX_HANDSHAKE_LINE,
            Instant::now() + Duration::from_secs(10),
        ) else {
            return;
        };
        if let Some(gate) = gates.handshake
            && gate.recv().is_err()
        {
            return;
        }
        let Ok(accepted) = remote_link::accept_handshake(
            channel,
            &line,
            Vec::new(),
            &config,
            &AttemptCancel::new(),
        ) else {
            return;
        };
        let Accepted::Link(mut link) = accepted else {
            panic!("the fake peer accepts only attach links");
        };
        let (reader, writer) = link.take_ordered().expect("ordered channel");
        let peer = PeerSide {
            reader,
            writer,
            _link: link,
        };
        peer.control(&serde_json::to_vec(&first).unwrap());
        if let Some(gate) = gates.notice
            && gate.recv().is_err()
        {
            return;
        }
        then(&peer);
        let _sent = tx.send(peer);
    });
    (
        PeerAddress {
            port,
            record: record.to_path_buf(),
        },
        rx,
    )
}

/// [`serve`] 와 같되 레코드를 `home`(`TASTY_HOME`)의 레코드 자리에 게시한다. 레코드 경로 없이 직접
/// 포트로 건 연결(endpoint 결과·재동기화)이 연결 worker 에서 그 포트의 레코드를 찾는다. 한 홈에는
/// 레코드가 하나라 한 번에 한 상대만 둔다.
pub(crate) fn serve_in_home(
    home: &crate::test_support::TastyHomeGuard,
    gates: PeerGates,
    then: impl FnOnce(&PeerSide) + Send + 'static,
) -> (PeerAddress, Receiver<PeerSide>) {
    serve_at(
        &record_path_for(&home.path().join_local("tasty.port")),
        gates,
        then,
    )
}

/// handshake 와 `attached_workspace` 까지 보내고 받는 쪽을 넘기는 상대. 연결이 준비된 상태가 된다.
pub(crate) fn ready_peer() -> (PeerAddress, Receiver<PeerSide>) {
    serve(PeerGates::default(), |_| {})
}

/// [`serve_in_home`] 와 같되 상대의 인스턴스 ID 를 이 프로세스의 것으로 둔다. 거는 쪽의 handshake 가
/// 상대를 이 인스턴스 자신으로 판정해 연결이 자기 자신 거절로 끝난다. 포트는 이 인스턴스의 IPC 포트가
/// 아니므로 연결 전 자기 포트 검사에는 걸리지 않는다(SSH 너머의 자기 자신과 같은 자리).
pub(crate) fn serve_self_in_home(
    home: &crate::test_support::TastyHomeGuard,
) -> (PeerAddress, Receiver<PeerSide>) {
    serve_keeping(
        &record_path_for(&home.path().join_local("tasty.port")),
        None,
        tasty_ipc::instance::instance_id(),
        descriptor(),
        PeerGates::default(),
        |_| {},
    )
}
