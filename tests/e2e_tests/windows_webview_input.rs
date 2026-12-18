//! Physical input to an isolated WebView2 window on the interactive Windows desktop.
use super::common::TastyInstance;
use super::windows_window::{activate, aim_at, foreground};
use enigo::{Button, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use serde_json::json;
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetWindowThreadProcessId};

#[test]
#[ignore = "requires an interactive Windows desktop and the HTML plugin"]
fn webview_click_and_busy_paste_deliver_one_paste_to_the_page() {
    run_probe(Probe::Paste);
}

#[test]
#[ignore = "requires an interactive Windows desktop with two installed input languages and the HTML plugin"]
fn webview_keeps_the_field_after_a_native_input_language_switch() {
    run_probe(Probe::SwitchLayout);
}

#[test]
#[ignore = "requires an interactive Windows desktop with the Korean IME and the HTML plugin"]
fn webview_commits_a_korean_composition_once() {
    run_probe(Probe::Hangul);
}

#[test]
#[ignore = "requires an interactive Windows desktop with the US International keyboard and the HTML plugin"]
fn webview_combines_a_dead_acute_with_e() {
    run_probe(Probe::DeadKey);
}

#[test]
#[ignore = "requires a private Windows desktop and the HTML plugin"]
fn page_releases_a_key_after_switching_windows() {
    run_probe(Probe::Lost);
}
enum Probe {
    Lost,
    DeadKey,
    Paste,
    SwitchLayout,
    Hangul,
}

fn run_probe(probe: Probe) {
    let app = TastyInstance::spawn();
    let settings = app.call(
        "debug.settings.apply",
        json!({"settings":{
            "plugin_settings":{"com.tasty.html":{"sandbox_scripts":false}}
        }}),
    );
    assert_eq!(settings["applied"], true);
    let page = app.tasty_home().join_local("paste-probe.html");
    // Consume the paste without reading or changing the desktop clipboard.
    std::fs::write(
        &page,
        r#"<!doctype html><meta charset="utf-8"><style>
      html,body,input{margin:0;width:100%;height:100%;border:0;background:gray}
    </style><input id="field"><script>
      let count=0;
      const input=document.querySelector('input');
      input.style.background='olive';
      input.onfocus=()=>input.style.background='blue';
      let down=false,ups=0,lost=false;
      window.addEventListener('blur',()=>{lost=true});
      window.addEventListener('keydown',e=>{
        if(e.code==='KeyA'){down=true;e.preventDefault();input.style.background='purple'}
        if(e.code==='KeyB')input.style.background=down?(lost?'red':'yellow'):(ups===1?'lime':'orange');
      });
      window.addEventListener('keyup',e=>{if(e.code==='KeyA'){down=false;ups++}});
      input.onkeyup=e=>{
        if(e.key==='Home' && input.selectionStart===0) input.style.background='yellow';
        if(e.key==='End' && input.selectionStart===1) input.style.background='aqua';
      };
      input.oncompositionstart=()=>input.style.background='purple';
      input.oninput=event=>{
        if(event.isComposing) return;
        if(input.value==='r') input.style.background='red';
        if(input.value==='가 ' || input.value==='é') input.style.background='green';
        if(input.value==='rk ') input.style.background='red';
        if(input.value==='ㄱ' || input.value==='가') input.style.background='purple';
        if(input.value==='p') input.style.background='teal';
        if(input.value==='pb') {
          input.style.background='silver';
          const until=performance.now()+150;
          while(performance.now()<until) {}
        }
        if(input.value==='pbz') input.style.background=count===1?'lime':count?'red':'orange';
      };
      input.onpaste=event=>{event.preventDefault();count++;
        if(input.value==='pbz') input.style.background=count===1?'lime':'red';};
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
    activate(hwnd, app.pid());
    let rect = app.call("debug.surface_rect", json!({"surface_id":sid}));
    let center = |offset: &str, size: &str| {
        let r = &rect["rect"];
        (r[offset].as_f64().unwrap() + r[size].as_f64().unwrap() * 0.5).round() as i32
    };
    let mut point = POINT {
        x: center("x", "width"),
        y: center("y", "height"),
    };
    // SAFETY: point is writable and hwnd is the verified test window.
    assert!(unsafe { ClientToScreen(hwnd, &mut point) }.as_bool());
    let wait_color = |wanted: &[u32]| {
        let mut last = 0;
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(12),
                Duration::from_millis(50),
                |_| {
                    let active = foreground();
                    if wanted != [0x008080] && active != hwnd {
                        use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
                        let mut class = [0u16; 128];
                        // SAFETY: Windows supplied the handle and the slice bounds the write.
                        let n = unsafe { GetClassNameW(active, &mut class) };
                        panic!(
                            "lost foreground to {} while waiting for {wanted:x?}",
                            String::from_utf16_lossy(&class[..n as usize])
                        );
                    }
                    // SAFETY: None requests a screen DC on this thread.
                    let dc = unsafe { GetDC(None) };
                    // SAFETY: dc is the screen DC acquired above.
                    last = unsafe { GetPixel(dc, point.x + 8, point.y + 8) }.0;
                    // SAFETY: release the same DC and window on the acquiring thread.
                    unsafe { ReleaseDC(None, dc) };
                    wanted.contains(&last)
                }
            ),
            "expected {wanted:x?}, saw {last:06x} at ({}, {})",
            point.x,
            point.y
        );
        last
    };
    let expect_color = |value| {
        wait_color(&[value]);
    };
    expect_color(0x008080); // COLORREF uses 0x00bbggrr.
    let mut keys = Enigo::new(&Settings::default()).unwrap();
    // Start on the terminal so the page click has to move both focus owners.
    let terminal = app.first_surface_id();
    let cell = app.call("debug.surface_rect", json!({"surface_id":terminal}));
    let rect = &cell["rect"];
    let mut origin = POINT {
        x: (rect["x"].as_f64().unwrap() + rect["width"].as_f64().unwrap() * 0.5) as i32,
        y: (rect["y"].as_f64().unwrap() + rect["height"].as_f64().unwrap() * 0.5) as i32,
    };
    // SAFETY: origin is writable and hwnd identifies the isolated test window.
    assert!(unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool());
    let expect_focus = |id: u64| {
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(5),
                Duration::from_millis(50),
                |_| app.call("debug.focused_surface", json!({}))["surface_id"] == json!(id)
            ),
            "logical focus did not move to {id}"
        );
    };
    aim_at(hwnd, origin);
    keys.button(Button::Left, Direction::Click).unwrap();
    expect_focus(terminal);
    aim_at(hwnd, point);
    keys.button(Button::Left, Direction::Click).unwrap();
    expect_color(0xff0000);
    expect_focus(sid);
    if matches!(probe, Probe::Lost) {
        let second = TastyInstance::spawn();
        if super::debug_host_popup(&second, "info_modal")["open"] == true {
            second.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
        }
        let mut list = serde_json::Value::Null;
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(8),
                Duration::from_millis(80),
                |_| {
                    list = second.call("window.list", json!({}));
                    list[0]["id"].as_u64().is_some()
                }
            ),
            "{list}"
        );
        let other = HWND(list[0]["id"].as_u64().unwrap() as usize as _);
        use windows::Win32::UI::WindowsAndMessaging::{SW_MINIMIZE, SW_RESTORE, ShowWindow};
        let switch = |from, to, pid| {
            // SAFETY: both windows belong to these two private test instances.
            let _minimized = unsafe { ShowWindow(from, SW_MINIMIZE) };
            // SAFETY: restore the other test window only.
            let _restored = unsafe { ShowWindow(to, SW_RESTORE) };
            activate(to, pid);
            assert!(tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(3),
                Duration::from_millis(30),
                |_| foreground() == to
            ));
        };
        switch(other, hwnd, app.pid());
        tasty_utils::time::sleep(Duration::from_millis(550));
        aim_at(hwnd, point);
        keys.button(Button::Left, Direction::Click).unwrap();
        expect_focus(sid);
        keys.raw(0x1e, Direction::Press).unwrap();
        expect_color(0x800080);
        switch(hwnd, other, second.pid());
        keys.raw(0x1e, Direction::Release).unwrap();
        switch(other, hwnd, app.pid());
        tasty_utils::time::sleep(Duration::from_millis(550));
        aim_at(hwnd, point);
        keys.button(Button::Left, Direction::Click).unwrap();
        expect_focus(sid);
        keys.raw(0x30, Direction::Click).unwrap();
        expect_color(0x00ff00);
        return;
    }
    if matches!(probe, Probe::DeadKey) {
        let layout = LayoutChange::for_window(hwnd, Some(0x0409));
        keys.raw(0x28, Direction::Click).unwrap(); // acute on US International
        keys.raw(0x12, Direction::Click).unwrap(); // E
        expect_color(0x008000);
        assert!(layout.select(layout.original));
        return;
    }
    if matches!(probe, Probe::Hangul) {
        let layout = LayoutChange::for_window(hwnd, Some(0x0412));
        let ime = KoreanInput::open(hwnd);
        keys.raw(0x13, Direction::Click).unwrap(); // R, ㄱ
        keys.raw(0x25, Direction::Click).unwrap(); // K, ㅏ
        keys.key(Key::Space, Direction::Click).unwrap();
        expect_color(0x008000);
        drop(ime);
        assert!(layout.select(layout.original));
        return;
    }
    keys.key(Key::Unicode('p'), Direction::Click).unwrap();
    expect_color(0x808000);
    if matches!(probe, Probe::SwitchLayout) {
        keys.key(Key::Home, Direction::Click).unwrap();
        expect_color(0x00ffff);
        let layout = LayoutChange::for_window(hwnd, None);
        // End is a navigation key in both layouts. After switching back, b must append to p.
        assert_eq!(foreground(), hwnd);
        keys.key(Key::End, Direction::Click).unwrap();
        expect_color(0xffff00);
        assert!(
            layout.select(layout.original),
            "the original input language must be restored"
        );
        drop(layout);
        assert_eq!(foreground(), hwnd);
        keys.key(Key::Unicode('b'), Direction::Click).unwrap();
        expect_color(0xc0c0c0);
        aim_at(hwnd, origin);
        keys.button(Button::Left, Direction::Click).unwrap();
        expect_focus(terminal);
        return;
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
    fn for_window(window: HWND, language: Option<u16>) -> Self {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyboardLayout, GetKeyboardLayoutList, HKL,
        };
        // SAFETY: focused_child checked the HWND and the optional PID output is null.
        let thread = unsafe { GetWindowThreadProcessId(focused_child(window), None) };
        // SAFETY: thread identifies the focused window's GUI thread.
        let original = unsafe { GetKeyboardLayout(thread) };
        // SAFETY: a null buffer queries the number of layouts without writing memory.
        let count = unsafe { GetKeyboardLayoutList(None) };
        assert!(count > 0, "an installed input language is required");
        let mut layouts = vec![HKL::default(); count as usize];
        // SAFETY: the mutable slice bounds the number of handles Windows may write.
        let filled = unsafe { GetKeyboardLayoutList(Some(&mut layouts)) };
        let next = layouts[..filled as usize]
            .iter()
            .copied()
            .find(|layout| {
                let lang = layout.0 as usize as u16;
                language.map_or(lang != original.0 as usize as u16, |id| lang == id)
            })
            .expect("required native input language");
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
        // SAFETY: self.thread identifies the input thread of the isolated window.
        let active = || unsafe { GetKeyboardLayout(self.thread) };
        // SAFETY: a null buffer queries the number of layouts without writing memory.
        let count = unsafe { GetKeyboardLayoutList(None) };
        let Ok(mut keys) = Enigo::new(&Settings::default()) else {
            return false;
        };
        for _ in 0..count {
            let before = active();
            if before == layout {
                return true;
            }
            if foreground() != self.window {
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

fn focused_child(window: HWND) -> HWND {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: info is a correctly sized writable buffer for the foreground GUI thread.
    unsafe { GetGUIThreadInfo(0, &mut info) }.unwrap();
    // SAFETY: the GUI thread info supplied the focused HWND.
    assert_eq!(unsafe { GetAncestor(info.hwndFocus, GA_ROOT) }, window);
    info.hwndFocus
}

struct KoreanInput {
    window: HWND,
    previous: usize,
    open: usize,
}

impl KoreanInput {
    fn open(host: HWND) -> Self {
        use windows::Win32::UI::Input::Ime::{
            IMC_SETCONVERSIONMODE, IMC_SETOPENSTATUS, IME_CMODE_NATIVE, ImmGetDefaultIMEWnd,
        };
        // SAFETY: focused_child verified the window belongs to the isolated app.
        let window = unsafe { ImmGetDefaultIMEWnd(focused_child(host)) };
        assert!(!window.is_invalid());
        // WM_IME_CONTROL queries are IMC_GETCONVERSIONMODE (1) and IMC_GETOPENSTATUS (5).
        let saved = Self {
            window,
            previous: Self::control(window, 1, 0).expect("IME conversion mode"),
            open: Self::control(window, 5, 0).expect("IME open status"),
        };
        Self::control(window, IMC_SETOPENSTATUS, 1).expect("open IME");
        Self::control(
            window,
            IMC_SETCONVERSIONMODE,
            saved.previous | IME_CMODE_NATIVE.0 as usize,
        )
        .expect("set Korean conversion mode");
        assert_ne!(
            Self::control(window, 1, 0).expect("read Korean conversion mode")
                & IME_CMODE_NATIVE.0 as usize,
            0,
            "the focused WebView IME must be in Korean input mode"
        );
        saved
    }

    fn control(window: HWND, command: u32, value: usize) -> Option<usize> {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_IME_CONTROL,
        };
        let mut result = 0;
        // SAFETY: the message carries integer IME controls and a writable result for the duration of this call.
        let reply = unsafe {
            SendMessageTimeoutW(
                window,
                WM_IME_CONTROL,
                WPARAM(command as usize),
                LPARAM(value as isize),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            )
        };
        (reply.0 != 0).then_some(result)
    }
}

impl Drop for KoreanInput {
    fn drop(&mut self) {
        use windows::Win32::UI::Input::Ime::{IMC_SETCONVERSIONMODE, IMC_SETOPENSTATUS};
        let mode = Self::control(self.window, IMC_SETCONVERSIONMODE, self.previous);
        let open = Self::control(self.window, IMC_SETOPENSTATUS, self.open);
        if mode.is_none() || open.is_none() {
            tracing::warn!("the isolated window did not acknowledge its restored IME mode");
        }
    }
}
