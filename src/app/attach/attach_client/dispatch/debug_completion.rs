//! Debug-only completion records, written after dispatch actually returns.

use std::cell::Cell;

use super::AttachSource;

pub(super) struct Observation {
    connector_entries: Cell<u32>,
}

impl Observation {
    pub(super) fn new() -> Self {
        Self {
            connector_entries: Cell::new(0),
        }
    }

    pub(super) fn enter_connector(&self) {
        self.connector_entries.set(self.connector_entries.get() + 1);
    }

    pub(super) fn complete<T, E>(
        &self,
        own_port: Option<u16>,
        port: u16,
        workspace: u32,
        source: AttachSource,
        outcome: &Result<T, E>,
    ) {
        let record = serde_json::json!({
            "port": port,
            "workspace": workspace,
            "source": source.label(),
            "connector_entries": self.connector_entries.get(),
            "outcome": match outcome {
                Ok(_) => "connected",
                Err(_) => "connect_failed",
            },
        });
        // 같은 포트도 연결을 시도한다. 기록에는 진입 여부만 남긴다.
        if own_port == Some(port) {
            tracing::warn!(target: "tasty::attach_dispatch", "attach_dispatch_completed {record}");
        } else {
            tracing::debug!(target: "tasty::attach_dispatch", "attach_dispatch_completed {record}");
        }
    }
}
