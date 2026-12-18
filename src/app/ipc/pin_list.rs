//! Published together with the view, so both IPC owners report the same window identities.
use crate::app::App;
use crate::ipc::{
    protocol::JsonRpcResponse,
    server::{IpcCommand, send_response},
};
use crate::state::display::pins::{Pins, Stage};
use serde_json::{Value, json};
use winit::window::WindowId;

#[derive(Default)]
pub(in crate::app) struct Links {
    parent: Option<u64>,
    children: Vec<u64>,
    pins: Pins,
}

impl App {
    pub(in crate::app) fn window_links(&self, window: WindowId) -> Links {
        let mut links = Links::default();
        let Some(id) = self.engines.of_window(window) else {
            return links;
        };
        let Some(parent) = self.display_relations.parent(id) else {
            links.children = self
                .linked_windows(window)
                .into_iter()
                .map(u64::from)
                .collect();
            return links;
        };
        links.parent = self.engines.window_of(parent).map(u64::from);
        if let (Some(pins), Some(main), Some(display)) = (
            self.display_relations.pinned(id),
            self.engines.get(parent),
            self.engines.get(id),
        ) {
            links.pins = pins.clone();
            links.pins.reconcile(
                |stage, id| match stage {
                    Stage::Workspace => main.core.has_workspace(id),
                    Stage::Pane => main.core.find_pane_by_id(id).is_some(),
                    Stage::Tab => main.core.find_pane_for_tab(id).is_some(),
                    Stage::Surface => main.core.has_surface(id),
                },
                |tab| display.core.find_pane_for_tab(tab),
            );
        }
        links
    }
}
impl Links {
    pub(in crate::app) fn fields(&self, mut row: Value) -> Value {
        if row["kind"] == "display" {
            row["attached_to"] = json!(self.parent);
        } else {
            row["attached"] = json!(self.children);
        }
        row
    }
    pub(in crate::app) fn reply(cmd: &IpcCommand, lookup: impl FnOnce(u64) -> Option<Value>) {
        let id = cmd.request.id.clone().unwrap_or_default();
        let response = match cmd.request.params.get("window_id").and_then(Value::as_u64) {
            None => JsonRpcResponse::error(id, -32602, "Missing or invalid window_id"),
            Some(window) => match lookup(window) {
                None => JsonRpcResponse::error(id, -32602, "Unknown window_id"),
                Some(rows) => JsonRpcResponse::success(id, rows),
            },
        };
        send_response(&cmd.response_tx, response);
    }
    pub(in crate::app) fn rows(&self) -> Value {
        self.pins.rows()
    }
}

#[test]
fn pin_list_never_shows_removed_pins() {
    let mut links = Links::default();
    links.pins.set(Stage::Tab, 1, 2, 3);
    links.pins.set(Stage::Workspace, 4, 5, 6);
    links.pins.reconcile(|_, id| id != 1, |_| Some(6));
    assert_eq!(
        links.rows(),
        json!([{"stage":"workspace","main_id":4,"tab_id":5,"order":0}])
    );
    links.pins.reconcile(|_, _| true, |_| None);
    assert_eq!(links.rows(), json!([]));
}
