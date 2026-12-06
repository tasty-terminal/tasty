//! Exercises window-wide popup and keyboard state exclusively on the shared test host.
use super::{TestWorkspace, common, exclusive_lane};
use serde_json::{Value, json};
use std::sync::RwLockWriteGuard;

pub(super) struct PopupWorkspace {
    pub workspace: TestWorkspace,
    cleanup: Vec<(&'static str, Value)>,
    _lane: RwLockWriteGuard<'static, ()>,
}

impl PopupWorkspace {
    pub fn new(name: &str) -> Self {
        let lane = exclusive_lane();
        let app = common::shared();
        let previous = app.call("ui.state", json!({}))["active_workspace"]
            .as_u64()
            .unwrap();
        let workspace = app.create_workspace(name);
        let scenario = Self {
            workspace,
            cleanup: vec![
                ("workspace.close", json!({"id": workspace.id})),
                ("debug.switch_workspace", json!({"index": previous})),
            ],
            _lane: lane,
        };
        app.call("debug.switch_workspace", json!({"index": workspace.index}));
        app.wait_for_shell(workspace.surface_id);
        scenario
    }

    pub fn restore(&mut self, method: &'static str, params: Value) {
        self.cleanup.push((method, params));
    }
}

impl Drop for PopupWorkspace {
    fn drop(&mut self) {
        let app = common::shared();
        let mut errors = Vec::new();
        for (method, params) in self.cleanup.drain(..).rev() {
            match common::exchange(app.port(), method, &params, common::RESPONSE_WAIT) {
                Ok(reply) if reply.get("error").is_none() => {}
                result => errors.push(format!("{method}: {result:?}")),
            }
        }
        if !errors.is_empty() {
            if std::thread::panicking() {
                tracing::error!(?errors, "could not restore shared popup test state");
            } else {
                panic!("could not restore shared popup test state: {errors:?}");
            }
        }
    }
}
