use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use super::*;

/// 연결 하나에서 받을 요청에 하는 일.
enum Reply {
    Answer(Value),
    /// 그 요청을 읽은 뒤 연결을 끊는다.
    Close,
    /// 그 요청을 읽은 뒤 답하지 않고 연결을 [`SILENT_HOLD`] 동안 열어 둔다.
    Silent,
}
use Reply::{Answer, Close, Silent};

/// 답하지 않는 연결을 열어 두는 시간. 읽기 기한이 없는 클라이언트는 이만큼 멈춘다.
const SILENT_HOLD: Duration = Duration::from_secs(10);

/// 연결 하나에서 받을 요청 메서드와 하는 일.
type Script = Vec<(&'static str, Reply)>;

/// 연결마다 대본을 따르는 가짜 호스트. 받은 요청을 순서대로 남긴다.
fn host(scripts: Vec<Script>) -> (u16, Arc<Mutex<Vec<Value>>>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let server = std::thread::spawn(move || {
        for script in scripts {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            for (method, answer) in script {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let req: Value = serde_json::from_str(line.trim()).unwrap();
                assert_eq!(req["method"], method, "{req}");
                log.lock().unwrap().push(req.clone());
                let result = match answer {
                    Answer(result) => result,
                    Close => break,
                    Silent => {
                        std::thread::spawn(move || {
                            tasty_utils::time::sleep(SILENT_HOLD);
                            drop(w);
                        });
                        break;
                    }
                };
                let resp = json!({"jsonrpc": "2.0", "id": req["id"], "result": result});
                writeln!(w, "{resp}").unwrap();
            }
        }
    });
    (port, seen, server)
}

fn capabilities() -> Value {
    json!({"capabilities": [{
        "name": tasty_ipc::client::IDEMPOTENCY_CAPABILITY,
        "version": u32::MAX,
    }]})
}

fn reserve_request(wait: bool) -> JsonRpcRequest {
    JsonRpcRequest {
        jsonrpc: "2.0".into(),
        method: "agent.budget_reserve".into(),
        params: json!({"holder": "ci", "memory": "8Gi", "wait": wait, "request_key": "cli-7-1"}),
        id: Some(json!(1)),
        session_token: Some("t".into()),
        caller_agent_id: Some("a".into()),
        response_timeout_ms: None,
        idempotency_key: None,
    }
}

fn quick() -> Pace {
    Pace {
        heartbeat: Duration::from_millis(10),
        heartbeat_timeout: Duration::from_secs(5),
        retry: Duration::from_millis(10),
        read_deadline: Duration::from_millis(300),
    }
}

fn connector(port: u16) -> impl FnMut() -> Result<TcpStream> {
    move || Ok(TcpStream::connect(("127.0.0.1", port))?)
}

#[test]
fn a_lost_registration_answer_is_sent_again_with_the_same_key() {
    let (port, seen, server) = host(vec![
        vec![
            ("system.info", Answer(capabilities())),
            ("agent.budget_reserve", Close),
        ],
        vec![
            ("system.info", Answer(capabilities())),
            (
                "agent.budget_reserve",
                Answer(json!({"id": "b1", "state": "granted"})),
            ),
        ],
    ]);
    let mut out = Vec::new();
    let ok = follow_fake(connector(port), &reserve_request(false), quick(), |v| {
        out.push(v.clone());
        Ok(())
    })
    .unwrap();
    server.join().unwrap();
    assert!(ok);
    assert_eq!(out, vec![json!({"id": "b1", "state": "granted"})]);
    let keys: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "agent.budget_reserve")
        .map(|r| r["idempotency_key"].clone())
        .collect();
    assert_eq!(keys, vec![json!("cli-7-1"), json!("cli-7-1")]);
}

#[test]
fn a_wait_that_becomes_no_candidate_returns_its_reservation_and_fails() {
    let (port, seen, server) = host(vec![vec![
        ("system.info", Answer(capabilities())),
        (
            "agent.budget_reserve",
            Answer(json!({"id": "b1", "state": "waiting"})),
        ),
        (
            "agent.budget_get",
            Answer(
                json!({"id": "b1", "state": "waiting", "reasons": [{"reason": "no_candidate"}]}),
            ),
        ),
        ("agent.budget_release", Answer(json!({"released": true}))),
    ]]);
    let mut out = Vec::new();
    let ok = follow_fake(connector(port), &reserve_request(true), quick(), |v| {
        out.push(v.clone());
        Ok(())
    })
    .unwrap();
    server.join().unwrap();
    assert!(!ok, "same exit code as a no_candidate registration");
    assert_eq!(out.last(), Some(&no_candidate_response()));
    let released = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(released["params"], json!({"id": "b1"}));
}

#[test]
fn a_lost_heartbeat_answer_reconnects_and_keeps_the_id() {
    let (port, seen, server) = host(vec![
        vec![
            ("system.info", Answer(capabilities())),
            (
                "agent.budget_reserve",
                Answer(json!({"id": "b1", "state": "waiting"})),
            ),
            ("agent.budget_get", Close),
        ],
        vec![(
            "agent.budget_get",
            Answer(json!({"id": "b1", "state": "granted"})),
        )],
    ]);
    let mut out = Vec::new();
    let ok = follow_fake(connector(port), &reserve_request(true), quick(), |v| {
        out.push(v.clone());
        Ok(())
    })
    .unwrap();
    server.join().unwrap();
    assert!(ok);
    assert_eq!(out.last(), Some(&json!({"id": "b1", "state": "granted"})));
    let polls: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "agent.budget_get")
        .map(|r| r["params"].clone())
        .collect();
    assert_eq!(polls, vec![json!({"id": "b1", "heartbeat": true}); 2]);
}

#[test]
fn a_registration_answer_that_never_comes_is_sent_again_with_the_same_key() {
    let (port, seen, server) = host(vec![
        vec![
            ("system.info", Answer(capabilities())),
            ("agent.budget_reserve", Silent),
        ],
        vec![
            ("system.info", Answer(capabilities())),
            (
                "agent.budget_reserve",
                Answer(json!({"id": "b1", "state": "granted"})),
            ),
        ],
    ]);
    let started = Instant::now();
    let mut out = Vec::new();
    let ok = follow_fake(connector(port), &reserve_request(false), quick(), |v| {
        out.push(v.clone());
        Ok(())
    })
    .unwrap();
    assert!(
        started.elapsed() < SILENT_HOLD / 2,
        "waited for the open connection"
    );
    server.join().unwrap();
    assert!(ok);
    assert_eq!(out, vec![json!({"id": "b1", "state": "granted"})]);
    let keys: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "agent.budget_reserve")
        .map(|r| r["idempotency_key"].clone())
        .collect();
    assert_eq!(keys, vec![json!("cli-7-1"), json!("cli-7-1")]);
}

#[test]
fn a_heartbeat_answer_that_never_comes_is_asked_again_with_the_same_id() {
    let (port, seen, server) = host(vec![
        vec![
            ("system.info", Answer(capabilities())),
            (
                "agent.budget_reserve",
                Answer(json!({"id": "b1", "state": "waiting"})),
            ),
            ("agent.budget_get", Silent),
        ],
        vec![(
            "agent.budget_get",
            Answer(json!({"id": "b1", "state": "granted"})),
        )],
    ]);
    let started = Instant::now();
    let mut out = Vec::new();
    let ok = follow_fake(connector(port), &reserve_request(true), quick(), |v| {
        out.push(v.clone());
        Ok(())
    })
    .unwrap();
    assert!(
        started.elapsed() < SILENT_HOLD / 2,
        "waited for the open connection"
    );
    server.join().unwrap();
    assert!(ok);
    assert_eq!(out.last(), Some(&json!({"id": "b1", "state": "granted"})));
    let polls: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "agent.budget_get")
        .map(|r| r["params"].clone())
        .collect();
    assert_eq!(polls, vec![json!({"id": "b1", "heartbeat": true}); 2]);
}

#[test]
fn only_a_waiting_reservation_is_followed() {
    assert_eq!(
        waiting_id(&json!({"id": "b1", "state": "waiting"})),
        Some("b1".to_string())
    );
    assert_eq!(waiting_id(&json!({"id": "b1", "state": "granted"})), None);
    assert_eq!(waiting_id(&json!({"state": "no_candidate"})), None);
}

#[test]
fn the_heartbeat_keeps_the_caller_identity() {
    let poll = heartbeat_request(&reserve_request(true), "b1");
    assert_eq!(poll.method, "agent.budget_get");
    assert_eq!(poll.params, json!({ "id": "b1", "heartbeat": true }));
    assert_eq!(poll.session_token.as_deref(), Some("t"));
    assert_eq!(poll.caller_agent_id.as_deref(), Some("a"));
}

fn follow_fake(
    connect: impl FnMut() -> Result<TcpStream>,
    request: &JsonRpcRequest,
    pace: Pace,
    emit: impl FnMut(&Value) -> Result<()>,
) -> Result<bool> {
    follow(connect, request, pace, emit, IpcConnection::new)
}
