//! 팝업이 맡긴 설치는 팝업이 사라져도 등록까지 끝난다. 파일 쓰기는 시험이 쥔 채널에서 멈춘다.
use super::*;
use crate::app::App;
use std::time::{Duration, Instant};

fn app_with_parked_session() -> (App, crate::test_support::IsolatedHome) {
    let home = crate::test_support::IsolatedHome::new();
    crate::i18n::init("en");
    let events = crate::x11_test_loop::x11_event_loop::<crate::AppEvent>();
    let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
    let (state, session) = crate::state::tests::test_state();
    app.engines.park_for_test(state, session);
    (app, home)
}

fn ask(app: &mut App, install: HubInstall) {
    let (state, _) = app.engines_mut().parked_sessions().next().expect("session");
    state.pending_hub_installs.push(install);
}

/// 메인 루프의 한 회차와 같은 순서로 돌린다.
fn rounds_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        app.poll_hub_installs();
        app.dispatch_pending_intents();
        if done(app) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        tasty_utils::time::sleep(Duration::from_millis(1));
    }
}

fn scripts(app: &mut App) -> Vec<(PathBuf, String)> {
    let engines = app.engines();
    let engine = engines.all().next().expect("session");
    let scripts = engine.runtime.settings.scripts.iter();
    scripts
        .map(|script| (script.path.clone(), script.sha256.clone()))
        .collect()
}

#[test]
fn a_script_is_registered_after_its_popup_is_gone() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_script_is_registered_after_its_popup_is_gone",
    ) {
        return;
    }
    let (mut app, _home) = app_with_parked_session();
    let path = PathBuf::from("/owned/scripts/from-hub.lua");
    let placed = path.clone();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (reply, popup) = std::sync::mpsc::channel();
    let install = HubInstall {
        work: Box::new(move || {
            held.recv().ok();
            Ok(placed)
        }),
        script: Some(Script {
            name: "from hub".into(),
            sha256: "abc".into(),
        }),
        asker: Asker {
            reply,
            wake: Arc::new(|| {}),
        },
    };
    ask(&mut app, install);
    rounds_until(&mut app, "the install never started", |app| {
        !app.state.hub_installs.is_empty()
    });
    assert_eq!(scripts(&mut app), []);
    drop(popup);
    drop(release);
    rounds_until(&mut app, "the script was never registered", |app| {
        scripts(app) == [(path.clone(), "abc".to_owned())]
    });
    assert!(app.state.hub_installs.is_empty());
}

#[test]
fn the_popup_learns_how_the_install_ended() {
    if crate::test_support::rerun_alone(module_path!(), "the_popup_learns_how_the_install_ended") {
        return;
    }
    let (mut app, _home) = app_with_parked_session();
    for result in [Ok(PathBuf::from("/owned/theme.toml")), Err("no".to_owned())] {
        let failed = result.is_err();
        let (reply, popup) = std::sync::mpsc::channel();
        let install = HubInstall {
            work: Box::new(move || result),
            script: None,
            asker: Asker {
                reply,
                wake: Arc::new(|| {}),
            },
        };
        ask(&mut app, install);
        let mut answer = None;
        rounds_until(&mut app, "the popup was never answered", |_| {
            answer = popup.try_recv().ok();
            answer.is_some()
        });
        match answer {
            Some(Progress::Done) => assert!(!failed),
            Some(Progress::Failed(reason)) => assert!(failed && reason == "no"),
            _ => panic!("nothing to register"),
        }
    }
    assert_eq!(scripts(&mut app), []);
}
