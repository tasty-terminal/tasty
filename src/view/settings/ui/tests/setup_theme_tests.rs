//! 설정 창의 초안에서 마법사를 열고 닫은 뒤 초안의 테마와 사용자가 고친 색을 확인한다.

use super::setup_test_window::Window;
use super::*;
use crate::test_support::{IsolatedHome, rerun_alone};
use crate::view::hub_themes::Finished;
use tasty_settings::AppearanceSettings;
use tasty_utils::local_path::LocalPathExt as _;

pub(super) const MOCHA: &str = tasty_themes::BUILTIN_MOCHA_ID;
pub(super) const LATTE: &str = tasty_themes::BUILTIN_LATTE_ID;

/// 초안의 테마를 바꾸고 파란색을 고친 뒤의 외관 설정. 고친 색은 두 테마의 파란색과 다르다.
pub(super) fn edited(theme: &str) -> AppearanceSettings {
    let mut appearance = Settings::default().appearance;
    tasty_themes::apply_theme(&mut appearance, theme);
    appearance.theme_overrides.blue = Some(appearance.theme_base.red);
    appearance
}

/// 저장된 외관 설정이 `saved`이고 저장하지 않은 초안이 `draft`인 설정 창.
fn window(saved: AppearanceSettings, draft: AppearanceSettings) -> Window {
    let mut window = Window::open();
    window.settings.appearance = saved;
    window.pass(Vec::new());
    window.state.draft.as_mut().expect("draft").appearance = draft;
    window
}

/// 마법사에서 `picked`를 고르고(없으면 그대로 두고) 완료해 저장될 외관 설정을 돌려준다.
fn finish(window: &mut Window, picked: Option<&str>) -> AppearanceSettings {
    window.open_wizard();
    let setup = window.state.setup.as_mut().expect("wizard");
    setup.finish_for_test(picked);
    let (_, closed) = window.draw(Vec::new());
    assert_eq!(closed, Some(true));
    assert!(window.state.setup.is_none());
    window.settings.appearance.clone()
}

fn plain(theme: &str) -> AppearanceSettings {
    AppearanceSettings {
        theme_overrides: Default::default(),
        ..edited(theme)
    }
}

#[test]
fn finishing_with_the_drafts_theme_keeps_its_unsaved_colors() {
    let draft = edited(LATTE);
    for saved in [plain(MOCHA), plain(LATTE)] {
        let done = finish(&mut window(saved, draft.clone()), None);
        assert_eq!(done.theme, LATTE);
        assert!(done.theme_is_light);
        assert_eq!(done.theme_base.base, draft.theme_base.base);
        assert_eq!(done.theme_overrides, draft.theme_overrides);
    }
}

#[test]
fn finishing_with_the_saved_theme_drops_the_colors_edited_on_another_theme() {
    let done = finish(&mut window(plain(MOCHA), edited(LATTE)), Some(MOCHA));
    let mocha = plain(MOCHA);
    assert_eq!(done.theme, MOCHA);
    assert!(!done.theme_is_light);
    assert_eq!(done.theme_base.base, mocha.theme_base.base);
    assert_eq!(done.theme_overrides, mocha.theme_overrides);
}

#[test]
fn finishing_with_another_theme_takes_its_colors() {
    let done = finish(&mut window(edited(MOCHA), edited(MOCHA)), Some(LATTE));
    let latte = plain(LATTE);
    assert_eq!(done.theme, LATTE);
    assert!(done.theme_is_light);
    assert_eq!(done.theme_base.base, latte.theme_base.base);
    assert_eq!(done.theme_overrides, latte.theme_overrides);
}

#[test]
fn cancelling_keeps_the_draft_and_the_saved_theme() {
    let draft = edited(LATTE);
    let mut window = window(plain(MOCHA), draft.clone());
    window.open_wizard();
    window
        .state
        .setup
        .as_mut()
        .expect("wizard")
        .pick_theme_for_test(MOCHA);
    window.cancel_wizard();
    let kept = &window.state.draft.as_ref().expect("draft").appearance;
    assert_eq!(kept.theme, LATTE);
    assert_eq!(kept.theme_base.base, draft.theme_base.base);
    assert_eq!(kept.theme_overrides, draft.theme_overrides);
    assert_eq!(window.settings.appearance.theme, MOCHA);
}

/// 격리한 홈에 ocean 테마의 파일을 쓰고 목록을 다시 읽는다.
pub(super) fn write_ocean(base: &str) -> std::path::PathBuf {
    let dir = tasty_themes::themes_dir().expect("home");
    std::fs::create_dir_all(&dir).expect("themes folder");
    let file = dir.join_local("ocean.toml");
    let text = format!("[palette]\nbase = \"{base}\"\n");
    std::fs::write(&file, text).expect("theme");
    tasty_themes::rescan().expect("scan");
    file
}

/// 초안이 `start`인 설정 창에서 ocean을 제거하기 시작한 상태와, 제거를 끝내는 함수.
pub(super) fn removing_ocean(
    start: &AppearanceSettings,
) -> (
    Window,
    impl FnOnce(Result<Finished, tasty_hub::HubError>) + use<>,
) {
    let mut window = window(plain(MOCHA), start.clone());
    let hub = window.state.hub_themes.as_mut().expect("hub area");
    let end = hub.begin_removal("ocean", start);
    (window, end)
}

pub(super) fn draft(window: &mut Window) -> &mut AppearanceSettings {
    &mut window.state.draft.as_mut().expect("draft").appearance
}

/// 설정 창에서 시작한 제거가 마법사를 연 동안 끝나면, 마법사도 지운 테마에서 앞서 고른 테마로 돌아간다. 테마 목록이
/// 프로세스 전역이라 혼자 돈다.
#[test]
fn a_removal_started_in_settings_ends_in_the_wizard_too() {
    if rerun_alone(
        module_path!(),
        "a_removal_started_in_settings_ends_in_the_wizard_too",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let start = edited(LATTE);
    let ocean = write_ocean("#102331");
    let (mut window, end) = removing_ocean(&start);
    window.open_wizard();
    let setup = window.state.setup.as_mut().expect("wizard");
    setup.pick_theme_for_test("ocean");
    window.pass(Vec::new());
    std::fs::remove_file(&ocean).expect("remove");
    end(Ok(Finished::Removed));
    window.pass(Vec::new());

    let done = finish_open(&mut window);
    assert_eq!(done.theme, LATTE);
    assert_eq!(done.theme_base.base, start.theme_base.base);
    assert_eq!(done.theme_overrides, start.theme_overrides);
}

/// 제거하는 동안 고른 ocean을 초안에 둔 채 마법사를 열었다가 취소하거나 완료하면 앞서 고른 테마와 색으로 돌아간다. 테마
/// 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_draft_on_a_theme_removed_during_the_wizard_returns_to_the_earlier_one() {
    if rerun_alone(
        module_path!(),
        "a_draft_on_a_theme_removed_during_the_wizard_returns_to_the_earlier_one",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for finishes in [false, true] {
        let ocean = write_ocean("#102331");
        let start = edited(LATTE);
        let (mut window, end) = removing_ocean(&start);
        tasty_themes::apply_theme(draft(&mut window), "ocean");
        window.open_wizard();
        std::fs::remove_file(&ocean).expect("remove");
        end(Ok(Finished::Removed));
        let done = if finishes {
            finish_open(&mut window)
        } else {
            window.pass(Vec::new());
            window.cancel_wizard();
            window.pass(Vec::new());
            draft(&mut window).clone()
        };
        let case = format!("finishes {finishes}");
        assert_eq!(done.theme, LATTE, "{case}");
        assert!(done.theme_is_light, "{case}");
        assert_eq!(done.theme_base.base, start.theme_base.base, "{case}");
        assert_eq!(done.theme_overrides, start.theme_overrides, "{case}");
    }
}

/// 초안이 제거 중인 ocean일 때 연 마법사에서 다른 테마를 골라 둔 동안 제거가 끝나면, 고른 테마는 그대로이고 앞서 고른
/// 테마로 돌아가면 고친 색도 돌아온다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_theme_removed_while_the_wizard_shows_another_gives_back_the_earlier_colors() {
    if rerun_alone(
        module_path!(),
        "a_theme_removed_while_the_wizard_shows_another_gives_back_the_earlier_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let start = edited(LATTE);
    let mut failed = Vec::new();
    for (during, after) in [(MOCHA, None), (MOCHA, Some(LATTE)), (LATTE, None)] {
        let ocean = write_ocean("#102331");
        let (mut window, end) = removing_ocean(&start);
        tasty_themes::apply_theme(draft(&mut window), "ocean");
        window.open_wizard();
        let setup = window.state.setup.as_mut().expect("wizard");
        setup.pick_theme_for_test(during);
        window.pass(Vec::new());
        std::fs::remove_file(&ocean).expect("remove");
        end(Ok(Finished::Removed));
        window.pass(Vec::new());
        let setup = window.state.setup.as_mut().expect("wizard");
        if let Some(after) = after {
            setup.pick_theme_for_test(after);
        }
        let done = finish_open(&mut window);
        let case = format!("{during} then {after:?}");
        let theme = after.unwrap_or(during);
        assert_eq!(done.theme, theme, "{case}");
        let expected = if theme == LATTE {
            start.clone()
        } else {
            plain(theme)
        };
        assert_eq!(done.theme_is_light, expected.theme_is_light, "{case}");
        assert_eq!(done.theme_base.base, expected.theme_base.base, "{case}");
        if done.theme_overrides != expected.theme_overrides {
            failed.push(case);
        }
    }
    assert!(failed.is_empty(), "other edited colors: {failed:?}");
}

/// 열린 마법사를 그대로 완료해 저장될 외관 설정을 돌려준다.
fn finish_open(window: &mut Window) -> AppearanceSettings {
    let setup = window.state.setup.as_mut().expect("wizard");
    setup.finish_for_test(None);
    assert_eq!(window.draw(Vec::new()).1, Some(true));
    window.settings.appearance.clone()
}

/// 제거 중인 테마로 저장하거나 완료하면 제거가 끝난 뒤에 닫는다. 파일이 없어졌으면 앞서 고른 테마가, 사용자가 고쳐
/// 파일이 남았으면 고른 테마가 저장된다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn saving_a_theme_under_removal_waits_for_the_removal() {
    if rerun_alone(
        module_path!(),
        "saving_a_theme_under_removal_waits_for_the_removal",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for wizard in [false, true] {
        for kept in [false, true] {
            let case = format!("wizard {wizard}, kept {kept}");
            let ocean = write_ocean("#102331");
            let start = edited(LATTE);
            let (mut window, end) = removing_ocean(&start);
            if wizard {
                window.open_wizard();
                let setup = window.state.setup.as_mut().expect("wizard");
                setup.finish_for_test(Some("ocean"));
                assert_eq!(window.draw(Vec::new()).1, None, "{case}");
            } else {
                tasty_themes::apply_theme(draft(&mut window), "ocean");
                assert_eq!(window.click("button.save"), None, "{case}");
            }
            window.pass(Vec::new());
            assert_eq!(window.settings.appearance.theme, MOCHA, "{case}");

            if !kept {
                std::fs::remove_file(&ocean).expect("remove");
            }
            end(Ok(Finished::Removed));
            assert_eq!(window.draw(Vec::new()).1, Some(true), "{case}");
            let done = &window.settings.appearance;
            if kept {
                assert_eq!(done.theme, "ocean", "{case}");
                assert!(done.theme_overrides.blue.is_none(), "{case}");
            } else {
                assert_eq!(done.theme, LATTE, "{case}");
                assert_eq!(done.theme_base.base, start.theme_base.base, "{case}");
                assert_eq!(done.theme_overrides, start.theme_overrides, "{case}");
            }
        }
    }
}

/// 밖에서 기본색을 고친 테마를 다시 고르지 않고 완료하면 마법사가 그린 초안의 색을 저장한다. 테마 목록이 프로세스
/// 전역이라 혼자 돈다.
#[test]
fn finishing_keeps_the_drawn_colors_of_a_theme_edited_outside() {
    if rerun_alone(
        module_path!(),
        "finishing_keeps_the_drawn_colors_of_a_theme_edited_outside",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    write_ocean("#102331");
    let start = edited("ocean");
    write_ocean("#405060");
    let done = finish(&mut window(plain(MOCHA), start.clone()), None);
    assert_eq!(done.theme, "ocean");
    assert_eq!(done.theme_base.base, start.theme_base.base);
    assert_eq!(done.theme_overrides, start.theme_overrides);
}

/// 마법사에서 그 테마를 업데이트했으면 파일의 새 기본색을 저장하고 고친 색은 남긴다. 업데이트는 마법사의 영역과 같은
/// 작업 목록을 쓰는 다른 영역으로 흉내 낸다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn finishing_after_an_update_in_the_wizard_takes_the_new_colors() {
    if rerun_alone(
        module_path!(),
        "finishing_after_an_update_in_the_wizard_takes_the_new_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    write_ocean("#102331");
    let start = edited("ocean");
    let mut window = window(plain(MOCHA), start.clone());
    window.open_wizard();
    write_ocean("#405060");
    let updated = edited("ocean");
    assert_ne!(updated.theme_base.base, start.theme_base.base);
    let mut hub = HubThemes::new("ocean").expect("hub area");
    hub.end_change(Ok(Finished::Installed("ocean".into())));
    let done = finish_open(&mut window);
    assert_eq!(done.theme, "ocean");
    assert_eq!(done.theme_base.base, updated.theme_base.base);
    assert_eq!(done.theme_overrides, start.theme_overrides);
}

/// 제거가 끝나기 전에 닫고 다시 연 설정 창도 그 테마로 저장하거나 완료하면 제거를 기다린다. 파일이 없어졌으면 닫힌 창의
/// 초안이 아니라 새 창에서 앞서 고른 테마와 색이 저장된다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_reopened_window_waits_for_the_removal_left_by_the_closed_one() {
    if rerun_alone(
        module_path!(),
        "a_reopened_window_waits_for_the_removal_left_by_the_closed_one",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for opens in ["settings", "wizard in settings", "wizard alone"] {
        for kept in [false, true] {
            let case = format!("{opens}, kept {kept}");
            let ocean = write_ocean("#102331");
            let start = edited(LATTE);
            let (closed, end) = removing_ocean(&start);
            drop(closed);

            let saved = edited(MOCHA);
            let mut window = Window::open();
            window.settings.appearance = saved.clone();
            if opens == "wizard alone" {
                show_only_the_wizard(&mut window);
            }
            window.pass(Vec::new());
            if opens == "settings" {
                tasty_themes::apply_theme(draft(&mut window), "ocean");
                assert_eq!(window.click("button.save"), None, "{case}");
            } else {
                if opens == "wizard in settings" {
                    window.open_wizard();
                }
                let setup = window.state.setup.as_mut().expect("wizard");
                setup.finish_for_test(Some("ocean"));
                assert_eq!(window.draw(Vec::new()).1, None, "{case}");
            }
            window.pass(Vec::new());

            if !kept {
                std::fs::remove_file(&ocean).expect("remove");
            }
            end(Ok(Finished::Removed));
            assert_eq!(window.draw(Vec::new()).1, Some(true), "{case}");
            let done = &window.settings.appearance;
            if kept {
                assert_eq!(done.theme, "ocean", "{case}");
            } else {
                assert_eq!(done.theme, MOCHA, "{case}");
                assert_eq!(done.theme_base.base, saved.theme_base.base, "{case}");
                assert_eq!(done.theme_overrides, saved.theme_overrides, "{case}");
            }
        }
    }
}

/// 설정 창을 거치지 않고 마법사만 연 창으로 만든다.
fn show_only_the_wizard(window: &mut Window) {
    window.state.setup_only = true;
    window.state.setup = Some(Box::new(crate::app::startup::first_run::Screen::reopen(
        &tasty_egui_theme::new_context(),
        window.settings.clone(),
    )));
}

/// 창이 모두 닫힌 동안 쓰고 있는 ocean의 업데이트가 끝나면 다음에 연 창이 새 기본색을 저장하고 고친 색은 남긴다. 다른
/// 테마의 설치가 끝났으면 밖에서 고친 ocean의 색을 읽지 않는다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn an_update_that_ends_while_no_window_is_open_changes_the_next_draft_colors() {
    if rerun_alone(
        module_path!(),
        "an_update_that_ends_while_no_window_is_open_changes_the_next_draft_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let mut failed = Vec::new();
    for installed in ["ocean", "dune"] {
        for opens in ["settings", "wizard in settings", "wizard alone"] {
            write_ocean("#102331");
            let start = edited("ocean");
            let mut closed = window(start.clone(), start.clone());
            let hub = closed.state.hub_themes.as_mut().expect("hub area");
            let end = hub.begin_install();
            drop(closed);
            write_ocean("#405060");
            let updated = edited("ocean");
            end(Ok(Finished::Installed(installed.into())));

            let mut window = Window::open();
            window.settings.appearance = start.clone();
            if opens == "wizard alone" {
                show_only_the_wizard(&mut window);
            }
            window.pass(Vec::new());
            let done = match opens {
                "settings" => {
                    assert_eq!(window.click("button.save"), Some(true));
                    window.settings.appearance.clone()
                }
                "wizard in settings" => finish(&mut window, None),
                _ => finish_open(&mut window),
            };
            let expected = if installed == "ocean" {
                &updated
            } else {
                &start
            };
            assert_eq!(done.theme, "ocean", "{installed}, {opens}");
            assert_eq!(done.theme_overrides, start.theme_overrides);
            if done.theme_base != expected.theme_base {
                failed.push(format!("{installed}, {opens}: {:?}", done.theme_base.base));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// 창이 모두 닫힌 동안 끝난 작업은 나중에 연 창의 선택을 바꾸거나 실패로 보이지 않는다. 테마 목록은 새로 읽는다. 테마
/// 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_change_that_ends_while_no_window_is_open_only_refreshes_the_list() {
    if rerun_alone(
        module_path!(),
        "a_change_that_ends_while_no_window_is_open_only_refreshes_the_list",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for fails in [false, true] {
        let ocean = write_ocean("#102331");
        let start = edited(LATTE);
        let (closed, end) = removing_ocean(&start);
        drop(closed);
        std::fs::remove_file(&ocean).expect("remove");
        end(if fails {
            Err(std::io::Error::other("the record was not written").into())
        } else {
            Ok(Finished::Removed)
        });

        let saved = edited(MOCHA);
        let mut window = window(saved.clone(), saved.clone());
        window.pass(Vec::new());
        assert_eq!(draft(&mut window).theme, MOCHA);
        assert_eq!(draft(&mut window).theme_overrides, saved.theme_overrides);
        let hub = window.state.hub_themes.as_ref().expect("hub area");
        assert!(!hub.change_failed());
        assert!(!hub.is_removing("ocean"));
        let listed = tasty_themes::scan_themes();
        assert!(listed.iter().all(|theme| theme.id != "ocean"));
    }
}

/// 설정 창에서 시작한 ocean 업데이트가 마법사를 연 동안 끝나면 완료와 취소가 같은 새 기본색을 남긴다. 사용자가 고친 색은
/// 그대로다. 다른 테마의 설치가 끝났으면 밖에서 고친 ocean의 색을 읽지 않고 그 테마를 고르지도 않는다. 테마 목록이
/// 프로세스 전역이라 혼자 돈다.
#[test]
fn an_update_started_in_settings_and_ended_in_the_wizard_changes_the_draft_colors() {
    if rerun_alone(
        module_path!(),
        "an_update_started_in_settings_and_ended_in_the_wizard_changes_the_draft_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for installed in ["ocean", "dune"] {
        for finishes in [true, false] {
            let case = format!("{installed}, finishes {finishes}");
            write_ocean("#102331");
            let start = edited("ocean");
            let mut window = window(plain(MOCHA), start.clone());
            let end = window
                .state
                .hub_themes
                .as_mut()
                .expect("hub area")
                .begin_install();
            window.open_wizard();
            window.pass(Vec::new());
            write_ocean("#405060");
            let updated = edited("ocean");
            end(Ok(Finished::Installed(installed.into())));
            window.pass(Vec::new());
            let done = if finishes {
                finish_open(&mut window)
            } else {
                window.cancel_wizard();
                window.pass(Vec::new());
                draft(&mut window).clone()
            };
            let expected = if installed == "ocean" {
                updated
            } else {
                start.clone()
            };
            assert_eq!(done.theme, "ocean", "{case}");
            assert_eq!(done.theme_base.base, expected.theme_base.base, "{case}");
            assert_eq!(done.theme_overrides, start.theme_overrides, "{case}");
        }
    }
}

/// 마법사에서 ocean을 업데이트하고 취소하면 설정 초안이 새 기본색을 받는다. 이어서 저장해도, 마법사를 다시 열어 그대로
/// 완료해도 그 색이 저장된다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn an_update_in_a_cancelled_wizard_reaches_the_settings_draft() {
    if rerun_alone(
        module_path!(),
        "an_update_in_a_cancelled_wizard_reaches_the_settings_draft",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for reopens in [false, true] {
        write_ocean("#102331");
        let start = edited("ocean");
        let mut window = window(plain(MOCHA), start.clone());
        window.open_wizard();
        let setup = window.state.setup.as_mut().expect("wizard");
        let end = setup.hub_for_test().begin_install();
        write_ocean("#405060");
        let updated = edited("ocean");
        end(Ok(Finished::Installed("ocean".into())));
        window.pass(Vec::new());
        window.cancel_wizard();
        let done = if reopens {
            finish(&mut window, None)
        } else {
            assert_eq!(window.click("button.save"), Some(true));
            window.settings.appearance.clone()
        };
        assert_eq!(done.theme, "ocean", "reopens {reopens}");
        assert_eq!(
            done.theme_base.base, updated.theme_base.base,
            "reopens {reopens}"
        );
        assert_eq!(done.theme_overrides, start.theme_overrides);
    }
}

/// 제거하던 스레드가 결과 없이 죽어도 창을 깨워, 입력이 없어도 기다리던 Save와 완료가 이어진다. 파일이 남아 있으므로
/// 고른 테마가 저장된다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_worker_that_dies_lets_the_waiting_save_go_on() {
    if rerun_alone(
        module_path!(),
        "a_worker_that_dies_lets_the_waiting_save_go_on",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for wizard in [false, true] {
        write_ocean("#102331");
        let start = edited(LATTE);
        let mut window = window(plain(MOCHA), start.clone());
        let ctx = window.ctx.clone();
        let hub = window.state.hub_themes.as_mut().expect("hub area");
        let die = hub.begin_crashing_removal("ocean", &start, &ctx);
        if wizard {
            window.open_wizard();
            let setup = window.state.setup.as_mut().expect("wizard");
            setup.finish_for_test(Some("ocean"));
        } else {
            tasty_themes::apply_theme(draft(&mut window), "ocean");
            assert_eq!(window.click("button.save"), None);
        }
        let repaints = window.repaints();
        die.send(()).expect("the worker waits");
        repaints
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("wizard {wizard}: nothing redraws the window"));
        assert_eq!(window.draw(Vec::new()).1, Some(true), "wizard {wizard}");
        assert_eq!(window.settings.appearance.theme, "ocean");
    }
}

/// 되돌아갈 dune의 파일도 없어졌으면 마법사도 설정 창처럼 Mocha로 저장한다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn a_missing_earlier_theme_gives_way_to_the_fallback() {
    if rerun_alone(
        module_path!(),
        "a_missing_earlier_theme_gives_way_to_the_fallback",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let mut saved = Vec::new();
    for wizard in [false, true] {
        let ocean = write_ocean("#102331");
        let dune = ocean.with_file_name("dune.toml");
        std::fs::copy(&ocean, &dune).expect("copy");
        tasty_themes::rescan().expect("scan");
        let start = edited("dune");
        let (mut window, end) = removing_ocean(&start);
        if wizard {
            window.open_wizard();
            let setup = window.state.setup.as_mut().expect("wizard");
            setup.finish_for_test(Some("ocean"));
            assert_eq!(window.draw(Vec::new()).1, None);
        } else {
            tasty_themes::apply_theme(draft(&mut window), "ocean");
            assert_eq!(window.click("button.save"), None);
        }
        std::fs::remove_file(&ocean).expect("remove");
        std::fs::remove_file(&dune).expect("remove");
        end(Ok(Finished::Removed));
        assert_eq!(window.draw(Vec::new()).1, Some(true), "wizard {wizard}");
        let done = window.settings.appearance.clone();
        assert_eq!(done.theme, MOCHA, "wizard {wizard}");
        assert!(!done.theme_is_light, "wizard {wizard}");
        saved.push(format!("{:?}{:?}", done.theme_base, done.theme_overrides));
    }
    assert_eq!(saved[0], saved[1], "the window and the wizard differ");
}

/// 테마 화면에 들어오면 이 창이 쓰는 데이터 루트의 테마 폴더를 다시 읽는다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[test]
fn entering_the_theme_page_rereads_the_folder_of_this_window() {
    if rerun_alone(
        module_path!(),
        "entering_the_theme_page_rereads_the_folder_of_this_window",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let ocean = write_ocean("#102331");
    let mut window = window(plain(MOCHA), edited(MOCHA));
    std::fs::copy(&ocean, ocean.with_file_name("dune.toml")).expect("copy");
    window.state.active_tab = SettingsTab::Appearance;
    window.state.appearance_sub_tab = AppearanceSubTab::Theme;
    window.draw(Vec::new());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    assert!(
        tasty_utils::test_wait::holds_by(deadline, || {
            let themes = tasty_themes::scan_themes();
            ["dune", "ocean"]
                .iter()
                .all(|id| themes.iter().any(|theme| theme.id == *id))
        }),
        "the themes of this window are listed"
    );
}

/// 기다리는 동안 다른 테마를 누르면 제거가 끝나도 저장하지 않고, 다시 누른 Save가 그 테마를 저장한다. 테마 목록이
/// 프로세스 전역이라 혼자 돈다.
#[test]
fn picking_another_theme_withdraws_the_waiting_save() {
    if rerun_alone(
        module_path!(),
        "picking_another_theme_withdraws_the_waiting_save",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    tasty_themes::first_run_init().expect("built-in themes");
    let start = edited(MOCHA);
    for ends_while_pressed in [false, true] {
        let case = format!("ends while pressed {ends_while_pressed}");
        let ocean = write_ocean("#102331");
        let (mut window, end) = removing_ocean(&start);
        window.state.active_tab = SettingsTab::Appearance;
        window.state.appearance_sub_tab = AppearanceSubTab::Theme;
        tasty_themes::apply_theme(draft(&mut window), "ocean");
        assert_eq!(window.click("button.save"), None);
        let themes = tasty_themes::scan_themes();
        let latte = themes.iter().find(|theme| theme.id == LATTE);
        let at = window.text_at(&latte.expect("latte is listed").label);
        let release = window.press(at);
        if ends_while_pressed {
            std::fs::remove_file(&ocean).expect("remove");
            end(Ok(Finished::Removed));
            window.pass(Vec::new());
        }
        assert_eq!(window.draw(vec![release]).1, None, "{case}");
        assert_eq!(window.draw(Vec::new()).1, None, "{case}");
        assert_eq!(window.settings.appearance.theme, MOCHA, "{case}");
        assert_eq!(window.click("button.save"), Some(true), "{case}");
        let done = &window.settings.appearance;
        assert_eq!(done.theme, LATTE, "{case}");
        assert!(done.theme_is_light, "{case}");
    }
}

/// 기다리는 마법사에서 취소·뒤로·제목 줄 닫기를 누르고 있는 동안 제거가 끝나도 완료하지 않고, 뗀 패스에 그 버튼을
/// 처리한다. 버튼이 아닌 곳을 눌렀으면 뗀 패스에 완료한다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[cfg(target_os = "linux")]
#[test]
fn a_waiting_wizard_does_not_finish_while_a_button_is_held() {
    if rerun_alone(
        module_path!(),
        "a_waiting_wizard_does_not_finish_while_a_button_is_held",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for pressed in ["cancel", "back", "titlebar", "nothing"] {
        let ocean = write_ocean("#102331");
        let start = edited(LATTE);
        let (window, end) = removing_ocean(&start);
        let mut window = window.with_titlebar();
        window.open_wizard();
        let setup = window.state.setup.as_mut().expect("wizard");
        setup.finish_for_test(Some("ocean"));
        window.pass(Vec::new());
        let at = match pressed {
            "cancel" => window.text_at(t("setup.cancel")),
            "back" => window.text_at(t("setup.back")),
            "titlebar" => window.close_at,
            _ => egui::pos2(5.0, 500.0),
        };
        let release = window.press(at);
        std::fs::remove_file(&ocean).expect("remove");
        end(Ok(Finished::Removed));
        for _ in 0..3 {
            window.pass(Vec::new());
        }
        let closed = window.draw(vec![release]).1;
        let expected = match pressed {
            "titlebar" => Some(false),
            "nothing" => Some(true),
            _ => None,
        };
        assert_eq!(closed, expected, "{pressed}");
        let saved = if pressed == "nothing" { LATTE } else { MOCHA };
        assert_eq!(window.settings.appearance.theme, saved, "{pressed}");
        if expected.is_none() {
            assert_eq!(window.state.setup.is_some(), pressed == "back");
            window.pass(Vec::new());
            window.pass(Vec::new());
        }
    }
}

/// 마법사를 누른 채 뗌을 받지 못하게 되면(창 포커스를 잃음, 포인터가 사라짐, 제목 줄을 끌어 창을 옮긴 뒤 Esc) 그 누름은
/// 기다리는 완료를 막지 않는다. 제거가 먼저 끝났어도 뗌 없이 완료하고, 그 뒤에 새로 누르면 다시 뗄 때까지 기다린다. 테마
/// 목록이 프로세스 전역이라 혼자 돈다.
#[cfg(target_os = "linux")]
#[test]
fn a_waiting_wizard_finishes_when_the_release_never_comes() {
    if rerun_alone(
        module_path!(),
        "a_waiting_wizard_finishes_when_the_release_never_comes",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let mut failed = Vec::new();
    for lost in ["focus", "pointer", "titlebar"] {
        for order in ["lost first", "removed first", "pressed again"] {
            let ocean = write_ocean("#102331");
            let (window, end) = removing_ocean(&edited(LATTE));
            let mut window = window.with_titlebar();
            window.open_wizard();
            let setup = window.state.setup.as_mut().expect("wizard");
            setup.finish_for_test(Some("ocean"));
            window.pass(Vec::new());
            let body = egui::pos2(5.0, 500.0);
            let remove = || {
                std::fs::remove_file(&ocean).expect("remove");
                end(Ok(Finished::Removed));
            };
            let titlebar = egui::pos2(300.0, window.close_at.y);
            window.press(if lost == "titlebar" { titlebar } else { body });
            if lost == "titlebar" {
                let drag = egui::Id::unique(crate::adapters::ui::titlebar::DRAG_AREA_ID);
                window.pass(vec![egui::Event::PointerMoved(egui::pos2(
                    340.0, titlebar.y,
                ))]);
                assert!(window.ctx.is_being_dragged(drag));
            }
            // 제목 줄을 끄는 동안은 완료를 막지 않으므로 제거가 먼저 끝나는 순서가 없다.
            let mut remove = Some(remove);
            if order == "removed first" && lost != "titlebar" {
                remove.take().expect("once")();
                window.pass(Vec::new());
                window.pass(Vec::new());
            }
            let events = match lost {
                "focus" => {
                    window.focused = false;
                    vec![egui::Event::WindowFocused(false)]
                }
                "pointer" => vec![egui::Event::PointerGone],
                _ => vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            };
            let mut closed = window.draw(events).1;
            assert!(window.ctx.input(|i| i.pointer.any_down()), "{lost}");
            if let Some(remove) = remove {
                assert_eq!(closed, None, "{lost}, {order}");
                // 돌아온 창에서도 지난 누름은 세지 않는다.
                window.focused = true;
                window.pass(vec![
                    egui::Event::WindowFocused(true),
                    egui::Event::PointerMoved(body),
                ]);
                let release = (order == "pressed again").then(|| window.press(body));
                remove();
                closed = window.draw(Vec::new()).1;
                if let Some(release) = release {
                    assert_eq!(closed, None, "{lost}, {order}");
                    closed = window.draw(vec![release]).1;
                }
            }
            if closed != Some(true) || window.settings.appearance.theme != LATTE {
                failed.push(format!("{lost}, {order}: {closed:?}"));
            }
            // 끝나지 않은 창이 다음 경우에 작업을 남기지 않게 한다.
            if closed.is_none() {
                window.cancel_wizard();
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// ocean을 고른 완료가 제거를 기다리는 마법사와, ocean의 파일을 지우고 제거를 끝내는 함수.
#[cfg(target_os = "linux")]
fn waiting_wizard() -> (Window, impl FnOnce()) {
    let ocean = write_ocean("#102331");
    let (window, end) = removing_ocean(&edited(LATTE));
    let mut window = window.with_titlebar();
    window.open_wizard();
    let setup = window.state.setup.as_mut().expect("wizard");
    setup.finish_for_test(Some("ocean"));
    window.pass(Vec::new());
    (window, move || {
        std::fs::remove_file(&ocean).expect("remove");
        end(Ok(Finished::Removed));
    })
}

/// 뗌을 잃는 사건과 돌아오는 사건이 한 패스에 함께 와도 그 앞의 누름은 완료를 막지 않는다. 같은 패스에서 그 뒤에 새로
/// 눌렀으면 뗄 때까지 기다린다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[cfg(target_os = "linux")]
#[test]
fn a_release_lost_and_regained_in_one_pass_does_not_hold_the_wizard() {
    if rerun_alone(
        module_path!(),
        "a_release_lost_and_regained_in_one_pass_does_not_hold_the_wizard",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let body = egui::pos2(5.0, 500.0);
    let press = || egui::Event::PointerButton {
        pos: body,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    let mut failed = Vec::new();
    for lost in [egui::Event::PointerGone, egui::Event::WindowFocused(false)] {
        for (order, held) in [
            ("pressed before", false),
            ("pressed in the pass, then lost", false),
            ("pressed again after", true),
        ] {
            let (mut window, remove) = waiting_wizard();
            let mut events = Vec::new();
            if order == "pressed in the pass, then lost" {
                events.extend([egui::Event::PointerMoved(body), press()]);
            } else {
                window.press(body);
            }
            events.extend([
                lost.clone(),
                egui::Event::WindowFocused(true),
                egui::Event::PointerMoved(body),
            ]);
            if held {
                events.push(press());
            }
            window.pass(events);
            remove();
            let mut closed = window.draw(Vec::new()).1;
            if closed != (!held).then_some(true) {
                failed.push(format!("{lost:?}, {order}: {closed:?}"));
            }
            if closed.is_none() {
                let mut release = press();
                if let egui::Event::PointerButton { pressed, .. } = &mut release {
                    *pressed = false;
                }
                closed = window.draw(vec![release]).1;
            }
            assert_eq!(closed, Some(true), "{lost:?}, {order}");
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// 제목 줄을 끈 뒤 뗌을 받지 못해 egui의 끌기 상태가 남아도, 본문을 새로 누르면 뗄 때까지 완료하지 않는다. 그 뒤 제목
/// 줄을 다시 끌면 그 눌림은 완료를 막지 않는다. 테마 목록이 프로세스 전역이라 혼자 돈다.
#[cfg(target_os = "linux")]
#[test]
fn a_press_after_moving_the_window_holds_the_waiting_wizard() {
    if rerun_alone(
        module_path!(),
        "a_press_after_moving_the_window_holds_the_waiting_wizard",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let body = egui::pos2(5.0, 500.0);
    let drag = egui::Id::unique(crate::adapters::ui::titlebar::DRAG_AREA_ID);
    let drag_titlebar = |window: &mut Window| {
        let y = window.close_at.y;
        window.press(egui::pos2(300.0, y));
        window.pass(vec![egui::Event::PointerMoved(egui::pos2(340.0, y))]);
        assert!(window.ctx.is_being_dragged(drag));
    };
    for drags_again in [false, true] {
        let (mut window, remove) = waiting_wizard();
        drag_titlebar(&mut window);
        let release = window.press(body);
        assert!(window.ctx.is_being_dragged(drag), "the old drag is left");
        if drags_again {
            window.pass(vec![release]);
            drag_titlebar(&mut window);
            remove();
            assert_eq!(window.draw(Vec::new()).1, Some(true));
        } else {
            remove();
            for _ in 0..3 {
                window.pass(Vec::new());
            }
            assert_eq!(window.draw(vec![release]).1, Some(true));
        }
        assert_eq!(window.settings.appearance.theme, LATTE);
    }
}

/// 제거가 끝난 패스에 취소나 제목 줄로 닫으면 저장하지 않는다. 다시 연 마법사의 완료도 같다. 테마 목록이 프로세스
/// 전역이라 혼자 돈다.
#[cfg(target_os = "linux")]
#[test]
fn closing_in_the_pass_that_ends_the_wait_saves_nothing() {
    if rerun_alone(
        module_path!(),
        "closing_in_the_pass_that_ends_the_wait_saves_nothing",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for wizard in [false, true] {
        for titlebar in [false, true] {
            let case = format!("wizard {wizard}, titlebar {titlebar}");
            let ocean = write_ocean("#102331");
            let start = edited(LATTE);
            let (mut window, end) = removing_ocean(&start);
            window = window.with_titlebar();
            if wizard {
                window.open_wizard();
                let setup = window.state.setup.as_mut().expect("wizard");
                setup.finish_for_test(Some("ocean"));
            } else {
                tasty_themes::apply_theme(draft(&mut window), "ocean");
                assert_eq!(window.click("button.save"), None, "{case}");
            }
            window.pass(Vec::new());
            let at = match (titlebar, wizard) {
                (true, _) => window.close_at,
                (false, true) => window.text_at(t("setup.cancel")),
                (false, false) => window.text_at(t("button.cancel")),
            };
            let release = window.press(at);
            std::fs::remove_file(&ocean).expect("remove");
            end(Ok(Finished::Removed));
            let closed = window.draw(vec![release]).1;
            // 설정 창 안에서 연 마법사의 취소는 설정 창으로 돌아간다.
            let stays = wizard && !titlebar;
            assert_eq!(closed, (!stays).then_some(false), "{case}");
            assert_eq!(window.settings.appearance.theme, MOCHA, "{case}");
        }
    }
}
