//! Real X11 input and WebKitGTK rendering in an isolated test app.
use super::{common::TastyInstance, debug_host_popup, x11_capture_webview, x11_harness_display};
use serde_json::json;
use std::process::Command;
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

struct Page {
    app: TastyInstance,
    display: String,
    window: u64,
}

impl Page {
    fn open(name: &str, html: &str, scripts: bool) -> Self {
        let display = x11_harness_display().expect("private X11 display");
        let app = TastyInstance::spawn();
        let ws = app.create_workspace(name);
        app.call("debug.switch_workspace", json!({"index":ws.index}));
        app.wait_for_shell(ws.surface_id);
        if scripts {
            let applied = app.call(
                "debug.settings.apply",
                json!({"settings":{
                    "keybindings":{"toggle_command_palette":["ctrl+shift+p"]},
                    "plugin_settings":{"com.tasty.html":{"sandbox_scripts":false}}
                }}),
            );
            assert_eq!(applied["applied"], true);
        }
        let file = app.tasty_home().join_local("input.html");
        std::fs::write(&file, html).unwrap();
        app.call(
            "split",
            json!({"level":"pane","direction":"vertical",
            "target_surface":ws.surface_id.to_string(),"type":"html",
            "url":url::Url::from_file_path(file).unwrap().as_str()}),
        );
        let window = app.call("window.list", json!({}))[0]["id"]
            .as_u64()
            .unwrap();
        Self {
            app,
            display,
            window,
        }
    }

    fn xdo(&self, args: &[&str]) {
        assert!(
            Command::new("xdotool")
                .env("DISPLAY", &self.display)
                .args(args)
                .status()
                .unwrap()
                .success(),
            "{args:?}"
        );
    }

    fn wait_color(&self, colors: &[u32]) -> (u32, i32, i32) {
        let mut last = None;
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(10),
                Duration::from_millis(60),
                |_| {
                    if let Some(view) = x11_capture_webview(&self.display, self.window).unwrap() {
                        let (_, _, w, h) = view.child;
                        last = Some((
                            view.child_at(w / 2, h / 2),
                            view.child_root.0 + w / 2,
                            view.child_root.1 + h / 2,
                        ));
                    }
                    last.is_some_and(|(color, _, _)| colors.contains(&color))
                }
            ),
            "expected {colors:x?}; last page sample {last:x?}"
        );
        last.unwrap()
    }

    fn focus_field(&self) {
        let (_, x, y) = self.wait_color(&[0x808000, 0x000080]);
        if debug_host_popup(&self.app, "info_modal")["open"] == true {
            self.app
                .call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
            self.wait_popup("info_modal", false);
        }
        self.xdo(&["windowfocus", "--sync", &self.window.to_string()]);
        super::x11_pointer(
            &self.display,
            &[
                super::Pointer::Move(x, y),
                super::Pointer::Press,
                super::Pointer::Release,
            ],
        )
        .unwrap();
    }

    fn wait_popup(&self, id: &str, open: bool) {
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(8),
                Duration::from_millis(60),
                |_| debug_host_popup(&self.app, id)["open"] == open
            ),
            "{id} open={open}"
        );
    }
}

#[test]
#[ignore = "requires private X11, IBus Hangul and the packaged HTML plugin"]
fn webview_composition_survives_a_popup_focus_round_trip() {
    let engine = Command::new("ibus").arg("engine").output().unwrap();
    assert_eq!(String::from_utf8(engine.stdout).unwrap().trim(), "hangul");
    let page = Page::open(
        "webview-hangul",
        r#"<!doctype html><meta charset="utf-8"><style>
        input{position:fixed;inset:0;width:100%;height:100%;background:olive}
        input:focus{background:navy}
        input.latin{background:red}
        input:valid{background:teal}
        input.ended:not(.composing):invalid{background:orange}
        input.composing{background:purple}
    </style><input autofocus required pattern="1|가 "><script>
       const field=document.querySelector('input');
       field.oninput=()=>field.classList.toggle('latin',field.value==='r');
       field.addEventListener('compositionstart',()=>field.classList.add('composing'));
       field.addEventListener('compositionend',()=>{field.classList.remove('composing');field.classList.add('ended')});
    </script>"#,
        true,
    );
    page.focus_field();
    page.xdo(&["key", "1"]);
    page.wait_color(&[0x008080]);
    page.xdo(&["key", "BackSpace"]);
    assert!(
        Command::new("ibus")
            .args(["engine", "hangul"])
            .status()
            .unwrap()
            .success()
    );
    page.xdo(&["key", "r"]);
    if page.wait_color(&[0x800080, 0xff0000]).0 == 0xff0000 {
        // The active GTK input context started in Latin mode.
        page.xdo(&["key", "BackSpace", "Hangul", "r"]);
        page.wait_color(&[0x800080]);
    }
    page.xdo(&["key", "ctrl+shift+p"]);
    page.wait_popup("command_palette", true);
    // Escape is ibus-hangul's default switch to Latin mode. Close the palette
    // through the host so the user's selected input mode stays in effect.
    page.app.call(
        "debug.host_popup.close",
        json!({"popup_id":"command_palette"}),
    );
    page.wait_popup("command_palette", false);
    page.wait_color(&[0xffa500]);
    page.xdo(&["key", "ctrl+a", "BackSpace", "r", "k", "space"]);
    page.wait_color(&[0x008080]);
}

#[test]
#[ignore = "requires private X11 with an intl keyboard layout, xdotool and the HTML plugin"]
fn the_webview_composes_a_dead_acute_with_the_next_letter() {
    let page = Page::open(
        "webview-dead-key",
        r#"<!doctype html><meta charset="utf-8"><style>
    input{position:fixed;inset:0;width:100%;height:100%;background:olive}
    input:valid{background:teal}</style><input required pattern="é">"#,
        false,
    );
    page.focus_field();
    page.xdo(&["key", "dead_acute", "e"]);
    page.wait_color(&[0x008080]);
}
