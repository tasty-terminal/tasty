//! 설정 창에서 누른 것이 브라우저 열기와 서비스를 지나 창의 상태로 돌아온다. 창을 만드는 데 X11 디스플레이가 필요하다.

use std::sync::Mutex;

use super::*;
use crate::app::settings::settings_share::tests::with_window;

fn ask(app: &mut App, asks: HubAsks) {
    let id = app.view.active_modal_id().expect("the settings window");
    *app.settings_view_mut(id)
        .expect("a SettingsView")
        .hub_for_test()
        .asks_for_test() = asks;
    app.process_hub_asks(id);
}

fn shown(app: &mut App) -> HubAccountState {
    let id = app.view.active_modal_id().expect("the settings window");
    let view = app.settings_view_mut(id).expect("a SettingsView");
    view.hub_for_test().state_for_test().clone()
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
                    browser: BrowserStep::Failed,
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
            session: rig.app.state.hub_account.state().session,
            dropped: rig.app.state.hub_account.state().dropped,
            ..HubAccountState::default()
        };
        assert_eq!(shown(rig.app), expected);
        assert_eq!(hub.count(TOKEN), 1);
    });
}

/// 부탁을 창에서 서비스로, 창에서 가져오기로 보내고 온 결과를 창에 준다.
fn frame(app: &mut App) {
    let id = app.view.active_modal_id().expect("the settings window");
    let view = app.settings_view_mut(id).expect("a SettingsView");
    view.draw_for_test();
    view.share_frame_for_test();
    app.process_hub_asks(id);
    app.process_settings_share_requests(id);
    app.poll_hub_account();
    app.poll_os_opens();
    app.poll_journal_application();
    app.collect_plugin_file_shutdown();
}

/// 받은 칸을 가져온다. 창이 닫힌 뒤에 끝나도 결과를 알리고, 실패는 다음에 여는 페이지에 칸과 함께 남는다. 그사이
/// 로그아웃했으면 칸은 말하지 않는다.
#[test]
fn an_import_of_a_slot_is_told_after_the_window_closed() {
    use crate::app::settings::settings_change::test_support::capture_logs;
    use crate::app::settings::settings_export::ExportJob;
    use crate::settings_ui::ShareNext;
    use tasty_settings_share::doc::SectionKind;
    use tasty_ui_widgets::HubResultKind;
    let name = "an_import_of_a_slot_is_told_after_the_window_closed";
    if rerun_alone(module_path!(), name) {
        return;
    }
    let (hub, store) = (FakeHub::start(), FakeStore::default());
    with_window(|rig| {
        use_fakes(&mut rig.app.state.hub_account, &hub, &store, &rig.home);
        let path = rig.home.join_local("slot.toml");
        let mut settings = crate::settings::Settings::default();
        settings.overlay.toast_duration_ms = 4_321;
        ExportJob {
            path: path.clone(),
            overwrite: false,
            sections: vec![SectionKind::Overlay],
            device_name: None,
            settings,
            shortcuts: Default::default(),
        }
        .run()
        .expect("a document");
        let text = std::fs::read(&path).expect("a document");
        std::fs::remove_file(&path).expect("the slot has it");
        rig.app.os_opens.set_opener(|_| false);
        let open = || HubAsks {
            open: true,
            ..HubAsks::default()
        };
        ask(rig.app, open());
        until(rig.app, "the page", |state| state.login == SIGNED_OUT);
        ask(
            rig.app,
            HubAsks {
                sign_in: Some(pages()),
                ..HubAsks::default()
            },
        );
        let SignInState::Waiting { address, .. } = shown(rig.app).sign_in else {
            panic!("no address");
        };
        hub.approve(address.expose());
        let listed = |state: &HubAccountState| matches!(state.slots, SlotsState::Loaded(_));
        until(rig.app, "the slots", listed);

        for (fails, signs_out) in [(false, false), (true, false), (true, true)] {
            hub.stored(|stored| stored.other_saves(0, &text));
            ask(
                rig.app,
                HubAsks {
                    refresh: true,
                    ..HubAsks::default()
                },
            );
            until(rig.app, "the slots", listed);
            let SlotsState::Loaded(list) = shown(rig.app).slots else {
                panic!("no list");
            };
            rig.view().edits_for_test().show_hub_page_for_test();
            rig.view().press_share_for_test(ShareNext::Get(list, 1));
            let end = Instant::now() + WAIT;
            while !rig.view().hub_for_test().opened_a_slot_for_test() {
                assert!(Instant::now() < end, "the slot was not opened");
                frame(rig.app);
            }
            let config = rig.home.join_local("config.toml");
            let kept = rig.home.join_local("config.kept");
            if fails {
                // 파일의 자리에 폴더가 있으면 가져온 값을 쓰지 못한다.
                std::fs::rename(&config, &kept).expect("keep");
                std::fs::create_dir(&config).expect("block");
            }
            let log = capture_logs(|| {
                rig.share(ShareNext::ImportSlot);
                rig.close();
                if signs_out {
                    let app = &mut *rig.app;
                    let asks = HubAsks {
                        sign_out: true,
                        ..HubAsks::default()
                    };
                    app.state
                        .hub_account
                        .serve(asks, &(Arc::new(|| {}) as Wake));
                }
                rig.until("the import", |app| {
                    app.poll_hub_account();
                    let out = app.state.hub_account.state().login == SIGNED_OUT;
                    app.state.settings_share.is_empty() && out == signs_out
                });
            });
            if fails {
                std::fs::remove_dir(&config).expect("unblock");
                std::fs::rename(&kept, &config).expect("restore");
            }
            let results = rig.app.state.hub_account.state().results.clone();
            if !fails {
                assert!(log.contains(&crate::i18n::t_count("settings.share.imported", 1, &["1"])));
                assert!(results.is_empty(), "{results:?}");
                let settings = rig.app.current_settings().expect("settings");
                assert_eq!(settings.overlay.toast_duration_ms, 4_321);
            } else {
                assert!(log.contains(crate::i18n::t("settings.share.import_failed")));
                let last = results.first().expect("a result");
                assert!(matches!(last.kind, HubResultKind::ImportFailed(_)));
                let slot = last.slot.as_ref().map(|slot| slot.n);
                assert_eq!(slot, (!signs_out).then_some(1));
            }
            assert!(!log.contains("4321"), "the document is not logged");
            rig.open();
        }
    });
}
