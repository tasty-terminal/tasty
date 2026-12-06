//! Physical input to an isolated WebView2 window on the interactive Windows desktop.
use super::common::TastyInstance;
use enigo::{Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use serde_json::json;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, SetCursorPos,
    SetForegroundWindow, WindowFromPoint,
};

#[test]
#[ignore = "requires an interactive Windows desktop and the HTML plugin"]
fn webview_click_and_busy_paste_deliver_one_paste_to_the_page() {
    paste_probe(false);
}

#[test]
#[ignore = "requires an interactive Windows desktop with two installed input languages and the HTML plugin"]
fn webview_keeps_the_field_after_a_native_input_language_switch() {
    paste_probe(true);
}

fn paste_probe(change_language: bool) {
    let app = TastyInstance::spawn();
    let settings = app.call(
        "debug.settings.apply",
        json!({"settings":{
            "plugin_settings":{"com.tasty.html":{"sandbox_scripts":false}}
        }}),
    );
    assert_eq!(settings["applied"], true);
    let page = app.tasty_home().join("paste-probe.html");
    // Consume the paste without reading or changing the desktop clipboard.
    std::fs::write(
        &page,
        r#"<!doctype html><style>
      html,body,input{margin:0;width:100%;height:100%;border:0;background:gray}
    </style><input id="field"><script>
      let count=0;
      const input=document.querySelector('input');
      input.style.background='olive';
      input.onfocus=()=>input.style.background='blue';
      input.oninput=()=>{
        if(input.value==='p') input.style.background='teal';
        if(input.value==='pb') {
          const until=performance.now()+150;
          while(performance.now()<until) {}
        }
        if(input.value==='pbz') input.style.background=count===1?'lime':'red';
      };
      input.onpaste=event=>{event.preventDefault();count++;};
    </script>"#,
    )
    .unwrap();
    let reply = app.call(
        "split",
        json!({"level":"pane","direction":"vertical",
        "target_surface":app.first_surface_id().to_string(),"type":"html",
        "url":url::Url::from_file_path(page).unwrap().as_str()}),
    );
    let sid = reply["new_surface_id"].as_u64().unwrap();
    if super::debug_host_popup(&app, "info_modal")["open"] == true {
        app.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
    }
    // The host reports physical pixels. Its monitor may have a different scale from the test runner.
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    // SAFETY: this libtest worker owns the input probe for the rest of its thread lifetime.
    let _previous_dpi =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let hwnd = HWND(
        app.call("window.list", json!({}))[0]["id"]
            .as_u64()
            .unwrap() as usize as _,
    );
    let mut pid = 0;
    // SAFETY: the IPC window belongs to the test process. ClientToScreen writes a local point.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        assert_eq!(pid, app.pid());
        let _activated = SetForegroundWindow(hwnd);
    }
    let rect = app.call("debug.surface_rect", json!({"surface_id":sid}));
    let center = |offset: &str, size: &str| {
        let r = &rect["rect"];
        (r[offset].as_f64().unwrap() + r[size].as_f64().unwrap() * 0.5).round() as i32
    };
    let mut point = POINT {
        x: center("x", "width"),
        y: center("y", "height"),
    };
    assert!(unsafe { ClientToScreen(hwnd, &mut point) }.as_bool());
    let expect_color = |wanted: u32| {
        let mut last = 0;
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(12),
                Duration::from_millis(50),
                |_| {
                    // SAFETY: GetDC(None) acquires the screen DC; each acquisition is released on this thread.
                    unsafe {
                        let foreground = GetForegroundWindow();
                        if wanted != 0x008080 && foreground != hwnd {
                            use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
                            let mut class = [0u16; 128];
                            let n = GetClassNameW(foreground, &mut class);
                            panic!(
                                "lost foreground to {} while waiting for {wanted:06x}",
                                String::from_utf16_lossy(&class[..n as usize])
                            );
                        }
                        let dc = GetDC(None);
                        last = GetPixel(dc, point.x + 8, point.y + 8).0;
                        ReleaseDC(None, dc);
                    }
                    last == wanted
                }
            ),
            "expected {wanted:06x}, saw {last:06x} at ({}, {})",
            point.x,
            point.y
        );
    };
    expect_color(0x008080); // COLORREF uses 0x00bbggrr.
    let mut keys = Enigo::new(&Settings::default()).unwrap();
    // SAFETY: the point lies inside our foreground WebView; use the screen coordinates sampled by GDI.
    unsafe {
        assert_eq!(GetAncestor(WindowFromPoint(point), GA_ROOT), hwnd);
        SetCursorPos(point.x, point.y).unwrap();
    }
    keys.button(Button::Left, Direction::Click).unwrap();
    expect_color(0xff0000);
    keys.key(Key::Unicode('p'), Direction::Click).unwrap();
    expect_color(0x808000);
    if change_language {
        keys.key(Key::Home, Direction::Click).unwrap();
        let layout = LayoutChange::for_window(hwnd);
        // End is a navigation key in both layouts. After switching back, b must append to p.
        assert_eq!(unsafe { GetForegroundWindow() }, hwnd);
        keys.key(Key::End, Direction::Click).unwrap();
        assert!(
            layout.select(layout.original),
            "the original input language must be restored"
        );
        drop(layout);
        assert_eq!(unsafe { GetForegroundWindow() }, hwnd);
    }
    keys.key(Key::Unicode('b'), Direction::Click).unwrap();
    keys.key(Key::Control, Direction::Press).unwrap();
    keys.key(Key::Unicode('v'), Direction::Click).unwrap();
    keys.key(Key::Control, Direction::Release).unwrap();
    keys.key(Key::Unicode('z'), Direction::Click).unwrap();
    expect_color(0x00ff00);
}

/// Change the test window's input language and restore it before the isolated app exits.
struct LayoutChange {
    window: HWND,
    thread: u32,
    original: windows::Win32::UI::Input::KeyboardAndMouse::HKL,
}

impl LayoutChange {
    fn for_window(window: HWND) -> Self {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyboardLayout, GetKeyboardLayoutList, HKL,
        };
        let thread = unsafe { GetWindowThreadProcessId(window, None) };
        let original = unsafe { GetKeyboardLayout(thread) };
        let count = unsafe { GetKeyboardLayoutList(None) };
        assert!(count >= 2, "two installed input languages required");
        let mut layouts = vec![HKL::default(); count as usize];
        let filled = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) };
        let next = layouts[..filled as usize]
            .iter()
            .copied()
            .find(|layout| layout.0 as usize as u16 != original.0 as usize as u16)
            .expect("two different native languages");
        let change = Self {
            window,
            thread,
            original,
        };
        assert!(
            change.select(next),
            "the window did not adopt the second layout"
        );
        change
    }

    fn select(&self, layout: windows::Win32::UI::Input::KeyboardAndMouse::HKL) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyboardLayout, GetKeyboardLayoutList,
        };
        let active = || unsafe { GetKeyboardLayout(self.thread) };
        let count = unsafe { GetKeyboardLayoutList(None) };
        let Ok(mut keys) = Enigo::new(&Settings::default()) else {
            return false;
        };
        for _ in 0..count {
            let before = active();
            if before == layout {
                return true;
            }
            if unsafe { GetForegroundWindow() } != self.window {
                return false;
            }
            if keys.key(Key::Meta, Direction::Press).is_err() {
                return false;
            }
            let space = keys.key(Key::Space, Direction::Click);
            let release = keys.key(Key::Meta, Direction::Release);
            if space.is_err() || release.is_err() {
                return false;
            }
            if !tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(3),
                Duration::from_millis(50),
                |_| active() != before,
            ) {
                return false;
            }
        }
        active() == layout
    }
}

impl Drop for LayoutChange {
    fn drop(&mut self) {
        if !self.select(self.original) {
            tracing::warn!("could not restore the test window's input language");
        }
    }
}
