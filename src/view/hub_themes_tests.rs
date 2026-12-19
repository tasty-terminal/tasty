//! 로컬 HTTP 서버를 hub로 두고 영역의 상태 전이를 확인한다.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use tasty_utils::local_path::LocalPathExt as _;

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
    HubAddress::parse(&format!("http://127.0.0.1:{port}")).expect("valid")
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
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_theme_is_found_installed_and_removed() {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![list(), detail(), THEME.into()]);
    let mut themes = HubThemes::with_dir(address, dir.clone(), "mocha".into());
    let ctx = egui::Context::default();
    let selected = tasty_settings::Settings::default().appearance;
    assert!(matches!(themes.listing, Listing::Closed));

    themes.search(&ctx);
    assert!(matches!(themes.listing, Listing::Loading));
    assert_eq!(settle(&mut themes), None);
    assert!(matches!(&themes.listing, Listing::Ready(page) if page.themes[0].id == "abc"));

    themes.change("abc", Change::Install, &selected, &ctx);
    assert_eq!(
        settle(&mut themes),
        Some(Finished::Installed("ocean".into()))
    );
    assert_eq!(themes.installed["abc"].theme_id, "ocean");
    // 첫 설치가 폴더를 만들었어도 내장 테마가 함께 있다.
    for id in ["ocean", "mocha", "latte"] {
        assert!(dir.join_local(format!("{id}.toml")).exists(), "{id}");
    }

    themes.change("abc", Change::Remove, &selected, &ctx);
    assert_eq!(settle(&mut themes), Some(Finished::Removed));
    assert!(themes.installed.is_empty());
    assert!(!dir.join_local("ocean.toml").exists());
}

#[test]
fn failures_stay_where_they_happened() {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![list(), detail(), "another file".into()]);
    let mut themes = HubThemes::with_dir(address, dir.clone(), "mocha".into());
    let ctx = egui::Context::default();
    let selected = tasty_settings::Settings::default().appearance;
    themes.search(&ctx);
    settle(&mut themes);

    themes.change("abc", Change::Install, &selected, &ctx);
    assert_eq!(settle(&mut themes), Some(Finished::Failed));
    assert!(matches!(
        &themes.failed,
        Some((item, Change::Install, HubError::Mismatch)) if item == "abc"
    ));
    assert!(matches!(themes.listing, Listing::Ready(_)));
    assert!(!dir.join_local("ocean.toml").exists());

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
fn the_area_exists_without_any_setting() {
    let _home = tasty_test_support::IsolatedHome::new();
    assert!(HubThemes::new("mocha").is_some());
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

/// 받은 ocean을 제거하기 시작해 파일을 지우기 직전에 멈춘 동안 `meanwhile`을 하고, 제거가 끝난 뒤의 초안을 돌려준다.
/// 제거를 시작할 때의 초안은 파란색을 고친 Mocha다.
fn draft_after_removal(
    meanwhile: impl FnOnce(&mut AppearanceSettings, &std::path::Path),
) -> (AppearanceSettings, AppearanceSettings) {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![detail(), THEME.into()]);
    let mut themes = HubThemes::with_dir(address, dir.clone(), "mocha".into());
    let ctx = egui::Context::default();
    let mut draft = tasty_settings::Settings::default().appearance;
    draft.theme_overrides.blue = Some(draft.theme_base.red);
    let before = draft.clone();
    themes.change("abc", Change::Install, &draft, &ctx);
    assert_eq!(
        settle(&mut themes),
        Some(Finished::Installed("ocean".into()))
    );

    let held = tasty_utils::file_replace::lock(&dir.join_local("hub-installed.json"))
        .expect("lock the record");
    themes.change("abc", Change::Remove, &draft, &ctx);
    meanwhile(&mut draft, &dir);
    themes.poll_for_settings(&mut draft);
    assert!(themes.changing.is_some(), "the removal waits for the lock");
    drop(held);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while themes.changing.is_some() {
        assert!(std::time::Instant::now() < deadline, "the worker is stuck");
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
        themes.poll_for_settings(&mut draft);
    }
    assert!(themes.failed.is_none());
    (before, draft)
}

/// 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_theme_picked_while_it_is_removed_gives_way_to_the_earlier_one() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_theme_picked_while_it_is_removed_gives_way_to_the_earlier_one",
    ) {
        return;
    }
    let (before, draft) = draft_after_removal(|draft, _| {
        tasty_themes::apply_theme(draft, "ocean");
        assert_eq!(draft.theme, "ocean");
        assert_ne!(
            draft.theme_base.base,
            tasty_themes::mocha_fallback_colors().base
        );
    });
    assert_eq!(draft.theme, "mocha");
    assert_eq!(draft.theme_base.base, before.theme_base.base);
    assert_eq!(draft.theme_overrides, before.theme_overrides);

    // 제거하는 동안 다른 테마를 골랐으면 그 선택을 둔다.
    let (_, draft) = draft_after_removal(|draft, _| tasty_themes::apply_theme(draft, "latte"));
    assert_eq!(draft.theme, "latte");
    assert!(draft.theme_overrides.blue.is_none());

    // 그 사이 사용자가 고친 파일은 제거가 남기므로 고른 채로 둔다.
    let (_, draft) = draft_after_removal(|draft, dir| {
        tasty_themes::apply_theme(draft, "ocean");
        let own = "[palette]\nbase = \"#304050\"\n";
        std::fs::write(dir.join_local("ocean.toml"), own).expect("edit the theme");
    });
    assert_eq!(draft.theme, "ocean");
}

/// 읽을 수 없게 고친 파일도 제거가 남긴다. 목록에서는 빠지지만 고른 채로 둔다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn an_unreadable_file_left_by_the_removal_stays_selected() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "an_unreadable_file_left_by_the_removal_stays_selected",
    ) {
        return;
    }
    let (_, draft) = draft_after_removal(|draft, dir| {
        tasty_themes::apply_theme(draft, "ocean");
        std::fs::write(dir.join_local("ocean.toml"), "[palette").expect("break the theme");
    });
    assert!(tasty_themes::scan_themes().iter().all(|t| t.id != "ocean"));
    assert_eq!(draft.theme, "ocean");
}

/// 목록을 다시 읽지 못해 지운 테마가 목록에 남아 있어도 되돌린다. 파일이 있는지 확인할 수 없으면 고른 채로 둔다.
#[test]
fn the_file_and_not_the_theme_list_tells_whether_the_theme_is_gone() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_file_and_not_the_theme_list_tells_whether_the_theme_is_gone",
    ) {
        return;
    }
    let _home = tasty_test_support::IsolatedHome::new();
    let listed = tasty_themes::themes_dir().expect("home");
    std::fs::create_dir_all(&listed).expect("themes folder");
    std::fs::write(listed.join_local("ocean.toml"), THEME).expect("theme");
    tasty_themes::rescan().expect("scan");
    assert!(tasty_themes::scan_themes().iter().any(|t| t.id == "ocean"));

    let temp = tempfile::tempdir().expect("tempdir");
    let before = tasty_settings::Settings::default().appearance;
    let returns = |dir: PathBuf| {
        let address = HubAddress::parse("http://127.0.0.1:1").expect("valid");
        let mut themes = HubThemes::with_dir(address, dir, "mocha".into());
        themes.begin_removal("ocean", &before)(Ok(Finished::Removed));
        themes.changing = None;
        themes
            .selection_before_removal("ocean")
            .map(|appearance| appearance.theme)
    };
    assert_eq!(returns(temp.path().to_owned()).as_deref(), Some("mocha"));
    // 폴더 자리에 파일이 있으면 그 안을 확인할 수 없다.
    let blocked = temp.path().join_local("blocked");
    std::fs::write(&blocked, "").expect("file");
    #[cfg(unix)]
    assert_eq!(returns(blocked), None);
}

/// 거두고 쓰지 않은 되돌릴 선택은 다음 작업을 시작하면 버린다.
#[test]
fn another_change_drops_the_selection_kept_from_a_removal() {
    let dir = tempfile::tempdir().expect("tempdir");
    let address = HubAddress::parse("http://127.0.0.1:1").expect("valid");
    let mut themes = HubThemes::with_dir(address, dir.path().to_owned(), "mocha".into());
    let before = tasty_settings::Settings::default().appearance;
    themes.begin_removal("ocean", &before)(Ok(Finished::Removed));
    assert_eq!(themes.poll(), Some(Finished::Removed));
    themes.change("abc", Change::Install, &before, &egui::Context::default());
    assert!(themes.selection_before_removal("ocean").is_none());
    assert_eq!(settle(&mut themes), Some(Finished::Failed));
    assert!(themes.selection_before_removal("ocean").is_none());
}
