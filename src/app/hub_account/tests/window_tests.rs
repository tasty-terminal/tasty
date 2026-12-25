//! 설정 창에서 누른 것이 브라우저 열기와 서비스를 지나 창의 상태로 돌아온다. 창을 만드는 데 X11 디스플레이가 필요하다.

use std::sync::Mutex;

use super::*;
use crate::app::settings::settings_share::tests::with_window;

fn ask(app: &mut App, asks: HubAsks) {
    let id = app.view.active_modal_id().expect("the settings window");
    *app.settings_view_mut(id)
        .expect("a SettingsView")
        .hub_for_test()
        .0 = asks;
    app.process_hub_asks(id);
}

fn shown(app: &mut App) -> HubAccountState {
    let id = app.view.active_modal_id().expect("the settings window");
    let view = app.settings_view_mut(id).expect("a SettingsView");
    view.hub_for_test().1.clone()
}

fn until(app: &mut App, what: &str, done: impl Fn(&HubAccountState) -> bool) {
    let end = Instant::now() + WAIT;
    while !done(&shown(app)) {
        assert!(Instant::now() < end, "{what}: {:?}", shown(app));
        tasty_utils::time::sleep(Duration::from_millis(1));
        app.poll_hub_account();
        app.poll_os_opens();
    }
}

#[test]
fn the_settings_window_signs_in_and_closing_it_ends_the_next_sign_in() {
    let name = "the_settings_window_signs_in_and_closing_it_ends_the_next_sign_in";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let (hub, store) = (FakeHub::start(), FakeStore::default());
    with_window(|rig| {
        use_fakes(&mut rig.app.state.hub_account, &hub, &store, &rig.home);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let browser = opened.clone();
        rig.app.os_opens.set_opener(move |uri| {
            browser.lock().expect("opened").push(uri.to_owned());
            false
        });
        ask(
            rig.app,
            HubAsks {
                open: true,
                ..HubAsks::default()
            },
        );
        until(rig.app, "the page", |state| state.login == SIGNED_OUT);
        let sign_in = || HubAsks {
            sign_in: Some(pages()),
            ..HubAsks::default()
        };
        ask(rig.app, sign_in());
        until(rig.app, "the browser", |state| {
            matches!(
                state.sign_in,
                SignInState::Waiting {
                    browser_failed: true,
                    ..
                }
            )
        });
        let address = opened.lock().expect("opened")[0].clone();
        hub.approve(&address);
        until(rig.app, "the sign in", |state| state.login == stored());
        ask(
            rig.app,
            HubAsks {
                sign_out: true,
                ..HubAsks::default()
            },
        );
        until(rig.app, "the sign out", |state| state.login == SIGNED_OUT);

        ask(rig.app, sign_in());
        assert!(matches!(
            shown(rig.app).sign_in,
            SignInState::Waiting { .. }
        ));
        rig.app.close_active_modal();
        rig.app.poll_hub_account();
        assert!(rig.app.state.hub_account.attempt.is_none());
        // 새 창은 처음부터 지금 상태를 본다.
        rig.open();
        let expected = HubAccountState {
            login: SIGNED_OUT,
            ..HubAccountState::default()
        };
        assert_eq!(shown(rig.app), expected);
        assert_eq!(hub.count(TOKEN), 1);
    });
}
