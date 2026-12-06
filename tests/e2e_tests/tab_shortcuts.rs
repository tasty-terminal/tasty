//! Two native shortcuts in one burst must close the tab selected by the first one.
use super::{common, popup_workspace::PopupWorkspace};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires an interactive desktop with native input injection"]
fn shortcut_after_tab_switch_acts_on_the_new_tab() {
    let mut scenario = PopupWorkspace::new("tab-shortcut-order");
    let app = common::shared();
    let pane = app.first_pane_id_in_workspace(scenario.workspace.id);
    let tabs = || {
        app.call("tab.list", json!({"pane_id":pane}))["tabs"]
            .as_array()
            .unwrap()
            .clone()
    };
    let original = tabs()[0]["id"].as_u64().unwrap();
    let next = app.call("tab.create", json!({"pane_id":pane,"type":"terminal"}));
    app.wait_for_shell(next["surface_id"].as_u64().unwrap());
    app.call("debug.switch_tab", json!({"index":0}));
    let mut old = serde_json::Map::new();
    for action in ["next_tab", "close_active"] {
        let reply = app.call("settings.get_keybinding", json!({"action":action}));
        old.insert(action.into(), reply["bindings"].clone());
    }
    scenario.restore(
        "debug.settings.apply",
        json!({"settings":{"keybindings":old}}),
    );
    app.call(
        "debug.settings.apply",
        json!({"settings":{"keybindings":{"next_tab":["f6"],"close_active":["f7"]}}}),
    );
    if super::debug_host_popup(app, "info_modal")["open"] == true {
        app.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
    }
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(3),
            Duration::from_millis(25),
            |_| {
                tabs().first().is_some_and(|tab| tab["active"] == true)
                    && !app.call("ui.state", json!({}))["gate_host_popup_focused"]
                        .as_bool()
                        .unwrap()
            }
        ),
        "initial tab must own keyboard focus"
    );
    let window = app.call("window.list", json!({}))[0]["id"]
        .as_u64()
        .unwrap();
    switch_and_close(app, window);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(5),
            Duration::from_millis(30),
            |_| {
                let rows = tabs();
                rows.len() == 1 && rows[0]["id"] == original
            }
        ),
        "the original tab {original} must survive: {:?}",
        tabs()
    );
}

#[cfg(target_os = "linux")]
fn switch_and_close(_: &common::TastyInstance, window: u64) {
    let display = super::x11_harness_display().expect("private X11 display");
    assert!(
        std::process::Command::new("xdotool")
            .env("DISPLAY", display)
            .args([
                "windowfocus",
                "--sync",
                &window.to_string(),
                "key",
                "--delay",
                "0",
                "F6",
                "F7"
            ])
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(target_os = "macos")]
fn switch_and_close(app: &common::TastyInstance, _: u64) {
    let input = super::macos_webview_input::Input::for_app(app);
    input.keys("delay 0\nkey 97 click\nkey 98 click");
}

#[cfg(windows)]
fn switch_and_close(app: &common::TastyInstance, window: u64) {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };
    let window = HWND(window as usize as _);
    let mut pid = 0;
    // SAFETY: the handles are supplied by the test instance and Windows. pid is a writable local.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        assert_eq!(pid, app.pid());
        let _activated = SetForegroundWindow(window);
        assert_eq!(GetForegroundWindow(), window);
    }
    let mut input = Enigo::new(&Settings::default()).unwrap();
    input.key(Key::F6, Direction::Click).unwrap();
    input.key(Key::F7, Direction::Click).unwrap();
}
