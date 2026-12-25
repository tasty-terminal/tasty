//! 127.0.0.1에서만 듣는 가짜 Hub와 가짜 키 저장소. 실제 Hub, 키 저장소, 브라우저는 쓰지 않는다.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tasty_hub_account::{Item, KeyError, KeyStore};
use url::Url;
use zeroize::Zeroizing;

use super::stored::Stored;

pub(crate) const ACCOUNT: &str = "00000000-0000-4000-8000-000000000001";
pub(crate) const OTHER_ACCOUNT: &str = "00000000-0000-4000-8000-000000000002";
/// 토큰과 코드에 들어 있는 눈에 띄는 값.
pub(crate) const SECRET: &str = "SECRET-93";

#[derive(Default)]
struct HubState {
    /// 받은 요청의 경로와 본문. 판정하기 전에 적는다.
    requests: Vec<(String, String)>,
    /// 이 경로의 요청을 이 상태와 본문으로 거절한다.
    refuse: HashMap<&'static str, (u16, String)>,
    /// 이 경로의 다음 요청을 처리한 뒤 답을 손잡이가 사라질 때까지 붙잡는다.
    hold: HashMap<&'static str, (Sender<()>, Receiver<()>)>,
    /// 이 경로의 다음 요청에 답하지 않고 끊는다. 참이면 처리한 뒤다.
    cut: Vec<(&'static str, bool)>,
    stored: Stored,
    issued: usize,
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
pub(crate) struct FakeHub {
    pub(crate) url: String,
    state: Arc<Mutex<HubState>>,
    /// 듣는 스레드가 쓰는 사본에는 없다.
    _listening: Option<Arc<Listening>>,
}

pub(crate) const TOKEN: &str = "/api/v1/app-auth/token";
pub(crate) const REVOKE: &str = "/api/v1/app-auth/revoke";
/// 저장 칸의 요청은 메서드와 함께 적는다.
pub(crate) const OVERVIEW: &str = "GET /api/v1/me/settings";

impl FakeHub {
    pub(crate) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("an address");
        let closed = Arc::new(AtomicBool::new(false));
        let serving = Self {
            url: format!("http://{address}"),
            state: Arc::default(),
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
                if closed.load(Ordering::SeqCst) {
                    return;
                }
                let hub = serving.clone();
                std::thread::spawn(move || hub.serve(stream));
            }
        });
        hub
    }

    fn state(&self) -> MutexGuard<'_, HubState> {
        self.state.lock().expect("the fake hub")
    }

    pub(crate) fn count(&self, path: &str) -> usize {
        let state = self.state();
        state.requests.iter().filter(|(p, _)| p == path).count()
    }

    /// 길에서 늦어진 요청이 이제 닿는다. `nth`는 이 경로로 받은 순서다. 답의 상태를 준다.
    pub(crate) fn arrives(&self, path: &'static str, nth: usize) -> u16 {
        let mut state = self.state();
        let mut sent = state.requests.iter().filter(|(own, _)| own == path);
        let body = sent.nth(nth).expect("a request").1.clone();
        let (method, line) = path.split_once(' ').expect("a method");
        let settings = line
            .strip_prefix("/api/v1/me/settings")
            .expect("a slot path");
        state.stored.answer(method, settings, None, &body).0
    }

    pub(crate) fn refuse(&self, path: &'static str, status: u16, body: &str) {
        self.state().refuse.insert(path, (status, body.to_owned()));
    }

    pub(crate) fn accept(&self, path: &'static str) {
        self.state().refuse.remove(path);
    }

    /// 로그인이 Hub에서 끝난 것처럼 답한다.
    pub(crate) fn end_login(&self) {
        self.refuse(OVERVIEW, 401, r#"{"code":"unauthorized"}"#);
        self.refuse(TOKEN, 400, r#"{"error":"invalid_grant"}"#);
    }

    /// 다음 요청 하나의 답을 잃는다. `after`면 요청은 처리한다. 여러 번 부르면 부른 차례대로 하나씩이다.
    pub(crate) fn cut(&self, path: &'static str, after: bool) {
        self.state().cut.push((path, after));
    }

    /// 저장 칸을 보거나 다른 기기로서 바꾼다.
    pub(crate) fn stored<T>(&self, use_it: impl FnOnce(&mut Stored) -> T) -> T {
        use_it(&mut self.state().stored)
    }

    /// 돌려준 첫 값은 `path`의 요청을 받았다는 알림, 둘째 값은 버리면 답을 풀어 주는 손잡이다.
    pub(crate) fn hold(&self, path: &'static str) -> (Receiver<()>, Sender<()>) {
        let (held, holding) = channel();
        let (release, released) = channel();
        self.state().hold.insert(path, (held, released));
        (holding, release)
    }

    /// 브라우저에서 승인한다. 돌려준 스레드는 앱이 보낸 문서를 준다.
    pub(crate) fn approve(&self, address: &str) -> std::thread::JoinHandle<String> {
        assert!(address.starts_with(&self.url), "another hub");
        browse(address, &[("code", &format!("code-{SECRET}"))])
    }

    pub(crate) fn deny(&self, address: &str) -> std::thread::JoinHandle<String> {
        browse(address, &[("error", "access_denied")])
    }

    fn serve(&self, mut stream: TcpStream) {
        let Some((method, path, if_match, body)) = read_request(&stream) else {
            return;
        };
        let settings = path.strip_prefix("/api/v1/me/settings").map(str::to_owned);
        let path = match settings {
            Some(_) => format!("{method} {path}"),
            None => path,
        };
        let (refused, held, cut) = {
            let mut state = self.state();
            state.requests.push((path.clone(), body.clone()));
            let cut = state.cut.iter().position(|(own, _)| *own == path);
            let cut = cut.map(|at| state.cut.remove(at).1);
            if cut == Some(false) {
                return;
            }
            let mut refused = state.refuse.get(path.as_str()).cloned();
            if let Some(settings) = settings
                && refused.is_none()
            {
                refused = Some(state.stored.answer(&method, &settings, if_match, &body));
            }
            (refused, state.hold.remove(path.as_str()), cut)
        };
        if let Some((holding, released)) = held {
            holding.send(()).ok();
            released.recv().ok();
        }
        if cut.is_some() {
            return;
        }
        let (status, body) = refused.unwrap_or_else(|| match path.as_str() {
            TOKEN => (200, self.tokens()),
            REVOKE => (200, "{}".to_owned()),
            _ => (404, "{}".to_owned()),
        });
        let answer = format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        // 앱이 기다리기를 그만뒀을 수 있다.
        stream.write_all(answer.as_bytes()).ok();
    }

    fn tokens(&self) -> String {
        let mut state = self.state();
        state.issued += 1;
        let n = state.issued;
        serde_json::json!({
            "access_token": format!("access-{n}-{SECRET}"),
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": format!("refresh-{n}-{SECRET}"),
            "scope": "settings-slots",
            "account_id": state.stored.account(),
        })
        .to_string()
    }
}

/// 로그인 주소의 `name` 값.
pub(crate) fn query(address: &str, name: &str) -> String {
    let url = Url::parse(address).expect("the sign-in address");
    let found = url.query_pairs().find(|(key, _)| key == name);
    found.expect(name).1.into_owned()
}

fn browse(address: &str, answer: &[(&str, &str)]) -> std::thread::JoinHandle<String> {
    let mut url = Url::parse(&query(address, "redirect_uri")).expect("the callback");
    url.query_pairs_mut()
        .extend_pairs(answer)
        .append_pair("state", &query(address, "state"));
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    std::thread::spawn(move || {
        let host = format!("127.0.0.1:{}", url.port().expect("a port"));
        let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        let mut stream = TcpStream::connect(&host).expect("the port of the app");
        let request = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).expect("send");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("a page");
        answer.split_once("\r\n\r\n").expect("a head").1.to_owned()
    })
}

/// 메서드, 경로, `If-Match`의 세대, 본문.
fn read_request(stream: &TcpStream) -> Option<(String, String, Option<u64>, String)> {
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split(' ');
    let (method, path) = (words.next()?.to_owned(), words.next()?.to_owned());
    let (mut length, mut if_match) = (0, None);
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let Some((name, value)) = header.trim_end().split_once(": ") else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().ok()?;
        } else if name.eq_ignore_ascii_case("if-match") {
            if_match = value.trim_matches('"').parse().ok();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((method, path, if_match, String::from_utf8(body).ok()?))
}

#[derive(Default)]
pub(crate) struct StoreState {
    pub(crate) items: HashMap<Item, Vec<u8>>,
    /// 여는 것을 포함한 모든 호출.
    pub(crate) calls: usize,
    pub(crate) open_error: Option<KeyError>,
    pub(crate) delete_error: Option<KeyError>,
    pub(crate) set_error: Option<KeyError>,
    /// 데이터 키를 쓰는 것만 거부한다.
    pub(crate) data_key_error: Option<KeyError>,
    /// 다음 쓰기를 손잡이가 사라질 때까지 붙잡는다.
    hold_set: Option<(Sender<()>, Receiver<()>)>,
}

#[derive(Clone, Default)]
pub(crate) struct FakeStore(Arc<Mutex<StoreState>>);

impl FakeStore {
    pub(crate) fn state(&self) -> MutexGuard<'_, StoreState> {
        self.0.lock().expect("the fake store")
    }

    /// 답하지 않는 키 저장소. 돌려준 값의 뜻은 [`FakeHub::hold_revoke`]와 같다.
    pub(crate) fn hold_set(&self) -> (Receiver<()>, Sender<()>) {
        let (held, holding) = channel();
        let (release, released) = channel();
        self.state().hold_set = Some((held, released));
        (holding, release)
    }

    fn call(&self) -> MutexGuard<'_, StoreState> {
        let mut state = self.state();
        state.calls += 1;
        state
    }
}

impl KeyStore for FakeStore {
    fn open(&mut self) -> Result<(), KeyError> {
        self.call().open_error.clone().map_or(Ok(()), Err)
    }

    fn get(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        let found = self.call().items.get(&item).cloned();
        found.map(Zeroizing::new).ok_or(KeyError::Missing)
    }

    fn set(&mut self, item: Item, secret: &[u8]) -> Result<(), KeyError> {
        let held = self.call().hold_set.take();
        if let Some((holding, released)) = held {
            holding.send(()).ok();
            released.recv().ok();
        }
        let mut state = self.state();
        let own = state
            .data_key_error
            .as_ref()
            .filter(|_| item == Item::DataKey);
        if let Some(error) = state.set_error.as_ref().or(own) {
            return Err(error.clone());
        }
        state.items.insert(item, secret.to_vec());
        Ok(())
    }

    fn delete(&mut self, item: Item) -> Result<(), KeyError> {
        let mut state = self.call();
        if let Some(error) = &state.delete_error {
            return Err(error.clone());
        }
        state.items.remove(&item).map(drop).ok_or(KeyError::Missing)
    }
}
