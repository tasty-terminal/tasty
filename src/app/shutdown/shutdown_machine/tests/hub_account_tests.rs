//! 키 저장소가 답하지 않는 동안 앱을 끌 때. 로그인에 맡긴 일은 기한까지만 기다리고 파일 저장을 막지 않는다.

use super::*;
use crate::app::hub_account::tests::fake::{FakeHub, FakeStore};
use crate::app::hub_account::tests::{pages, use_fakes};
use crate::app::hub_account::{HubAsks, LoginState};
use crate::app::settings::settings_share::tests::with_window;
use crate::app::shutdown::writer_drain::WriterDrain;
use crate::test_support::rerun_alone;

#[test]
fn a_silent_key_store_does_not_hold_the_shutdown() {
    let name = "a_silent_key_store_does_not_hold_the_shutdown";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let (hub, store) = (FakeHub::start(), FakeStore::default());
    with_window(|rig| {
        use_fakes(&mut rig.app.state.hub_account, &hub, &store, &rig.home);
        let (sender, opened) = std::sync::mpsc::channel();
        let sender = std::sync::Mutex::new(sender);
        rig.app.os_opens.set_opener(move |uri| {
            let sender = sender.lock().expect("one sign in");
            sender.send(uri.to_owned()).is_ok()
        });
        let window = rig.window();
        let ask = |app: &mut App, asks| {
            let view = app.settings_view_mut(window).expect("a SettingsView");
            *view.hub_for_test().asks_for_test() = asks;
            app.process_hub_asks(window);
        };
        ask(
            rig.app,
            HubAsks {
                open: true,
                ..HubAsks::default()
            },
        );
        rig.until("the page", |app| {
            app.poll_hub_account();
            matches!(
                app.state.hub_account.state().login,
                LoginState::SignedOut { .. }
            )
        });
        let (held, release) = store.hold_set();
        ask(
            rig.app,
            HubAsks {
                sign_in: Some(pages()),
                ..HubAsks::default()
            },
        );
        let limit = Duration::from_secs(20);
        hub.approve(&opened.recv_timeout(limit).expect("the browser"));
        held.recv_timeout(limit).expect("the key store is asked");
        rig.until("the browser", |app| app.os_opens.poll_shutdown() == 0);

        rig.app.stop_plugin_file_producers();
        let mut state = super::settings_export_tests::state(WriterDrain::default());
        let now = Instant::now();
        state.explorer_files_deadline = Some(now + limit);
        rig.app.state.shutdown = Some(state);
        // 기한 안에는 기다린다고 답하고 바로 돌아온다.
        assert!(rig.app.wait_for_explorer_file_shutdown());
        let shutdown = rig.app.state.shutdown.as_mut().expect("the shutdown");
        shutdown.explorer_files_deadline = Some(now);
        assert!(!rig.app.wait_for_explorer_file_shutdown());
        super::settings_share_tests::finish_files(rig.app);
        assert!(
            held.try_recv().is_err(),
            "the key store still has no answer"
        );
        drop(release);
    });
}
