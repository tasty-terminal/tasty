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

/// 설치나 제거가 진행 중인지.
fn busy(themes: &HubThemes) -> bool {
    themes.changes.borrow().running.is_some()
}

/// 진행 중인 작업이 끝날 때까지 거둔다.
fn settle(themes: &mut HubThemes) -> Option<Finished> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let finished = themes.poll();
        if finished.is_some() || (themes.loading.is_none() && !busy(themes)) {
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
    let ctx = tasty_egui_theme::new_context();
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
    let ctx = tasty_egui_theme::new_context();
    let selected = tasty_settings::Settings::default().appearance;
    themes.search(&ctx);
    settle(&mut themes);

    themes.change("abc", Change::Install, &selected, &ctx);
    assert_eq!(settle(&mut themes), Some(Finished::Failed));
    assert!(matches!(
        &themes.failed,
        Some((item, Change::Install, error))
            if item == "abc" && matches!(**error, HubError::Mismatch)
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
    let ctx = tasty_egui_theme::new_context();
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
    themes.poll_for_settings(&mut draft, &tasty_egui_theme::new_context());
    assert!(busy(&themes), "the removal waits for the lock");
    drop(held);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while busy(&themes) {
        assert!(std::time::Instant::now() < deadline, "the worker is stuck");
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
        themes.poll_for_settings(&mut draft, &tasty_egui_theme::new_context());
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
        assert_eq!(themes.poll(), Some(Finished::Removed));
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
    themes.change(
        "abc",
        Change::Install,
        &before,
        &tasty_egui_theme::new_context(),
    );
    assert!(themes.selection_before_removal("ocean").is_none());
    assert_eq!(settle(&mut themes), Some(Finished::Failed));
    assert!(themes.selection_before_removal("ocean").is_none());
}

/// 설정 창이 마법사가 남긴 제거를 넘겨받는다. 제거 중 고른 테마가 사라지면 넘겨받을 때의 설정 초안으로
/// 테마와 색을 되돌린다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn the_settings_window_takes_over_a_removal_left_by_the_wizard() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "the_settings_window_takes_over_a_removal_left_by_the_wizard",
    ) {
        return;
    }
    let _home = tasty_test_support::IsolatedHome::new();
    let mut settings = HubThemes::new("mocha").expect("hub area");
    let mut draft = tasty_settings::Settings::default().appearance;
    draft.theme_overrides.blue = Some(draft.theme_base.red);
    let before = draft.clone();
    let mut picked = draft.clone();
    tasty_themes::apply_theme(&mut picked, "latte");

    let mut wizard = HubThemes::new("mocha").expect("hub area");
    let end = wizard.begin_removal("ocean", &picked);
    assert!(settings.is_removing("ocean"));
    assert!(!settings.is_removing("mocha"));
    drop(wizard);
    settings.poll_for_settings(&mut draft, &tasty_egui_theme::new_context());
    draft.theme = "ocean".into();
    end(Ok(Finished::Removed));
    settings.poll_for_settings(&mut draft, &tasty_egui_theme::new_context());
    assert!(!settings.is_removing("ocean"));
    assert_eq!(draft.theme, "mocha");
    assert_eq!(draft.theme_base.base, before.theme_base.base);
    assert_eq!(draft.theme_overrides, before.theme_overrides);
}

/// 같은 `Changes`를 쓰는 두 영역은 결과를 한 번씩 받는다. 거두는 순서와 관계없이 설치를 시작한 쪽은
/// `Installed`를, 다른 쪽은 `InstalledElsewhere`를 받는다. 실패 사유는 시작한 쪽에만 남는다.
#[test]
fn a_change_ends_once_in_each_window_and_belongs_to_the_one_that_started_it() {
    let _home = tasty_test_support::IsolatedHome::new();
    let mut first = HubThemes::new("mocha").expect("hub area");
    let mut second = HubThemes::new("mocha").expect("hub area");
    first.end_change(Ok(Finished::Installed("ocean".into())));
    let elsewhere = Finished::InstalledElsewhere("ocean".into());
    assert_eq!(second.poll(), Some(elsewhere.clone()));
    assert_eq!(second.poll(), None);
    assert_eq!(first.poll(), Some(Finished::Installed("ocean".into())));
    assert_eq!(first.poll(), None);

    second.end_change(Ok(Finished::Installed("ocean".into())));
    assert_eq!(second.poll(), Some(Finished::Installed("ocean".into())));
    assert_eq!(first.poll(), Some(elsewhere));

    first.end_change(Err(HubError::Mismatch));
    assert_eq!(second.poll(), Some(Finished::Failed));
    assert!(!second.change_failed());
    assert_eq!(first.poll(), Some(Finished::Failed));
    assert!(first.change_failed());

    // 나중에 연 화면은 앞서 끝난 작업을 보지 않는다.
    let mut later = HubThemes::new("mocha").expect("hub area");
    assert_eq!(later.poll(), None);
}

/// 제거 중에 창을 닫고 다시 열면, 끝났을 때 닫힌 창이 아니라 새 창을 다시 그린다. 새 창이 읽은 목록은 제거가 끝나기
/// 전에도 그 테마를 설치한 것으로 보인다.
#[test]
fn a_removal_left_by_a_closed_window_wakes_the_window_opened_later() {
    let _home = tasty_test_support::IsolatedHome::new();
    let dir = tasty_themes::themes_dir().expect("home");
    let address = hub(vec![list(), detail(), THEME.into(), list()]);
    let open = || HubThemes::with_dir(address.clone(), dir.clone(), "mocha".into());
    let selected = tasty_settings::Settings::default().appearance;
    let window = || {
        let ctx = tasty_egui_theme::new_context();
        let (tx, rx) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |_| tx.send(()).expect("the test listens"));
        (ctx, rx)
    };
    let quiet = tasty_egui_theme::new_context();
    let mut first = open();
    first.search(&quiet);
    settle(&mut first);
    first.change("abc", Change::Install, &selected, &quiet);
    settle(&mut first);

    let held = tasty_utils::file_replace::lock(&dir.join_local("hub-installed.json"));
    let held = held.expect("the record is free");
    let (first_ctx, first_wakes) = window();
    first.change("abc", Change::Remove, &selected, &first_ctx);
    drop(first);
    let mut later = open();
    let (ctx, wakes) = window();
    later.take_over(&selected, &ctx);
    assert!(later.is_removing("ocean"));
    later.search(&quiet);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while matches!(later.listing, Listing::Loading) {
        assert!(std::time::Instant::now() < deadline, "the list is stuck");
        assert_eq!(later.poll(), None);
        tasty_utils::time::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(later.installed["abc"].theme_id, "ocean");

    drop(held);
    wakes
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the later window is woken");
    assert_eq!(later.poll(), Some(Finished::Removed));
    assert!(later.installed.is_empty());
    assert!(first_wakes.try_recv().is_err());
}

/// 같은 `Changes`를 쓰는 두 영역에서 먼저 연 쪽의 테마가 저장된 테마다.
/// 나중에 연 마법사는 저장된 테마와 자신을 열 때 쓰던 테마를 모두 제거 대상에서 뺀다.
#[test]
fn the_wizard_does_not_offer_to_remove_the_saved_theme() {
    crate::i18n::init("en");
    let dir = tempfile::tempdir().expect("tempdir");
    let open = |theme: &str| {
        let address = HubAddress::parse("http://127.0.0.1:1").expect("valid");
        HubThemes::with_dir(address, dir.path().to_owned(), theme.into())
    };
    let removable = |themes: &mut HubThemes, installed: &str| {
        themes.installed = [(
            "abc".to_owned(),
            InstalledTheme {
                theme_id: installed.into(),
                version: "1.0.0".into(),
            },
        )]
        .into();
        themes.listing = Listing::Ready(ThemePage {
            themes: vec![tasty_hub::ThemeSummary {
                id: "abc".into(),
                name: "Ocean".into(),
                summary: String::new(),
                owner: "mina".into(),
                version: "1.0.0".into(),
            }],
            page: 1,
            pages: 1,
        });
        !drawn_texts(themes)
            .iter()
            .any(|text| text == t("hub.themes.in_use"))
    };
    let first = open("ocean");
    let mut wizard = open("latte");
    assert!(!removable(&mut wizard, "ocean"), "the saved theme");
    assert!(!removable(&mut wizard, "latte"), "the initial theme");
    assert!(removable(&mut wizard, "dune"), "a theme nobody uses");

    // 두 영역을 모두 닫으면 다음에 처음 연 영역의 테마가 저장된 테마가 된다.
    drop((first, wizard));
    let _first = open("dune");
    let mut wizard = open("latte");
    assert!(!removable(&mut wizard, "dune"), "the theme saved later");
    assert!(removable(&mut wizard, "ocean"), "the theme saved before");
}

/// mocha를 고른 채 영역을 한 번 그리고 그린 글자를 돌려준다.
fn drawn_texts(themes: &mut HubThemes) -> Vec<String> {
    fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            _ => {}
        }
    }
    let theme = crate::theme::theme().clone();
    let selected = tasty_settings::Settings::default().appearance;
    let mut out = tasty_egui_theme::new_context().run_pass(Default::default(), |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                themes.show(ui, &theme, egui::RichText::new("hub"), &selected);
            })
        });
    });
    out.textures_delta.clear();
    let mut drawn = Vec::new();
    for clipped in &out.shapes {
        texts(&clipped.shape, &mut drawn);
    }
    drawn
}

/// 작업이 패닉해도 끝난 것으로 보이는 때에 한 번 깨운다. 결과를 보낸 작업도 한 번만 깨운다.
#[test]
fn a_worker_wakes_the_screen_once_after_its_result_is_ready() {
    for dies in [false, true] {
        let (tx, wakes) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let result = run(
            "hub-theme-test",
            Arc::new(move || tx.send(()).expect("the test listens")),
            move || {
                wait.recv().expect("the test lets the worker go");
                assert!(!dies, "the worker stops without a result");
            },
        )
        .expect("the worker starts");
        assert_eq!(take(&result), None);
        go.send(()).expect("the worker waits");
        let limit = std::time::Duration::from_secs(10);
        wakes.recv_timeout(limit).expect("the screen is woken");
        assert_eq!(take(&result), Some((!dies).then_some(())));
        // 스레드가 끝나 송신기가 사라질 때까지 더 오지 않는다.
        assert!(wakes.recv().is_err(), "dies {dies}: woken twice");
    }
}

/// 항목 `id`의 `version`이 하나 있는 목록.
fn page_of(items: &[(&str, &str)]) -> ThemePage {
    let themes = items.iter().map(|(id, version)| tasty_hub::ThemeSummary {
        id: (*id).into(),
        name: (*id).into(),
        summary: String::new(),
        owner: "mina".into(),
        version: (*version).into(),
    });
    ThemePage {
        themes: themes.collect(),
        page: 1,
        pages: 1,
    }
}

/// 항목 `item`을 테마 `theme_id`의 1.0.0으로 받은 기록.
fn record_of(item: &str, theme_id: &str) -> Installed {
    let theme = InstalledTheme {
        theme_id: theme_id.into(),
        version: "1.0.0".into(),
    };
    [(item.to_owned(), theme)].into()
}

/// 영역에서 글자가 `key`인 버튼을 누르고 나온 요청을 돌려준다. 요청은 시작하지 않는다.
fn click(themes: &mut HubThemes, key: &str) -> Option<HubThemesAction> {
    use crate::view::plugins::ui::text_probe::visible_text_rects;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
    let theme = crate::theme::theme().clone();
    let ctx = tasty_egui_theme::new_context();
    let mut pass = |events: Vec<egui::Event>| {
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let mut action = None;
        let mut out = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    action = themes.draw(ui, &theme, egui::RichText::new("hub"), "mocha", false);
                })
            });
        });
        out.textures_delta.clear();
        (out, action)
    };
    pass(Vec::new());
    let (out, _) = pass(Vec::new());
    let texts = visible_text_rects(&out, screen);
    let at = texts
        .iter()
        .find(|(text, _)| text == t(key))
        .unwrap_or_else(|| panic!("{key} is not drawn: {texts:?}"))
        .1
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    pass(vec![egui::Event::PointerMoved(at), button(true)]);
    pass(vec![button(false)]).1
}

/// 보이는 쪽에 없는 항목을 설치하거나 제거하는 동안에도 모든 버튼이 꺼지고, 끝나면 다시 켜진다. 시작한 화면과 함께 보는
/// 화면이 같다.
#[test]
fn the_buttons_are_off_while_an_item_on_another_page_changes() {
    crate::i18n::init("en");
    let _home = tasty_test_support::IsolatedHome::new();
    let open = || {
        let mut themes = HubThemes::new("mocha").expect("hub area");
        themes.installed = record_of("dune", "dune");
        themes.listing = Listing::Ready(page_of(&[("new", "1.0.0"), ("dune", "2.0.0")]));
        themes
    };
    let buttons = [
        ("hub.themes.install", HubThemesAction::Install("new".into())),
        ("hub.themes.update", HubThemesAction::Install("dune".into())),
        ("hub.themes.remove", HubThemesAction::Remove("dune".into())),
    ];
    let mut on = Vec::new();
    for change in [Change::Install, Change::Remove] {
        let mut screens = [open(), open()];
        let end = screens[0].begin_change(change, None);
        for (n, screen) in screens.iter_mut().enumerate() {
            for (key, _) in &buttons {
                if click(screen, key).is_some() {
                    on.push(format!("{change:?}, screen {n}: {key}"));
                }
            }
        }
        end(match change {
            Change::Install => Ok(Finished::Installed("ocean".into())),
            Change::Remove => Ok(Finished::Removed),
        });
        for screen in &mut screens {
            assert!(screen.poll().is_some());
            for (key, action) in &buttons {
                assert_eq!(click(screen, key).as_ref(), Some(action), "{change:?}");
            }
        }
    }
    assert!(on.is_empty(), "these buttons do nothing: {on:#?}");
}

/// 제거하기 전의 설치 기록을 읽은 목록이 제거 결과보다 늦게 와도 지운 테마를 되살리지 않는다. 제거가 결과 없이 끝났거나
/// 제거가 끝난 뒤에 읽기 시작한 목록의 기록은 쓴다.
#[test]
fn a_list_read_before_a_removal_does_not_bring_the_theme_back() {
    let _home = tasty_test_support::IsolatedHome::new();
    let before = tasty_settings::Settings::default().appearance;
    let record = record_of("abc", "ocean");
    let page = || page_of(&[("abc", "1.0.0")]);
    for ends in [true, false] {
        let mut themes = HubThemes::new("mocha").expect("hub area");
        themes.installed = record.clone();
        let answer = themes.begin_load();
        let end = themes.begin_removal("ocean", &before);
        if ends {
            end(Ok(Finished::Removed));
            assert_eq!(themes.poll(), Some(Finished::Removed));
            assert!(themes.installed.is_empty());
        } else {
            drop(end);
            assert_eq!(themes.poll(), Some(Finished::Failed));
        }
        answer(Ok((page(), record.clone())));
        assert_eq!(themes.poll(), None);
        assert!(matches!(themes.listing, Listing::Ready(_)));
        assert_eq!(themes.installed.contains_key("abc"), !ends, "ends {ends}");

        let answer = themes.begin_load();
        answer(Ok((page(), record.clone())));
        assert_eq!(themes.poll(), None);
        assert!(themes.installed.contains_key("abc"), "a later list");
    }
}
