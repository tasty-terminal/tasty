//! 테마 제거를 기다리는 Save를 사용자의 다음 입력이 거두는지 확인한다. 누름과 뗌은 다른 패스로 넣는다. 테마 목록이
//! 프로세스 전역이라 시험마다 혼자 돈다.

use super::file_chooser_popup_tests::conflicting_binding;
use super::setup_test_window::Window;
use super::setup_theme_tests::{LATTE, MOCHA, draft, edited, removing_ocean, write_ocean};
use super::*;
use crate::test_support::{IsolatedHome, rerun_alone};
use crate::view::hub_themes::Finished;

/// 제거 중인 ocean을 고른 설정 창과, ocean의 파일을 지우고 제거를 끝내는 함수. 되돌아갈 테마는 latte이고 저장된 테마는
/// mocha다.
fn removing() -> (Window, impl FnOnce()) {
    let ocean = write_ocean("#102331");
    let start = edited(LATTE);
    let (mut window, end) = removing_ocean(&start);
    tasty_themes::apply_theme(draft(&mut window), "ocean");
    (window, move || {
        std::fs::remove_file(&ocean).expect("remove");
        end(Ok(Finished::Removed));
    })
}

/// [`removing`]에서 `prepare`로 화면을 고른 뒤 Save를 누른 상태.
fn waiting_save(prepare: impl FnOnce(&mut Window)) -> (Window, impl FnOnce()) {
    let (mut window, end) = removing();
    prepare(&mut window);
    assert_eq!(window.click("button.save"), None);
    (window, end)
}

fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 키를 눌렀다가 다른 패스에 뗀다.
fn tap(window: &mut Window, key: egui::Key) {
    window.pass(vec![key_event(key, true)]);
    window.pass(vec![key_event(key, false)]);
}

fn type_text(window: &mut Window, text: &str) {
    window.pass(vec![egui::Event::Text(text.into())]);
}

/// 글자 `label`을 그린 자리를 누르고 뗀다.
fn click_at(window: &mut Window, label: &str) {
    let at = window.text_at(label);
    let release = window.press(at);
    window.pass(vec![release]);
}

/// 입력 없이 여러 번 그려도 창이 닫히지 않고 저장되지 않는다.
fn stays_open(window: &mut Window, case: &str) {
    for _ in 0..5 {
        assert_eq!(window.draw(Vec::new()).1, None, "{case}");
    }
    assert_eq!(window.settings.appearance.theme, MOCHA, "{case}");
}

/// Save를 다시 누르면 제거가 끝난 초안이 저장되고 창이 닫힌다.
fn saves_again(window: &mut Window, case: &str) {
    assert_eq!(window.click("button.save"), Some(true), "{case}");
    assert_eq!(window.settings.appearance.theme, LATTE, "{case}");
}

/// 기다리는 동안 취소나 제목 줄 닫기를 누르면, 누른 뒤 떼기 전에 제거가 끝나도 저장하지 않고 닫는다.
#[cfg(target_os = "linux")]
#[test]
fn closing_a_waiting_window_saves_nothing() {
    if rerun_alone(module_path!(), "closing_a_waiting_window_saves_nothing") {
        return;
    }
    let _home = IsolatedHome::new();
    for titlebar in [false, true] {
        for typing in [false, true] {
            let case = format!("titlebar {titlebar}, typing {typing}");
            let (window, end_removal) = waiting_save(show_scrollback);
            let mut window = window.with_titlebar();
            window.pass(Vec::new());
            if typing {
                click_at(&mut window, "137");
                tap(&mut window, egui::Key::Home);
                type_text(&mut window, "2");
            }
            let at = if titlebar {
                window.close_at
            } else {
                window.text_at(t("button.cancel"))
            };
            let release = window.press(at);
            end_removal();
            stays_open(&mut window, &case);
            assert_eq!(window.draw(vec![release]).1, Some(false), "{case}");
            assert_eq!(window.settings.appearance.theme, MOCHA, "{case}");
        }
    }
}

fn show_scrollback(window: &mut Window) {
    window.state.active_tab = SettingsTab::Terminal;
    window.state.terminal_sub_tab = TerminalSubTab::General;
    let draft = window.state.draft.as_mut().expect("draft");
    draft.general.scrollback_lines = 137;
}

fn show_budget(window: &mut Window) {
    window.state.active_tab = SettingsTab::Misc;
    window.state.misc_sub_tab = MiscSubTab::Budget;
    let draft = window.state.draft.as_mut().expect("draft");
    draft.agent.budget_memory_mib = Some(137);
}

/// 기다리는 동안 숫자를 치면 제거가 끝나도 창이 남고, 다시 누른 Save가 그 숫자를 저장한다.
#[test]
fn typing_a_number_withdraws_the_waiting_save() {
    if rerun_alone(module_path!(), "typing_a_number_withdraws_the_waiting_save") {
        return;
    }
    let _home = IsolatedHome::new();
    for budget in [false, true] {
        let case = format!("budget {budget}");
        let (show, shown): (fn(&mut Window), _) = if budget {
            (show_budget, "137Mi")
        } else {
            (show_scrollback, "137")
        };
        let (mut window, end_removal) = waiting_save(show);
        click_at(&mut window, shown);
        tap(&mut window, egui::Key::Home);
        type_text(&mut window, "2");
        end_removal();
        stays_open(&mut window, &case);
        saves_again(&mut window, &case);
        let saved = if budget {
            window.settings.agent.budget_memory_mib.map(|v| v as usize)
        } else {
            Some(window.settings.general.scrollback_lines)
        };
        assert_eq!(saved, Some(2137), "{case}");
    }
}

/// 기다리는 동안 스크립트 이름을 고치면 제거가 끝나도 편집이 남고, Enter 뒤에 누른 Save가 새 이름을 저장한다.
#[test]
fn renaming_a_script_withdraws_the_waiting_save() {
    if rerun_alone(
        module_path!(),
        "renaming_a_script_withdraws_the_waiting_save",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let (mut window, end_removal) = waiting_save(|window| {
        window.state.active_tab = SettingsTab::Misc;
        window.state.misc_sub_tab = MiscSubTab::Scripts;
        let draft = window.state.draft.as_mut().expect("draft");
        draft
            .scripts
            .add("build".into(), "build.sh".into(), String::new());
    });
    // 편집 줄에도 Save가 있어 푸터의 Save를 누른 뒤에 연다.
    let draft = window.state.draft.as_ref().expect("draft");
    let id = draft.scripts.iter().next().expect("script").id.clone();
    window.state.scripts.start_rename_for_test(&id, "build");
    click_at(&mut window, "build");
    tap(&mut window, egui::Key::End);
    type_text(&mut window, "-all");
    end_removal();
    stays_open(&mut window, "rename");
    tap(&mut window, egui::Key::Enter);
    stays_open(&mut window, "renamed");
    saves_again(&mut window, "rename");
    let names: Vec<_> = window.settings.scripts.iter().map(|s| &s.name).collect();
    assert_eq!(names, ["build-all"]);
}

/// 기다리는 동안 훅 핸들러의 호출 목록을 고치면 제거가 끝나도 편집기가 남고, Apply 뒤에 누른 Save가 그 목록을 넘긴다.
#[test]
fn editing_a_hook_handler_withdraws_the_waiting_save() {
    use crate::app::settings::settings_edit::RegistryEdit;
    if rerun_alone(
        module_path!(),
        "editing_a_hook_handler_withdraws_the_waiting_save",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    crate::hook_handler::global().install_host_defaults(
        "[[handler]]\nid = \"probe\"\nsource = \"hook\"\npriority = 10\n\
         [handler.action]\nkind = \"ipc_sequence\"\ncalls = [{ method = \"system.info\" }]\n",
    );
    let (mut window, end_removal) = waiting_save(|window| {
        window.state.active_tab = SettingsTab::FileHandler;
        window.state.file_handler_sub_tab = FileHandlerSubTab::HookHandlers;
    });
    click_at(
        &mut window,
        t("settings.file_handler.hook_handlers.seq_edit"),
    );
    window.pass(Vec::new());
    type_text(&mut window, "system.version\n");
    end_removal();
    stays_open(&mut window, "hook");
    click_at(
        &mut window,
        t("settings.file_handler.hook_handlers.seq_apply"),
    );
    saves_again(&mut window, "hook");
    let edits = std::mem::take(&mut window.state.hook_edit_draft).into_edits();
    assert!(matches!(edits[..], [RegistryEdit::UpsertHook(_)]));
}

/// 기다리는 동안 폴더 선택을 열면 제거가 끝나도 창이 남고, 고르거나 취소한 뒤에 누른 Save가 저장한다.
#[test]
fn opening_a_folder_chooser_withdraws_the_waiting_save() {
    if rerun_alone(
        module_path!(),
        "opening_a_folder_chooser_withdraws_the_waiting_save",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let folder = tempfile::tempdir().expect("tempdir");
    for picks in [true, false] {
        let case = format!("picks {picks}");
        let (mut window, end_removal) = waiting_save(|window| {
            window.state.active_tab = SettingsTab::General;
            window.state.general_sub_tab = GeneralSubTab::RemoteTransfer;
            let draft = window.state.draft.as_mut().expect("draft");
            draft.remote_transfer.dir = folder.path().to_string_lossy().into_owned();
        });
        click_at(&mut window, t("settings.remote_transfer.browse"));
        assert!(window.state.file_chooser.is_pending(), "{case}");
        window.state.file_chooser.read_empty_for_test();
        window.pass(Vec::new());
        end_removal();
        stays_open(&mut window, &case);
        if picks {
            click_at(&mut window, t("picker.folder.confirm"));
        } else {
            tap(&mut window, egui::Key::Escape);
        }
        assert!(!window.state.file_chooser.is_pending(), "{case}");
        stays_open(&mut window, &case);
        saves_again(&mut window, &case);
        let dir = folder.path().to_string_lossy().into_owned();
        assert_eq!(window.settings.remote_transfer.dir, dir, "{case}");
    }
}

/// 기다리는 동안 다른 단축키와 겹치는 키를 녹화하면 제거가 끝나도 확인이 남고, 답한 뒤에 누른 Save가 그 답을 저장한다.
#[test]
fn a_key_conflict_withdraws_the_waiting_save() {
    if rerun_alone(module_path!(), "a_key_conflict_withdraws_the_waiting_save") {
        return;
    }
    let _home = IsolatedHome::new();
    for (answer, accepts) in [
        (egui::Key::Enter, true),
        (egui::Key::N, false),
        (egui::Key::Escape, false),
    ] {
        let case = format!("{answer:?}");
        let (mut window, end_removal) = waiting_save(|window| {
            window.state.active_tab = SettingsTab::Keybindings;
            window.state.keybindings_sub_tab = KeybindingsSubTab::Tab;
            let draft = window.state.draft.as_mut().expect("draft");
            draft.keybindings.new_tab = vec!["f9".into()];
        });
        click_at(&mut window, "F9");
        assert!(window.state.is_recording(), "{case}");
        let combo = conflicting_binding(&window.settings).combo;
        window.state.captured_winit_combo = Some(KeyCapture::Combo(combo.clone()));
        window.pass(Vec::new());
        window.pass(Vec::new());
        assert!(window.state.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
        end_removal();
        stays_open(&mut window, &case);
        tap(&mut window, answer);
        stays_open(&mut window, &case);
        saves_again(&mut window, &case);
        let expected = if accepts { combo } else { "f9".into() };
        assert_eq!(window.settings.keybindings.new_tab, [expected], "{case}");
    }
}

/// 기다리는 동안 탭을 바꾸거나 Tab 키로 옮겨 가면 제거가 끝나도 창이 남는다.
#[test]
fn moving_around_withdraws_the_waiting_save() {
    if rerun_alone(module_path!(), "moving_around_withdraws_the_waiting_save") {
        return;
    }
    let _home = IsolatedHome::new();
    for by_key in [false, true] {
        let case = format!("by key {by_key}");
        let (mut window, end_removal) = waiting_save(|_| ());
        if by_key {
            tap(&mut window, egui::Key::Tab);
        } else {
            click_at(&mut window, t("settings.tab.terminal"));
            assert!(window.state.active_tab == SettingsTab::Terminal);
        }
        end_removal();
        stays_open(&mut window, &case);
        saves_again(&mut window, &case);
    }
}

/// 기다리는 동안 다시 누른 Save는 다시 기다린다.
#[test]
fn saving_again_waits_again() {
    if rerun_alone(module_path!(), "saving_again_waits_again") {
        return;
    }
    let _home = IsolatedHome::new();
    for types in [false, true] {
        let (mut window, end_removal) = waiting_save(|_| ());
        if types {
            type_text(&mut window, "a");
        }
        assert_eq!(window.click("button.save"), None);
        end_removal();
        assert_eq!(window.draw(Vec::new()).1, Some(true), "types {types}");
        assert_eq!(window.settings.appearance.theme, LATTE);
    }
}

/// 포인터 이동·스크롤·뗌과 창 포커스 변화는 기다림을 거두지 않는다.
#[test]
fn moving_the_pointer_or_the_window_focus_keeps_the_waiting_save() {
    if rerun_alone(
        module_path!(),
        "moving_the_pointer_or_the_window_focus_keeps_the_waiting_save",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let at = egui::pos2(500.0, 400.0);
    for event in [
        egui::Event::PointerMoved(at),
        egui::Event::PointerGone,
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -30.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        },
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
        key_event(egui::Key::A, false),
        egui::Event::WindowFocused(false),
        egui::Event::WindowFocused(true),
    ] {
        for with_the_end in [false, true] {
            let case = format!("{event:?}, with the end {with_the_end}");
            let (mut window, end_removal) = waiting_save(|_| ());
            let closed = if with_the_end {
                end_removal();
                window.draw(vec![event.clone()]).1
            } else {
                window.pass(vec![event.clone()]);
                end_removal();
                window.draw(Vec::new()).1
            };
            assert_eq!(closed, Some(true), "{case}");
            assert_eq!(window.settings.appearance.theme, LATTE, "{case}");
        }
    }
}

/// Save를 누른 입력과 그 키의 자동 반복은 기다림을 거두지 않는다. 누름과 뗌이 한 패스에 와도 같다.
#[test]
fn the_input_that_pressed_save_keeps_it_waiting() {
    if rerun_alone(
        module_path!(),
        "the_input_that_pressed_save_keeps_it_waiting",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for how in ["click", "click in one pass", "space", "enter"] {
        let (mut window, end_removal) = removing();
        let at = window.text_at(t("button.save"));
        match how {
            "click" => assert_eq!(window.click("button.save"), None),
            "click in one pass" => {
                window.pass(vec![egui::Event::PointerMoved(at)]);
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                window.pass(vec![button(true), button(false)]);
            }
            _ => {
                let out = window.pass(Vec::new());
                let save = crate::adapters::ui::popup::key_input::window_keys::focusable_at_text(
                    &window.ctx,
                    &out,
                    t("button.save"),
                    egui::Order::Background,
                );
                window.ctx.memory_mut(|m| m.request_focus(save));
                window.pass(Vec::new());
                let (key, text) = if how == "space" {
                    (egui::Key::Space, Some(egui::Event::Text(" ".into())))
                } else {
                    (egui::Key::Enter, None)
                };
                let press: Vec<_> = std::iter::once(key_event(key, true)).chain(text).collect();
                for _ in 0..3 {
                    window.pass(press.clone());
                }
                window.pass(vec![key_event(key, false)]);
            }
        }
        window.pass(Vec::new());
        end_removal();
        assert_eq!(window.draw(Vec::new()).1, Some(true), "{how}");
        assert_eq!(window.settings.appearance.theme, LATTE, "{how}");
    }
}

/// 제거가 끝난 패스에 온 입력은 기다림을 거두고 평소대로 처리된다.
#[test]
fn input_in_the_pass_that_ends_the_removal_comes_first() {
    if rerun_alone(
        module_path!(),
        "input_in_the_pass_that_ends_the_removal_comes_first",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    for event in [
        key_event(egui::Key::Tab, true),
        egui::Event::Text("a".into()),
        egui::Event::Paste("a".into()),
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "ㅎ".into(),
            active_range_chars: None,
        }),
        egui::Event::Ime(egui::ImeEvent::Commit("한".into())),
    ] {
        let case = format!("{event:?}");
        let (mut window, end_removal) = waiting_save(|_| ());
        end_removal();
        assert_eq!(window.draw(vec![event]).1, None, "{case}");
        stays_open(&mut window, &case);
        saves_again(&mut window, &case);
    }
    let (mut window, end_removal) = waiting_save(show_scrollback);
    let at = window.text_at(t("settings.tab.misc"));
    end_removal();
    let release = window.press(at);
    window.pass(vec![release]);
    assert!(window.state.active_tab == SettingsTab::Misc);
    stays_open(&mut window, "press");
    saves_again(&mut window, "press");
}

/// egui가 패스를 다시 돌리는 프레임에 제거가 끝나도 기다리던 Save가 저장하고 닫는다.
#[test]
fn a_waiting_save_closes_in_a_redrawn_frame() {
    if rerun_alone(module_path!(), "a_waiting_save_closes_in_a_redrawn_frame") {
        return;
    }
    let _home = IsolatedHome::new();
    let (mut window, end_removal) = waiting_save(|_| ());
    end_removal();
    window.two_passes = true;
    assert_eq!(window.draw(Vec::new()).1, Some(true));
    assert_eq!(window.settings.appearance.theme, LATTE);
}
