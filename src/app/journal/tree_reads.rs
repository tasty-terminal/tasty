//! Join live view snapshots to saved layouts by stream, never by workspace name or focus.
use super::*;
use crate::app::event::IpcCompletion;
use crate::runtime::journaling::journal_product::LayoutCut;
use crate::runtime::journaling::layout_stream::LayoutStream;
use serde_json::{Value, json};
use std::collections::BTreeMap;

struct Pending {
    reply: IpcCompletion,
    retry: bool,
    rows: BTreeMap<LayoutStream, Value>,
    /// 저장하는 레이아웃이 없는 플러그인 창. 목록 끝에 붙인다.
    plugins: Vec<Value>,
}
#[derive(Default)]
pub(super) struct Reads {
    versions: BTreeMap<LayoutStream, LayoutCut>,
    pending: HashMap<u64, Pending>,
    retry: Vec<IpcCompletion>,
}
impl Reads {
    pub(super) fn record(&mut self, layout: LayoutStream, incarnation: u64, revision: Option<u64>) {
        self.versions.insert(
            layout,
            LayoutCut {
                layout,
                incarnation,
                revision,
            },
        );
    }
    pub(super) fn finish(&mut self, ticket: u64, result: &Result<ResultValue, String>) -> bool {
        let Some(Pending {
            reply,
            retry,
            mut rows,
            plugins,
        }) = self.pending.remove(&ticket)
        else {
            return false;
        };
        match result {
            Ok(ResultValue::LayoutTrees(Some(trees))) => {
                for (layout, workspaces) in trees {
                    if let Some(row) = rows.get_mut(layout) {
                        row["workspaces"] = json!(workspaces);
                    }
                }
                reply.reply_ok(Value::Array(rows.into_values().chain(plugins).collect()));
            }
            Ok(ResultValue::LayoutTrees(None)) if !retry => self.retry.push(reply),
            Ok(ResultValue::LayoutTrees(None)) => {
                reply.reply_err(-32000, "Layout changed while reading. Retry window.tree.")
            }
            Err(reason) => reply.reply_err(-32000, reason.clone()),
            _ => reply.reply_err(-32603, "Unexpected journal tree result"),
        }
        true
    }
    /// Refuse the trees still being read and those waiting to be read again.
    pub(super) fn fail(&mut self, reason: &str) {
        let pending = std::mem::take(&mut self.pending).into_values();
        for reply in pending
            .map(|pending| pending.reply)
            .chain(std::mem::take(&mut self.retry))
        {
            reply.reply_err(-32603, reason);
        }
    }
}
impl JournalApplication {
    pub(crate) fn tree_retries(&mut self) -> Vec<IpcCompletion> {
        std::mem::take(&mut self.tree_reads.retry)
    }
    pub(crate) fn read_layout_trees(
        &mut self,
        mut rows: BTreeMap<LayoutStream, Value>,
        plugins: Vec<Value>,
        reply: IpcCompletion,
        retry: bool,
    ) {
        let mut cuts = Vec::new();
        let layouts = self
            .known_layout_slots()
            .filter(|slot| !self.damaged_layout_slots().any(|s| s == *slot))
            .map(LayoutStream::Slot)
            .chain(
                self.display_ledger()
                    .kept()
                    .map(|(id, _)| LayoutStream::Display(id)),
            );
        for layout in layouts {
            if rows.contains_key(&layout) {
                continue;
            }
            let Some(cut) = self.tree_reads.versions.get(&layout) else {
                reply.reply_err(-32000, "Layout not published yet. Retry window.tree.");
                return;
            };
            let row = match layout {
                LayoutStream::Slot(slot) => {
                    json!({"kind":"main","state":"saved","layout_slot":slot})
                }
                LayoutStream::Display(id) => {
                    json!({"kind":"display","state":if self.deleting_display(id){"deleting"}else{"kept"},"display_id":id})
                }
            };
            let row = rows.entry(layout).or_insert(row);
            row["window_id"] = Value::Null;
            row["attached_to"] = Value::Null;
            cuts.push(*cut);
        }
        if cuts.is_empty() {
            reply.reply_ok(Value::Array(rows.into_values().chain(plugins).collect()));
            return;
        }
        if self.is_halted() || self.tree_reads.pending.len() >= 8 {
            reply.reply_err(-32000, "Layout reader unavailable");
            return;
        }
        let ticket = self.next_ticket;
        if self
            .worker
            .submit(Request {
                ticket,
                work: Work::ReadLayoutTrees(cuts),
            })
            .is_err()
        {
            reply.reply_err(-32000, "Layout reader busy");
            return;
        }
        self.next_ticket += 1;
        self.tree_reads.pending.insert(
            ticket,
            Pending {
                reply,
                retry,
                rows,
                plugins,
            },
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/tree_halt_tests.rs"]
mod halt_tests;
