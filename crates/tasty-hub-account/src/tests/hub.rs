//! 127.0.0.1에서만 듣는 가짜 Hub와 가짜 브라우저. 받은 요청은 판정하기 전에 모두 적는다.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tasty_account_hub::Uuid;
use url::Url;

use crate::tests::stored::Stored;

pub const TOKEN: &str = "POST /api/v1/app-auth/token";
pub const REVOKE: &str = "POST /api/v1/app-auth/revoke";
pub const OVERVIEW: &str = "GET /api/v1/me/settings";

#[derive(Debug, Clone)]
pub struct Request {
    /// 메서드와 경로.
    pub line: String,
    pub bearer: Option<String>,
    pub if_match: Option<String>,
    pub body: String,
}

impl Request {
    /// `If-Match`의 세대.
    pub fn generation(&self) -> u64 {
        let text = self.if_match.as_deref().expect("If-Match");
        text.trim_matches('"').parse().expect("a generation")
    }

    pub fn field(&self, name: &str) -> Option<String> {
        let mut fields = url::form_urlencoded::parse(self.body.as_bytes());
        let found = fields.find(|(key, _)| key == name);
        found.map(|(_, value)| value.into_owned())
    }
}

type Change = Box<dyn FnOnce(&mut Stored) + Send>;

/// 다음 요청 하나를 다르게 다룬다.
pub enum Next {
    /// 요청을 처리하고 답을 보내지 않는다.
    LoseAnswer,
    /// 요청을 받지 못한 것처럼 처리하지 않고 끊는다.
    Cut,
    /// 처리하지 않고 끊은 뒤 더는 연결을 받지 않는다.
    Stop,
    /// 처리하지 않고 이 상태로 답한 뒤 더는 연결을 받지 않는다.
    Last(u16),
    /// 처리하기 전에 다른 기기가 바꾼다.
    Before(Change),
    /// 처리한 뒤 답하기 전에 다른 기기가 바꾼다.
    After(Change),
    /// 처리한 뒤 다른 기기가 바꾸고, 답은 보내지 않는다.
    LoseAfter(Change),
    /// 처리하지 않고 이 상태로 답한다. 둘째 값은 `Retry-After`다.
    Refuse(u16, Option<u64>, String),
    /// 요청을 처리한 뒤 풀어 줄 때까지 답을 붙잡는다. 붙잡으면 알린다.
    Hold(Sender<()>, Receiver<()>),
}

struct Connection {
    account: Uuid,
    refresh: String,
    /// 바로 앞의 refresh token. 여유 시간 안이라 보고 지금 쌍을 준다.
    previous: Option<String>,
    access: String,
    ended: bool,
}

pub struct State {
    pub requests: Vec<Request>,
    pub next: VecDeque<(&'static str, Next)>,
    codes: Vec<(String, String, Uuid)>,
    connections: Vec<Connection>,
    accounts: HashMap<Uuid, Stored>,
    stopped: bool,
    issued: usize,
    /// 토큰의 앞부분. 비밀이 새는지 볼 때 눈에 띄는 값으로 바꾼다.
    pub prefix: String,
}

/// 마지막 손잡이와 함께 사라져 듣기를 끝낸다. 없으면 듣는 스레드가 시험이 끝난 뒤에도 포트를 쥐고 있다.
struct Listening {
    address: SocketAddr,
    closed: Arc<AtomicBool>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // 연결 하나가 기다리는 accept를 깨운다. 실패하면 듣는 쪽이 이미 끝났다.
        drop(TcpStream::connect(self.address));
    }
}

#[derive(Clone)]
pub struct FakeHub {
    pub url: String,
    state: Arc<Mutex<State>>,
    /// 듣는 스레드가 쓰는 사본에는 없다.
    _listening: Option<Arc<Listening>>,
}

impl FakeHub {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        let closed = Arc::new(AtomicBool::new(false));
        let serving = Self {
            url: format!("http://{address}"),
            state: Arc::new(Mutex::new(State {
                requests: Vec::new(),
                next: VecDeque::new(),
                codes: Vec::new(),
                connections: Vec::new(),
                accounts: HashMap::new(),
                stopped: false,
                issued: 0,
                prefix: "t".to_owned(),
            })),
            _listening: None,
        };
        let hub = Self {
            _listening: Some(Arc::new(Listening {
                address,
                closed: closed.clone(),
            })),
            ..serving.clone()
        };
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = serving.clone();
                if closed.load(Ordering::SeqCst) || hub.state().stopped {
                    return;
                }
                std::thread::spawn(move || hub.serve(stream));
            }
        });
        hub
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the fake hub")
    }

    pub fn next(&self, line: &'static str, next: Next) {
        self.state().next.push_back((line, next));
    }

    /// 다음 답을 붙잡는다. 돌려준 것의 첫째는 붙잡았다는 알림, 둘째는 풀어 주는 손잡이다.
    pub fn hold(&self, line: &'static str) -> (Receiver<()>, Sender<()>) {
        let (held, holding) = mpsc::channel();
        let (release, released) = mpsc::channel();
        self.next(line, Next::Hold(held, released));
        (holding, release)
    }

    pub fn count(&self, line: &str) -> usize {
        let state = self.state();
        state.requests.iter().filter(|r| r.line == line).count()
    }

    /// 계정의 저장 칸을 보거나 다른 기기로서 바꾼다.
    pub fn stored<T>(&self, account: Uuid, use_it: impl FnOnce(&mut Stored) -> T) -> T {
        let mut state = self.state();
        let stored = state.accounts.entry(account);
        use_it(stored.or_insert_with(|| Stored::new(account)))
    }

    /// 메서드가 `method`로 시작하는 요청의 수. 로그인의 요청은 세지 않는다.
    pub fn settings_requests(&self, method: &str) -> usize {
        let state = self.state();
        let requests = state.requests.iter();
        let settings = requests.filter(|r| r.line.contains("/me/settings"));
        settings.filter(|r| r.line.starts_with(method)).count()
    }

    /// 다시 연결할 수 없을 때까지 기다린다.
    fn stop(&self) {
        self.state().stopped = true;
        let address = self.url.strip_prefix("http://").expect("an address");
        while TcpStream::connect(address).is_ok() {
            tasty_utils::time::sleep(Duration::from_millis(1));
        }
    }

    /// 살아 있는 연결의 수.
    pub fn connected(&self) -> usize {
        let state = self.state();
        state.connections.iter().filter(|c| !c.ended).count()
    }

    /// 연결을 모두 끊는다. 앱은 다음 갱신에서 `invalid_grant`를 받는다.
    pub fn end_all(&self) {
        for connection in &mut self.state().connections {
            connection.ended = true;
        }
    }

    /// 지금 access token을 모두 만료시킨다. 앱은 401을 받고 갱신한다.
    pub fn expire_access(&self) {
        for connection in &mut self.state().connections {
            connection.access.clear();
        }
    }

    fn serve(&self, mut stream: TcpStream) {
        let Some(request) = read_request(&stream) else {
            return;
        };
        let next = {
            let mut state = self.state();
            state.requests.push(request.clone());
            let at = state
                .next
                .iter()
                .position(|(line, _)| *line == request.line);
            at.and_then(|at| state.next.remove(at))
        };
        let (status, headers, body) = match next.map(|(_, next)| next) {
            Some(Next::Refuse(status, wait, body)) => {
                let wait = wait.map(|wait| format!("Retry-After: {wait}\r\n"));
                (status, wait.unwrap_or_default(), body)
            }
            Some(Next::Last(status)) => {
                self.stop();
                (status, String::new(), String::new())
            }
            Some(Next::LoseAnswer) => {
                self.answer(&request);
                return;
            }
            Some(Next::Cut) => return,
            Some(Next::Stop) => return self.stop(),
            Some(Next::LoseAfter(change)) => {
                self.answer(&request);
                self.change(&request, change);
                return;
            }
            Some(Next::Before(change)) => {
                self.change(&request, change);
                let (status, body) = self.answer(&request);
                (status, String::new(), body)
            }
            Some(Next::After(change)) => {
                let (status, body) = self.answer(&request);
                self.change(&request, change);
                (status, String::new(), body)
            }
            Some(Next::Hold(held, released)) => {
                let (status, body) = self.answer(&request);
                held.send(()).ok();
                // 시험이 먼저 끝나면 손잡이가 사라져 풀린다.
                released.recv().ok();
                (status, String::new(), body)
            }
            None => {
                let (status, body) = self.answer(&request);
                (status, String::new(), body)
            }
        };
        let answer = format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n{body}",
            body.len()
        );
        // 앱이 기다리기를 그만뒀을 수 있다.
        stream.write_all(answer.as_bytes()).ok();
    }

    fn change(&self, request: &Request, change: Change) {
        let account = self.state().account_of(request).expect("signed in");
        self.stored(account, change);
    }

    fn answer(&self, request: &Request) -> (u16, String) {
        let mut state = self.state();
        match request.line.as_str() {
            TOKEN => state.token(request),
            REVOKE => {
                let token = request.field("token").unwrap_or_default();
                for connection in &mut state.connections {
                    let previous = connection.previous.as_deref() == Some(&token);
                    connection.ended |= connection.refresh == token || previous;
                }
                (200, "{}".to_owned())
            }
            line if line.contains("/me/settings") => match state.account_of(request) {
                Some(account) => {
                    let stored = state.accounts.entry(account);
                    stored
                        .or_insert_with(|| Stored::new(account))
                        .answer(request)
                }
                None => (401, r#"{"code":"unauthorized"}"#.to_owned()),
            },
            _ => (404, "{}".to_owned()),
        }
    }

    /// 브라우저에서 `account`로 승인한다. 돌려준 스레드는 앱이 보낸 페이지를 준다.
    pub fn approve(&self, authorize: &str, account: Uuid) -> std::thread::JoinHandle<String> {
        let (redirect, login_state) = self.read_authorize(authorize);
        let mut state = self.state();
        state.issued += 1;
        let code = format!("{}-code-{}", state.prefix, state.issued);
        state.codes.push((code.clone(), redirect.clone(), account));
        browse(&redirect, &[("code", &code), ("state", &login_state)])
    }

    /// 브라우저에서 거절했거나 Hub가 요청을 거절했다.
    pub fn refuse(&self, authorize: &str, error: &str) -> std::thread::JoinHandle<String> {
        let (redirect, state) = self.read_authorize(authorize);
        browse(&redirect, &[("error", error), ("state", &state)])
    }

    fn read_authorize(&self, authorize: &str) -> (String, String) {
        assert!(authorize.starts_with(&self.url), "another hub");
        let url = Url::parse(authorize).expect("the login address");
        let value = |name: &str| {
            let found = url.query_pairs().find(|(key, _)| key == name);
            found.expect(name).1.into_owned()
        };
        assert_eq!(value("client_id"), "tasty-desktop");
        let redirect = value("redirect_uri");
        assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
        (redirect, value("state"))
    }
}

impl State {
    fn token(&mut self, request: &Request) -> (u16, String) {
        let refused = || (400, r#"{"error":"invalid_grant"}"#.to_owned());
        let fresh = self.issued + 1;
        let refresh = format!("{}-refresh-{fresh}", self.prefix);
        let access = format!("{}-access-{fresh}", self.prefix);
        let at = if request.field("grant_type").as_deref() == Some("authorization_code") {
            let (code, redirect) = (request.field("code"), request.field("redirect_uri"));
            let at = self.codes.iter().position(|(known, uri, _)| {
                Some(known) == code.as_ref() && Some(uri) == redirect.as_ref()
            });
            let Some(at) = at else { return refused() };
            let (_, _, account) = self.codes.remove(at);
            self.issued = fresh;
            self.connections.push(Connection {
                account,
                refresh,
                previous: None,
                access,
                ended: false,
            });
            self.connections.len() - 1
        } else {
            let sent = request.field("refresh_token");
            let at = self.connections.iter().position(|c| {
                !c.ended && (Some(&c.refresh) == sent.as_ref() || c.previous == sent)
            });
            let Some(at) = at else { return refused() };
            let connection = &mut self.connections[at];
            if Some(&connection.refresh) == sent.as_ref() {
                connection.previous = sent;
                connection.refresh = refresh;
                connection.access = access;
                self.issued = fresh;
            }
            at
        };
        let Connection {
            account,
            refresh,
            access,
            ..
        } = &self.connections[at];
        let body = serde_json::json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": refresh,
            "scope": "settings-slots",
            "account_id": account.to_string(),
        });
        (200, body.to_string())
    }

    fn account_of(&self, request: &Request) -> Option<Uuid> {
        let known = |c: &&Connection| !c.ended && Some(&c.access) == request.bearer.as_ref();
        self.connections.iter().find(known).map(|c| c.account)
    }
}

/// 콜백 주소를 연다. 앱이 답할 때까지 기다렸다가 페이지를 돌려준다.
fn browse(redirect: &str, query: &[(&str, &str)]) -> std::thread::JoinHandle<String> {
    let url = Url::parse_with_params(redirect, query).expect("the callback");
    std::thread::spawn(move || {
        let host = format!("127.0.0.1:{}", url.port().expect("a port"));
        let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        let mut stream = TcpStream::connect(&host).expect("the port of the app");
        let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("a page");
        let body = answer.split_once("\r\n\r\n").expect("a head").1;
        body.to_owned()
    })
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split(' ');
    let line = format!("{} {}", parts.next()?, parts.next()?);
    let (mut bearer, mut if_match, mut length) = (None, None, 0);
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.trim_end().split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => length = value.parse().ok()?,
            "authorization" => bearer = value.strip_prefix("Bearer ").map(str::to_owned),
            "if-match" => if_match = Some(value.to_owned()),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        line,
        bearer,
        if_match,
        body: String::from_utf8(body).ok()?,
    })
}
