//! Requires a logged-in Mac, the signed TastyInputHelper with Accessibility access,
//! TASTY_INPUT_HELPER_APP pointing to its bundle, and the debug HTML plugin bundle.
use super::common::TastyInstance;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty_utils::local_path::LocalPathExt as _;

#[track_caller]
fn until(mut condition: impl FnMut() -> bool) {
    assert!(tasty_utils::test_wait::holds_by_every(
        Instant::now() + Duration::from_secs(8),
        Duration::from_millis(50),
        |_| condition()
    ));
}

pub(super) struct Input {
    helper: PathBuf,
    dir: tempfile::TempDir,
    pid: u32,
    original_source: Option<String>,
}

impl Input {
    pub(super) fn for_app(app: &TastyInstance) -> Self {
        let helper = std::env::var_os("TASTY_INPUT_HELPER_APP").expect("TASTY_INPUT_HELPER_APP");
        let mut input = Input {
            helper: helper.into(),
            dir: tempfile::tempdir().unwrap(),
            pid: app.pid(),
            original_source: None,
        };
        let result = input
            .send(&format!(
                "activate {}\nrequire_front {}",
                app.pid(),
                app.pid()
            ))
            .unwrap();
        input.original_source = Some(result["source_before"].as_str().unwrap().to_owned());
        input.send("switch_source com.apple.keylayout.ABC").unwrap();
        input
    }

    fn send(&self, commands: &str) -> anyhow::Result<Value> {
        let script = self.dir.path().join_local("keys");
        let reply = self.dir.path().join_local("reply.json");
        if reply.exists() {
            std::fs::remove_file(&reply)?;
        }
        std::fs::write(&script, commands)?;
        let status = std::process::Command::new("open")
            .args(["-g", "-W", "-n", "-a"])
            .arg(&self.helper)
            .args(["--args", "--result"])
            .arg(&reply)
            .arg("--command-file")
            .arg(&script)
            .status()?;
        anyhow::ensure!(status.success(), "open exited with {status}");
        let result: Value = serde_json::from_slice(&std::fs::read(reply)?)?;
        anyhow::ensure!(result["exit_code"] == 0, "{result}");
        Ok(result)
    }
    pub(super) fn keys(&self, commands: &str) {
        self.send(&format!(
            "require_front {}\n{commands}\nsleep 200\n",
            self.pid
        ))
        .unwrap();
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Some(source) = self.original_source.take()
            && let Err(error) = self.send(&format!("switch_source {source}"))
        {
            tracing::warn!(%source, %error, "could not restore input source");
        }
    }
}

fn palette_height(app: &TastyInstance) -> f64 {
    let list = app.call("debug.host_popup.list", json!({}));
    list["popups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "command_palette" && v["open"] == true)
        .and_then(|v| v["rect"]["h"].as_f64())
        .unwrap_or(0.)
}

fn page_color(app: &TastyInstance, sid: u64, base: &Path) -> String {
    let path = base.with_extension("json");
    if path.exists() {
        std::fs::remove_file(&path).unwrap();
    }
    let response = app.call_raw(
        "debug.webview.snapshot",
        json!({"surface_id":sid,"path":base}),
    );
    if let Some(error) = response.get("error") {
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|msg| msg.ends_with("has no native WebView")),
            "{error}"
        );
        return String::new();
    }
    let mut color = String::new();
    until(|| {
        if let Some(bg) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|v| v["value"]["body_bg"].as_str().map(String::from))
        {
            color = bg;
            true
        } else {
            false
        }
    });
    color
}

#[test]
#[ignore = "requires macOS GUI, the HTML plugin and the authorized TastyInputHelper"]
fn webview_palette_receives_the_next_native_key() {
    let app = TastyInstance::spawn();
    let input = Input::for_app(&app);
    let page = app.tasty_home().join_local("popup.html");
    std::fs::write(
        &page,
        r#"<!doctype html><style>body{background:olive}body:has(input:valid){background:teal}input{position:fixed;inset:0;width:100%;height:100%;background:transparent}</style><input required pattern="p|rp">"#,
    )
    .unwrap();
    app.call(
        "debug.settings.apply",
        json!({"settings":{"keybindings":{"toggle_command_palette":["ctrl+shift+p"]}}}),
    );
    let reply = app.call(
        "split",
        json!({
            "level": "pane",
            "direction": "vertical",
            "target_surface": app.first_surface_id().to_string(),
            "type": "html",
            "url": format!("file://{}", page.display())
        }),
    );
    let sid = reply["new_surface_id"].as_u64().unwrap();
    let list = app.call("debug.host_popup.list", json!({}));
    if list["popups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == "info_modal" && v["open"] == true)
    {
        app.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
    }
    let rect = app.call("debug.surface_rect", json!({"surface_id":sid}));
    let win = app.call("debug.window.list", json!({}));
    let pos = &win["windows"][0]["inner_position"];
    let r = &rect["rect"];
    let scale = rect["scale_factor"].as_f64().unwrap();
    let point = |axis: &str, size: &str| {
        ((pos[axis].as_f64().unwrap() + r[axis].as_f64().unwrap() + r[size].as_f64().unwrap() / 2.)
            / scale)
            .round() as i32
    };
    let snapshot = input.dir.path().join_local("snapshot");
    until(|| page_color(&app, sid, &snapshot) == "rgb(128, 128, 0)");
    input.keys(&format!(
        "click {} {} left 1\nkey 35 click",
        point("x", "width"),
        point("y", "height")
    ));
    until(|| page_color(&app, sid, &snapshot) == "rgb(0, 128, 128)");
    let open = "key 59 press\nkey 56 press\nkey 35 click\nkey 56 release\nkey 59 release";
    input.keys(open);
    until(|| palette_height(&app) > 0.);
    let full = palette_height(&app);
    input.keys("key 42 click"); // backslash has no matching English command
    until(|| palette_height(&app) > 0. && palette_height(&app) < full);
    let filtered = palette_height(&app);
    input.keys("key 53 click");
    until(|| palette_height(&app) == 0.);
    for delay in [0, 1, 0] {
        // Confirm WKWebView owns the keyboard at the start of every burst.
        input.keys(&format!(
            "click {} {} left 1",
            point("x", "width"),
            point("y", "height")
        ));
        input.keys("key 12 click"); // q makes the page value differ from p at either caret position.
        until(|| page_color(&app, sid, &snapshot) == "rgb(128, 128, 0)");
        input.keys("key 51 click");
        until(|| page_color(&app, sid, &snapshot) == "rgb(0, 128, 128)");
        input.keys(&format!("delay {delay}\n{open}\nkey 42 click"));
        until(|| palette_height(&app) == filtered);
        input.keys("key 51 click"); // One Backspace restores the unfiltered list.
        until(|| palette_height(&app) == full);
        input.keys("key 53 click");
        until(|| palette_height(&app) == 0.);
        assert_eq!(page_color(&app, sid, &snapshot), "rgb(0, 128, 128)");
    }
    input.keys(&format!(
        "click {} {} left 1",
        point("x", "width"),
        point("y", "height")
    ));
    // Command+Left puts r before p (valid). Command+Right puts it after p (invalid).
    let line_start = "key 55 press\nkey 123 click\nkey 55 release";
    let line_end = "key 55 press\nkey 124 click\nkey 55 release";
    input.keys(&format!("{line_end}\n{line_start}\nkey 15 click"));
    until(|| page_color(&app, sid, &snapshot) == "rgb(0, 128, 128)");
    input.keys(&format!("key 51 click\n{line_end}\nkey 15 click"));
    until(|| page_color(&app, sid, &snapshot) == "rgb(128, 128, 0)");
    input.keys("key 51 click");
    until(|| page_color(&app, sid, &snapshot) == "rgb(0, 128, 128)");
}
