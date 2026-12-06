//! The packaged tools and command bindings refer to IDs registered by running plugins.
use super::{common, popup_workspace::PopupWorkspace};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires a GUI display and the pinned official plugins"]
fn official_tool_menu_opens_runtime_popups() {
    let mut scenario = PopupWorkspace::new("runtime-popup-menu");
    let app = common::shared();
    for plugin in ["com.tasty.git-viewer", "com.tasty.clipboard-viewer"] {
        let poll = |condition: &mut dyn FnMut() -> bool| {
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(12),
                Duration::from_millis(80),
                |_| condition(),
            )
        };
        let viewer =
            |row: &serde_json::Value| row["plugin_id"] == plugin && row["popup_id"] == "viewer";
        assert!(
            poll(&mut || {
                app.call("debug.popup.list", json!({}))["contributes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(viewer)
            }),
            "{plugin} must declare its viewer"
        );
        let tools = app.call("debug.tool.list", json!({}));
        let item = tools["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item["source"]["plugin_id"] == plugin && item["action"]["kind"] == "open_popup"
            })
            .expect("installed viewer tool");
        app.call("debug.tool.invoke", json!({"key":item["key"]}));
        let mut instance = None;
        assert!(
            poll(&mut || {
                instance = app.call("debug.popup.list", json!({}))["instances"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| viewer(row))
                    .and_then(|row| row["instance_id"].as_u64());
                instance.is_some()
            }),
            "selecting {plugin} must open its viewer"
        );
        let id = instance.unwrap();
        scenario.restore("debug.popup.close", json!({"instance_id":id}));
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a private X11 display and the packaged Clipboard Viewer"]
fn official_command_binding_opens_the_registered_viewer() {
    let mut scenario = PopupWorkspace::new("runtime-popup-command");
    let app = common::shared();
    let viewer = |row: &serde_json::Value| {
        row["plugin_id"] == "com.tasty.clipboard-viewer" && row["popup_id"] == "viewer"
    };
    let list = || app.call("debug.popup.list", json!({}));
    let timeout = || Instant::now() + Duration::from_secs(10);
    assert!(tasty_utils::test_wait::holds_by_every(
        timeout(),
        Duration::from_millis(60),
        |_| { list()["contributes"].as_array().unwrap().iter().any(viewer) }
    ));
    if super::debug_host_popup(app, "info_modal")["open"] == true {
        app.call("debug.host_popup.close", json!({"popup_id":"info_modal"}));
    }
    assert!(!list()["instances"].as_array().unwrap().iter().any(viewer));
    let window = app.call("window.list", json!({}))[0]["id"]
        .as_u64()
        .unwrap()
        .to_string();
    assert!(
        std::process::Command::new("xdotool")
            .env("DISPLAY", super::x11_harness_display().unwrap())
            .args([
                "windowfocus",
                "--sync",
                &window,
                "key",
                "--clearmodifiers",
                "ctrl+shift+h"
            ])
            .status()
            .unwrap()
            .success()
    );
    let mut id = None;
    assert!(tasty_utils::test_wait::holds_by_every(
        timeout(),
        Duration::from_millis(60),
        |_| {
            id = list()["instances"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| viewer(row))
                .and_then(|row| row["instance_id"].as_u64());
            id.is_some()
        }
    ));
    scenario.restore("debug.popup.close", json!({"instance_id":id.unwrap()}));
}
