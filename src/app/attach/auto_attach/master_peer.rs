//! 확인, workspace 만들기, attach를 한 포트에서 모두 받는 가짜 마스터. 시험 전용이다. 연결마다 스레드 하나가
//! 답하고, 만들기와 attach를 받은 차례대로 적어 둔다.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tasty_ipc::connection_record::{ConnectionRecord, ConnectionToken};
use tasty_ipc::remote_link::{
    self, AcceptConfig, Accepted, AttachRequest, AttachTarget, AttemptCancel, BulkRequest,
    DomainAccept, DomainPolicy, DomainReject, PeerInfo, RawChannel, RequestHandler,
};
use tasty_ipc::stream::StreamTag;

use super::attach_peer::{peer_key, terminal_workspace};

/// 첫 만들기가 주는 workspace ID. 그 뒤로 하나씩 는다.
pub(crate) const FIRST_CREATED: u32 = 41;

/// 가짜 마스터가 할 답. 문(gate)은 신호가 오거나 보내는 쪽이 버려질 때까지 그 답을 붙잡는다.
#[derive(Default)]
pub(crate) struct MasterScript {
    /// `system.info`와 `network.show`의 답.
    pub(crate) info: Value,
    pub(crate) graph: Value,
    /// 첫 요청 채널의 handshake 응답 전.
    pub(crate) handshake: Option<Receiver<()>>,
    /// 첫 만들기를 적은 뒤, 답하기 전.
    pub(crate) creation: Option<Receiver<()>>,
    /// attach를 차례대로 거절할 이유. 다 쓰면 받는다.
    pub(crate) refusals: Vec<&'static str>,
}

struct Shared {
    script: Mutex<MasterScript>,
    refusals: Mutex<VecDeque<&'static str>>,
    creations: Mutex<u32>,
    /// 멱등 키마다 만든 workspace.
    keyed: Mutex<HashMap<String, u32>>,
    attached: Mutex<Vec<u32>>,
    /// 만들기를 받을 때마다, 요청 채널이 끝날 때마다 알린다.
    events: Mutex<Sender<MasterEvent>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MasterEvent {
    /// 요청 채널의 첫 줄을 받았다.
    Asked,
    /// 만들기 요청을 받았다.
    Creating,
    /// 요청 채널이 끝났다.
    AskEnded,
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().expect("the fake master never panics in a lock")
}

impl Shared {
    fn tell(&self, event: MasterEvent) {
        let _received = lock(&self.events).send(event);
    }
}

impl DomainPolicy for Shared {
    fn accept_attach(&self, request: &AttachRequest<'_>) -> Result<DomainAccept, DomainReject> {
        if let AttachTarget::Workspace(workspace) = AttachTarget::parse(request.ext())? {
            lock(&self.attached).push(workspace);
        }
        Ok(DomainAccept {
            client_id: Some(7),
            ..DomainAccept::default()
        })
    }

    fn accept_bulk(&self, _request: &BulkRequest<'_>) -> Result<DomainAccept, DomainReject> {
        Err(DomainReject::new(remote_link::BULK_OUTSIDE_PARENT))
    }
}

impl RequestHandler for Shared {
    fn handle(&self, _peer: &PeerInfo, method: &str, params: Value) -> Result<Value, Value> {
        assert_eq!(method, "workspace.create");
        // 답이 늦어 같은 키로 다시 물은 요청에는 처음 만든 것을 답한다.
        let key = params["idempotency_key"].as_str().map(str::to_owned);
        let known = key
            .as_ref()
            .and_then(|key| lock(&self.keyed).get(key).copied());
        if let Some(made) = known {
            return Ok(json!({"id": made}));
        }
        let made = {
            let mut creations = lock(&self.creations);
            *creations += 1;
            FIRST_CREATED + *creations - 1
        };
        if let Some(key) = key {
            lock(&self.keyed).insert(key, made);
        }
        let gate = lock(&self.script).creation.take();
        self.tell(MasterEvent::Creating);
        if let Some(gate) = gate {
            let _opened = gate.recv();
        }
        Ok(json!({"id": made}))
    }
}

/// 떠 있는 가짜 마스터를 보는 쪽.
pub(crate) struct MasterPeer {
    pub(crate) port: u16,
    pub(crate) events: Receiver<MasterEvent>,
    shared: Arc<Shared>,
}

impl MasterPeer {
    pub(crate) fn creations(&self) -> u32 {
        *lock(&self.shared.creations)
    }

    /// attach가 부른 workspace. 받은 차례대로다.
    pub(crate) fn attached(&self) -> Vec<u32> {
        lock(&self.shared.attached).clone()
    }
}

/// `script`대로 답하는 마스터를 띄우고 `record`에 레코드를 게시한다.
pub(crate) fn serve_master(
    record: &Path,
    instance: &'static str,
    script: MasterScript,
) -> MasterPeer {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let token = ConnectionToken::issue().expect("token");
    ConnectionRecord {
        port,
        token: token.clone(),
        instance_id: instance.into(),
    }
    .publish(record)
    .map(std::mem::forget)
    .expect("publish the fake master record");
    let (events, received) = channel();
    let shared = Arc::new(Shared {
        refusals: Mutex::new(script.refusals.iter().copied().collect()),
        script: Mutex::new(script),
        creations: Mutex::default(),
        keyed: Mutex::default(),
        attached: Mutex::default(),
        events: Mutex::new(events),
    });
    let config = AcceptConfig::new(peer_key(), instance, Some(token), shared.clone())
        .expect("instance id")
        .with_caps(vec![remote_link::NET_REQUEST_CAPABILITY.to_owned()])
        .expect("capability name");
    let config = Arc::new(config);
    let answering = shared.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let (shared, config) = (answering.clone(), config.clone());
            let socket = socket.expect("accept");
            std::thread::spawn(move || answer(socket, &shared, &config));
        }
    });
    MasterPeer {
        port,
        events: received,
        shared,
    }
}

fn answer(socket: std::net::TcpStream, shared: &Shared, config: &AcceptConfig) {
    let mut plain = socket.try_clone().expect("socket");
    let mut channel = RawChannel::from_tcp(socket).expect("channel");
    let Ok(line) = remote_link::read_first_line(
        &mut channel,
        remote_link::MAX_HANDSHAKE_LINE,
        Instant::now() + Duration::from_secs(10),
    ) else {
        return;
    };
    if let Some(method) = plain_method(&line) {
        let result = match method.as_str() {
            "system.info" => lock(&shared.script).info.clone(),
            "network.show" => lock(&shared.script).graph.clone(),
            other => panic!("the fake master was asked {other}"),
        };
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": result});
        std::io::Write::write_all(&mut plain, format!("{answer}\n").as_bytes()).expect("answer");
        return;
    }
    let gate = lock(&shared.script).handshake.take();
    if let Some(gate) = gate {
        shared.tell(MasterEvent::Asked);
        let _opened = gate.recv();
    }
    match remote_link::accept_handshake(channel, &line, Vec::new(), config, &AttemptCancel::new()) {
        Ok(Accepted::Request(server)) => {
            let _peer_closed = server.serve(shared);
            shared.tell(MasterEvent::AskEnded);
        }
        Ok(Accepted::Link(mut link)) => {
            let (mut reader, writer) = link.take_ordered().expect("ordered channel");
            let first = match lock(&shared.refusals).pop_front() {
                Some(reason) => json!({"event": "attach_error", "reason": reason, "holder": null}),
                None => terminal_workspace(),
            };
            let _peer_closed = writer.write_frame(StreamTag::Control, first.to_string().as_bytes());
            // 링크는 거는 쪽이 닫을 때까지 둔다.
            while reader.read_frame().is_ok() {}
        }
        Ok(Accepted::Bulk(_)) => {}
        // 그만둔 시도는 handshake 도중에 소켓을 닫는다.
        Err(_) => shared.tell(MasterEvent::AskEnded),
    }
}

/// 첫 줄이 handshake가 아닌 일반 JSON-RPC 요청이면 그 method.
fn plain_method(line: &[u8]) -> Option<String> {
    let request: Value = serde_json::from_slice(line).ok()?;
    let method = request["method"].as_str()?;
    (method != remote_link::STREAM_OPEN_METHOD).then(|| method.to_owned())
}
