//! 읽기 전용 트리 확장. 저장된 slot은 engine이 없으므로 살아 있는 workspace ID를 꾸며내지 않는다.
use crate::app::journal::JournalApplication;
use crate::ipc::{
    handler::build_engine_tree, protocol::JsonRpcResponse, request_scope::RequestScope,
    window_port::IpcWindow,
};
use crate::runtime::engine::engine_access::EngineRef;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) fn all<'a>(
    id: Value,
    journal: &JournalApplication,
    sessions: impl Iterator<Item = (Option<u64>, RequestScope, EngineRef<'a>)>,
) -> JsonRpcResponse {
    let mut rows = Vec::new();
    let mut slots: BTreeSet<_> = journal.known_layout_slots().collect();
    for slot in journal.damaged_layout_slots() {
        slots.remove(&slot);
    }
    let mut displayed = BTreeSet::new();
    for (window, scope, engine) in sessions {
        let slot = engine.persistence.slot;
        let display = engine.persistence.display;
        if let Some(slot) = slot {
            slots.remove(&slot);
        }
        if let Some(display) = display {
            displayed.insert(display);
        }
        let tree = build_engine_tree(
            scope.presentation(),
            scope.active_workspace_index(engine.core),
            &engine.read(),
        );
        for mut row in tree {
            row["window_id"] = json!(window);
            row["window_kind"] = json!(if display.is_some() { "display" } else { "main" });
            row["layout_slot"] = json!(slot);
            row["display_id"] = json!(display);
            row["state"] = json!(if window.is_some() { "open" } else { "parked" });
            if engine.persistence.is_workflow() {
                row["workflow"] = json!(true);
            }
            rows.push(row);
        }
    }
    for slot in slots {
        rows.push(json!({"id":null,"name":null,"active":false,"panes":[],"busy_count":0,"state":"saved","window_kind":"main","window_id":null,"layout_slot":slot,"display_id":null}));
    }
    for (display, entry) in journal.display_ledger().kept() {
        if !displayed.contains(&display) {
            rows.push(json!({"id":null,"name":entry.summary.as_ref().map(|s|&s.name),"active":false,"panes":[],"busy_count":0,"state":"saved","window_kind":"display","window_id":null,"layout_slot":null,"display_id":display}));
        }
    }
    JsonRpcResponse::success(id, Value::Array(rows))
}
