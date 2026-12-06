//! Select Rename from the OS menu above a live HTML WebView, then edit in the host popup.
use super::{common::TastyInstance, debug_host_popup};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires the interactive native desktop and packaged HTML plugin"]
fn native_tab_menu_over_a_webview_opens_the_rename_editor() {
    let app = TastyInstance::spawn();
    let page = app.tasty_home().join("menu.html");
    std::fs::write(&page, "<!doctype html><input autofocus>").unwrap();
    let reply = app.call(
        "split",
        json!({"level":"pane","direction":"vertical",
        "target_surface":app.first_surface_id().to_string(),"type":"html",
        "url":url::Url::from_file_path(page).unwrap().as_str()}),
    );
    let sid = reply["new_surface_id"].as_u64().unwrap();
    let dimensions = app.call("debug.surface_rect", json!({"surface_id":sid}));
    let rect = &dimensions["rect"];
    let scale = dimensions["scale_factor"].as_f64().unwrap();
    let tab_x = (rect["x"].as_f64().unwrap() + 25.0 * scale).round() as i32;
    let tab_y = (rect["y"].as_f64().unwrap() - 12.0 * scale).round() as i32;
    let window = app.call("window.list", json!({}))[0]["id"]
        .as_u64()
        .unwrap();
    if debug_host_popup(&app, "info_modal")["open"] == true {
        app.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
    }
    select_rename(&app, window, tab_x, tab_y, scale);
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(6),
            Duration::from_millis(50),
            |_| debug_host_popup(&app, "rename")["rect"]["w"]
                .as_f64()
                .is_some_and(|w| w > 0.0)
        ),
        "the first item in the real tab menu must open Rename"
    );
    edit_name(&app, window);
    let pane = reply["new_pane_id"].as_u64().unwrap();
    assert!(
        tasty_utils::test_wait::holds_by_every(
            Instant::now() + Duration::from_secs(6),
            Duration::from_millis(50),
            |_| app.call("tree", json!({}))[0]["panes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == pane)
                .unwrap()["tabs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tab| tab["name"] == "m")
        ),
        "the editor must receive select-all, m and Return after the native menu closes"
    );
}

#[cfg(target_os = "linux")]
fn select_rename(_: &TastyInstance, window: u64, x: i32, y: i32, _: f64) {
    assert!(
        std::process::Command::new("xdotool")
            .env("DISPLAY", super::x11_harness_display().unwrap())
            .args([
                "windowfocus",
                "--sync",
                &window.to_string(),
                "mousemove",
                "--window",
                &window.to_string(),
                &x.to_string(),
                &y.to_string(),
                "click",
                "3",
                "sleep",
                "0.35",
                "key",
                "Down",
                "Return"
            ])
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(target_os = "macos")]
fn select_rename(app: &TastyInstance, _: u64, x: i32, y: i32, scale: f64) {
    let input = super::macos_webview_input::Input::for_app(app);
    let windows = app.call("debug.window.list", json!({}));
    let pos = &windows["windows"][0]["inner_position"];
    let x = ((pos["x"].as_f64().unwrap() + f64::from(x)) / scale).round() as i32;
    let y = ((pos["y"].as_f64().unwrap() + f64::from(y)) / scale).round() as i32;
    input.keys(&format!(
        "click {x} {y} right 1\nsleep 350\nkey 125 click\nkey 36 click"
    ));
}

#[cfg(windows)]
fn select_rename(app: &TastyInstance, window: u64, x: i32, y: i32, _: f64) {
    use enigo::{Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GUI_POPUPMENUMODE, GUITHREADINFO, GetAncestor, GetForegroundWindow,
        GetGUIThreadInfo, GetWindowThreadProcessId, SetCursorPos, SetForegroundWindow,
        WindowFromPoint,
    };
    let window = HWND(window as usize as _);
    let mut point = POINT { x, y };
    let mut pid = 0;
    // SAFETY: the HWND and client coordinates are from the isolated app. Verify the hit before clicking.
    let thread = unsafe {
        let _old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let thread = GetWindowThreadProcessId(window, Some(&mut pid));
        assert_eq!(pid, app.pid());
        let _active = SetForegroundWindow(window);
        assert!(ClientToScreen(window, &mut point).as_bool());
        assert_eq!(GetAncestor(WindowFromPoint(point), GA_ROOT), window);
        SetCursorPos(point.x, point.y).unwrap();
        thread
    };
    let mut input = Enigo::new(&Settings::default()).unwrap();
    input.button(Button::Right, Direction::Click).unwrap();
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(4),
        Duration::from_millis(35),
        |_| {
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                GetGUIThreadInfo(thread, &mut info).is_ok()
                    && info.flags.contains(GUI_POPUPMENUMODE)
            }
        }
    ));
    assert_eq!(unsafe { GetForegroundWindow() }, window);
    input.key(Key::DownArrow, Direction::Click).unwrap();
    input.key(Key::Return, Direction::Click).unwrap();
}

#[cfg(target_os = "linux")]
fn edit_name(_: &TastyInstance, _: u64) {
    assert!(
        std::process::Command::new("xdotool")
            .env("DISPLAY", super::x11_harness_display().unwrap())
            .args(["key", "--clearmodifiers", "ctrl+a", "m", "Return"])
            .status()
            .unwrap()
            .success()
    );
}

#[cfg(target_os = "macos")]
fn edit_name(app: &TastyInstance, _: u64) {
    super::macos_webview_input::Input::for_app(app)
        .keys("key 55 press\nkey 0 click\nkey 55 release\nkey 46 click\nkey 36 click");
}

#[cfg(windows)]
fn edit_name(_: &TastyInstance, window: u64) {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let window = windows::Win32::Foundation::HWND(window as usize as _);
    assert_eq!(
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() },
        window
    );
    let mut input = Enigo::new(&Settings::default()).unwrap();
    input.key(Key::Control, Direction::Press).unwrap();
    input.key(Key::Unicode('a'), Direction::Click).unwrap();
    input.key(Key::Control, Direction::Release).unwrap();
    input.key(Key::Unicode('m'), Direction::Click).unwrap();
    input.key(Key::Return, Direction::Click).unwrap();
}
