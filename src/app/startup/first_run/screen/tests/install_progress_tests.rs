//! 동봉 플러그인을 설치하는 동안 마법사가 보이는 문구. OS 인증은 시험이 준 함수로 대신한다.

use super::*;
use crate::app::plugins::plugin_glue::os_approval;
use crate::view::plugins::ui::text_probe::visible_text_rects;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use tasty_host_plugin::install_approval::{AuthResult, Request};
use tasty_utils::local_path::LocalPathExt as _;

const LIMIT: Duration = Duration::from_secs(30);
const STATUSES: [&str; 3] = [
    "plugin_auth.needs_confirm",
    "plugin_auth.waiting",
    "plugin_auth.installing",
];

fn install_step(home: &std::path::Path) -> Screen {
    let root = home.join_local("bundle");
    let dir = root.join_local("com.tasty.html");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join_local("tasty-plugin.toml"),
        "manifest_version=1\nid=\"com.tasty.html\"\nname=\"HTML\"\nversion=\"1.0.0\"\n\
         api_version=\"1\"\n[entry]\ntype=\"process\"\ncommand=\"viewer\"\n",
    )
    .unwrap();
    std::fs::write(dir.join_local("viewer"), "test").unwrap();
    let mut screen = Screen::new(WizardOrigin::Reopen, Settings::default());
    screen.bundle = Some(Bundle::scan(home.to_owned(), Some(root)).unwrap());
    while screen.wizard.step() != SetupStep::Plugins {
        screen.wizard.next();
    }
    screen
}

/// 지금 화면에 보이는 설치 문구의 키.
fn status(screen: &mut Screen) -> Vec<&'static str> {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
    let ctx = tasty_egui_theme::new_context();
    let mut shown = Vec::new();
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        let mut out = ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| screen.draw(ui))
            });
        });
        out.textures_delta.clear();
        let texts = visible_text_rects(&out, rect);
        shown = STATUSES
            .into_iter()
            .filter(|key| texts.iter().any(|(text, _)| text == t(key)))
            .collect();
    }
    shown
}

/// 설치를 끝까지 돌리며 인증 중의 문구와, 작업이 깨울 때마다 본 문구를 돌려준다.
/// 깨운 작업은 화면을 다 볼 때까지 멈춰 있다.
fn run_install(
    screen: &mut Screen,
    result: AuthResult,
) -> (Vec<&'static str>, Vec<Vec<&'static str>>) {
    let (asked_tx, asked) = mpsc::channel();
    let (answer, answered) = mpsc::channel();
    let (woke_tx, woke) = mpsc::channel();
    let (resume, resumed) = mpsc::channel::<()>();
    let resumed = std::sync::Mutex::new(resumed);
    let wake = Arc::new(move || {
        woke_tx.send(()).unwrap();
        // 시험이 먼저 끝나면 더 기다리지 않는다.
        let _ = resumed.lock().unwrap().recv_timeout(LIMIT);
    });
    screen.start_install(wake.clone(), move |request| {
        asked_tx.send(()).unwrap();
        let result = answered.recv_timeout(LIMIT).expect("the test answers");
        request.finish(result)
    });
    asked.recv_timeout(LIMIT).expect("the prompt is requested");
    assert!(screen.advance(None, wake.clone()).is_none());
    let asking = status(screen);
    answer.send(result).unwrap();
    let mut after = Vec::new();
    while screen.loading.is_some() {
        woke.recv_timeout(LIMIT)
            .expect("the worker wakes the screen");
        let before = screen.progress();
        assert!(screen.advance(None, wake.clone()).is_none());
        assert_ne!(screen.progress(), before, "the window has to draw again");
        after.push(status(screen));
        // 마지막 깨움 뒤에는 작업이 이미 끝났을 수 있다.
        let _ = resume.send(());
    }
    (asking, after)
}

#[test]
fn the_copy_after_the_prompt_is_announced_as_installing() {
    tasty_i18n::init("en");
    let home = tempfile::tempdir().unwrap();
    let mut screen = install_step(home.path());
    assert_eq!(status(&mut screen), ["plugin_auth.needs_confirm"]);

    let (asking, after) = run_install(&mut screen, AuthResult::Approved);

    assert_eq!(screen.error, None);
    assert_eq!(asking, ["plugin_auth.waiting"]);
    assert_eq!(after, [vec!["plugin_auth.installing"], vec![]]);
    assert!(
        home.path()
            .join_local("plugins/com.tasty.html/viewer")
            .exists()
    );
}

#[test]
fn a_refused_prompt_never_announces_an_installation() {
    tasty_i18n::init("en");
    for result in [
        AuthResult::Cancelled,
        AuthResult::Failed("refused".into()),
        AuthResult::Unavailable("no agent".into()),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut screen = install_step(home.path());
        let (asking, after) = run_install(&mut screen, result);
        assert_eq!(asking, ["plugin_auth.waiting"]);
        // 안내 대신 되지 않은 이유가 놓인다.
        assert_eq!(after, [Vec::<&str>::new()]);
        assert!(screen.refusal().is_some());
        assert!(!home.path().join_local("plugins").exists());
    }
}

/// 개발 빌드의 마법사는 앱 창의 설치와 같은 기준으로 OS 인증을 건너뛴다. 인증 대기 문구도 나오지 않는다.
#[test]
fn a_development_build_installs_without_the_os_prompt() {
    tasty_i18n::init("en");
    assert!(!os_approval::required(), "a debug build skips the prompt");
    let request = Request::new(
        tasty_host_plugin::install_approval::Operation::Install,
        tasty_host_plugin::install_approval::Origin::Host,
        Default::default(),
    );
    let reply = os_approval::authorize_if_required(request.clone());
    assert_eq!(request.inspect(&reply), Some(&AuthResult::Approved));

    let home = tempfile::tempdir().unwrap();
    let mut screen = install_step(home.path());
    let (woke_tx, woke) = mpsc::channel();
    let wake = Arc::new(move || {
        // 시험이 먼저 끝나면 받는 쪽이 없다.
        let _ = woke_tx.send(());
    });
    screen.plugins_action(SetupAction::Next, wake.clone());
    let (busy, job, _) = screen.progress();
    assert_eq!((busy, job), (true, Some(PluginJob::Install)));
    assert_eq!(status(&mut screen), ["plugin_auth.installing"]);
    while screen.loading.is_some() {
        woke.recv_timeout(LIMIT)
            .expect("the worker wakes the screen");
        assert!(screen.advance(None, wake.clone()).is_none());
    }
    assert_eq!(screen.error, None);
    assert!(
        home.path()
            .join_local("plugins/com.tasty.html/viewer")
            .exists()
    );
}
