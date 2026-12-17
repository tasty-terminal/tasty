//! 준비한 응답을 돌려주는 로컬 HTTP 서버로 클라이언트를 확인한다.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use base64::Engine;
use sha2::{Digest, Sha256};
use tasty_hub::{Client, HubAddress, HubError, InstalledThemes};

struct Reply {
    status: &'static str,
    headers: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(value: &str) -> Self {
        Self {
            status: "200 OK",
            headers: String::new(),
            body: value.into(),
        }
    }

    fn file(text: &str, digest_of: &str) -> Self {
        let digest =
            base64::engine::general_purpose::STANDARD.encode(Sha256::digest(digest_of.as_bytes()));
        Self {
            status: "200 OK",
            headers: format!("Repr-Digest: sha-256=:{digest}:\r\n"),
            body: text.into(),
        }
    }
}

/// 요청을 온 순서대로 `replies`로 답하고, 받은 요청 줄을 돌려준다.
fn serve(replies: Vec<Reply>) -> (Client, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|reply| {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut lines = BufReader::new(stream.try_clone().expect("clone")).lines();
                let request = lines.next().expect("request line").expect("read");
                while lines
                    .next()
                    .is_some_and(|line| !line.expect("read").is_empty())
                {}
                write!(
                    stream,
                    "HTTP/1.1 {}\r\nConnection: close\r\nContent-Length: {}\r\n{}\r\n",
                    reply.status,
                    reply.body.len(),
                    reply.headers
                )
                .expect("write head");
                stream.write_all(&reply.body).expect("write body");
                request
            })
            .collect()
    });
    let address = HubAddress::parse(&format!("http://127.0.0.1:{port}"))
        .expect("valid")
        .expect("not empty");
    (Client::new(address, "0.0.0"), server)
}

fn detail(text: &str) -> Reply {
    let sha: String = Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Reply::json(&format!(
        r#"{{"id":"abc","latestVersion":{{"version":"1.2.0","file":{{"name":"ocean.toml","sha256":"{sha}","downloadUrl":"https://elsewhere.example.test/x"}}}}}}"#
    ))
}

const THEME: &str = "label = \"Ocean\"\n[palette]\nbase = \"#102331\"\n";

#[test]
fn lists_a_page_of_themes() {
    let (client, server) = serve(vec![Reply::json(
        r#"{"items":[
            {"id":"abc","name":"Oc\u202eean","summary":"Blue\u0007","owner":{"displayName":"kim"},"latestVersion":{"version":"1.2.0"},"new":1},
            {"id":"none","name":"n","summary":"","owner":{"displayName":"kim"},"latestVersion":null},
            {"id":"../x","name":"n","summary":"","owner":{"displayName":"kim"},"latestVersion":{"version":"1"}}
        ],"page":2,"limit":10,"total":21}"#,
    )]);
    let page = client.themes(" 바다 &x ", 2).expect("list");
    assert_eq!((page.page, page.pages), (2, 3));
    assert_eq!(page.themes.len(), 1);
    assert_eq!(page.themes[0].name, "Ocean");
    assert_eq!(page.themes[0].summary, "Blue");
    assert_eq!(page.themes[0].owner, "kim");
    assert_eq!(page.themes[0].version, "1.2.0");
    assert_eq!(
        server.join().expect("server"),
        [
            "GET /api/v1/items?kind=theme&sort=popular&page=2&limit=10&q=%EB%B0%94%EB%8B%A4+%26x HTTP/1.1"
        ]
    );
}

#[test]
fn downloads_from_the_configured_hub_and_installs() {
    let (client, server) = serve(vec![detail(THEME), Reply::file(THEME, THEME)]);
    let download = client.download_theme("abc").expect("download");
    let dir = tempfile::tempdir().expect("tempdir");
    let store = InstalledThemes::new(dir.path().join("themes"), client.address());
    assert_eq!(store.install(&download).expect("install"), "ocean");
    assert_eq!(store.list().expect("list")["abc"].version, "1.2.0");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("themes/ocean.toml")).expect("read"),
        THEME
    );
    assert_eq!(
        server.join().expect("server"),
        [
            "GET /api/v1/items/theme/abc HTTP/1.1",
            "GET /api/v1/items/theme/abc/versions/1.2.0/download HTTP/1.1"
        ]
    );
}

#[test]
fn a_file_unlike_the_record_is_refused() {
    let other = "label = \"Other\"";
    for file in [
        Reply::file(other, other),
        Reply::file(THEME, other),
        Reply::json(THEME),
    ] {
        let (client, server) = serve(vec![detail(THEME), file]);
        assert!(matches!(
            client.download_theme("abc"),
            Err(HubError::Mismatch)
        ));
        server.join().expect("server");
    }
}

#[test]
fn a_theme_this_app_cannot_read_is_refused() {
    let text = "[palette]\nbase = 3\n";
    let (client, server) = serve(vec![detail(text), Reply::file(text, text)]);
    assert!(matches!(
        client.download_theme("abc"),
        Err(HubError::Unreadable(_))
    ));
    server.join().expect("server");
}

#[test]
fn a_withdrawn_version_is_refused() {
    let mut file = Reply::file(THEME, THEME);
    file.headers.push_str("Tasty-Yanked: true\r\n");
    let (client, server) = serve(vec![detail(THEME), file]);
    assert!(matches!(
        client.download_theme("abc"),
        Err(HubError::Server(_))
    ));
    server.join().expect("server");
}

#[test]
fn errors_say_whether_the_hub_answered() {
    let unusable = [
        Reply {
            status: "503 Service Unavailable",
            headers: String::new(),
            body: Vec::new(),
        },
        Reply {
            status: "302 Found",
            headers: "Location: https://elsewhere.example.test/\r\n".into(),
            body: Vec::new(),
        },
        Reply::json("<html>"),
        Reply::json(&"x".repeat(2 * 1024 * 1024)),
    ];
    for reply in unusable {
        let (client, server) = serve(vec![reply]);
        assert!(matches!(client.themes("", 1), Err(HubError::Server(_))));
        // 큰 응답은 다 받기 전에 끊으므로 서버 쪽 쓰기가 실패할 수 있다.
        drop(server);
    }

    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let address = HubAddress::parse(&format!("http://127.0.0.1:{port}"))
        .expect("valid")
        .expect("not empty");
    assert!(matches!(
        Client::new(address, "0.0.0").themes("", 1),
        Err(HubError::Unreachable(_))
    ));
}
