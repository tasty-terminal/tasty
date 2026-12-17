//! 로컬 HTTP 서버를 hub로 두고 영역의 상태 전이를 확인한다.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use base64::Engine;
use sha2::{Digest, Sha256};

use super::*;

const THEME: &str = "label = \"Ocean\"\n[palette]\nbase = \"#102331\"\n";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn list() -> String {
    r#"{"items":[{"id":"abc","name":"Ocean","summary":"","owner":{"displayName":"mina"},
        "latestVersion":{"version":"1.0.0"}}],"page":1,"limit":10,"total":1}"#
        .into()
}

fn detail() -> String {
    let sha = hex(&Sha256::digest(THEME));
    format!(
        r#"{{"id":"abc","latestVersion":{{"version":"1.0.0","file":{{"name":"ocean.toml","sha256":"{sha}","downloadUrl":"x"}}}}}}"#
    )
}

/// `bodies`를 차례로 답하는 hub. 그 뒤의 연결은 거절된다.
fn hub(bodies: Vec<String>) -> HubAddress {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for body in bodies {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut lines = BufReader::new(stream.try_clone().expect("clone")).lines();
            while lines
                .next()
                .is_some_and(|line| !line.expect("read").is_empty())
            {}
            let digest =
                base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body.as_bytes()));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\nRepr-Digest: sha-256=:{digest}:\r\n\r\n{body}",
                body.len()
            )
            .expect("write");
        }
    });
    HubAddress::parse(&format!("http://127.0.0.1:{port}"))
        .expect("valid")
        .expect("not empty")
}

/// 진행 중인 작업이 끝날 때까지 거둔다.
fn settle(themes: &mut HubThemes) -> Option<Finished> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let finished = themes.poll();
        if finished.is_some() || (themes.loading.is_none() && themes.changing.is_none()) {
            return finished;
        }
        assert!(std::time::Instant::now() < deadline, "the worker is stuck");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_theme_is_found_installed_and_removed() {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![list(), detail(), THEME.into()]);
    let mut themes = HubThemes::with_dir(address, dir.clone(), "mocha".into());
    let ctx = egui::Context::default();
    assert!(matches!(themes.listing, Listing::Closed));

    themes.search(&ctx);
    assert!(matches!(themes.listing, Listing::Loading));
    assert_eq!(settle(&mut themes), None);
    assert!(matches!(&themes.listing, Listing::Ready(page) if page.themes[0].id == "abc"));

    themes.change("abc", Change::Install, &ctx);
    assert_eq!(
        settle(&mut themes),
        Some(Finished::Installed("ocean".into()))
    );
    assert_eq!(themes.installed["abc"].theme_id, "ocean");
    // 첫 설치가 폴더를 만들었어도 내장 테마가 함께 있다.
    for id in ["ocean", "mocha", "latte"] {
        assert!(dir.join(format!("{id}.toml")).exists(), "{id}");
    }

    themes.change("abc", Change::Remove, &ctx);
    assert_eq!(settle(&mut themes), Some(Finished::Removed));
    assert!(themes.installed.is_empty());
    assert!(!dir.join("ocean.toml").exists());
}

#[test]
fn failures_stay_where_they_happened() {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![list(), detail(), "another file".into()]);
    let mut themes = HubThemes::with_dir(address, dir.clone(), "mocha".into());
    let ctx = egui::Context::default();
    themes.search(&ctx);
    settle(&mut themes);

    themes.change("abc", Change::Install, &ctx);
    assert_eq!(settle(&mut themes), None);
    assert!(matches!(
        &themes.failed,
        Some((item, Change::Install, HubError::Mismatch)) if item == "abc"
    ));
    assert!(matches!(themes.listing, Listing::Ready(_)));
    assert!(!dir.join("ocean.toml").exists());

    // 서버가 끝나 더는 연결할 수 없다.
    themes.search(&ctx);
    assert_eq!(settle(&mut themes), None);
    assert!(matches!(
        themes.listing,
        Listing::Failed(HubError::Unreachable(_))
    ));
    assert!(themes.failed.is_none());
}

#[test]
fn an_empty_or_unusable_address_has_no_area() {
    let _home = tasty_test_support::IsolatedHome::new();
    for address in ["", "  ", "http://hub.example.test", "not an address"] {
        assert!(HubThemes::new(address, "mocha").is_none(), "{address:?}");
    }
    assert!(HubThemes::new("https://hub.example.test", "mocha").is_some());
}

/// 받은 파일이 바뀌어도 같은 테마면 사용자가 고친 색은 남는다.
#[test]
fn reloading_the_colors_of_a_theme_keeps_the_users_own() {
    let mut appearance = tasty_settings::Settings::default().appearance;
    let builtin = appearance.theme_base.clone();
    let own = builtin.text;
    appearance.theme_overrides.crust = Some(own);
    appearance.theme_base.base = own;

    reload_colors(&mut appearance);

    assert_eq!(appearance.theme, "mocha");
    assert_eq!(appearance.theme_base.base, builtin.base);
    assert_eq!(appearance.theme_overrides.crust, Some(own));
}
