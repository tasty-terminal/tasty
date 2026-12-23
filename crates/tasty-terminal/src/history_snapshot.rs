//! Terminal history frozen under the state lock and serialized after it is released.

use std::sync::Arc;

use crate::ScrollbackLine;
use crate::disk_scrollback::{self, FrozenRecords};

/// Every history row and the visible screen at one moment. Taking one shares the stored rows, so
/// the state lock is held only for a reference per row. Serializing copies the text and reads the
/// swap file; do that on a worker thread.
pub struct HistorySnapshot {
    disk: Option<FrozenRecords>,
    lines: Vec<Arc<ScrollbackLine>>,
    serialized_len: usize,
}

impl std::fmt::Debug for HistorySnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistorySnapshot")
            .field("lines", &self.lines.len())
            .field("serialized_len", &self.serialized_len)
            .finish()
    }
}

impl HistorySnapshot {
    pub(crate) fn new(disk: Option<FrozenRecords>, lines: Vec<Arc<ScrollbackLine>>) -> Self {
        let disk_len = disk.as_ref().map_or(0, FrozenRecords::len);
        let serialized_len = usize::try_from(disk_scrollback::HEADER_LEN + disk_len)
            .unwrap_or(usize::MAX)
            .saturating_add(records_len(&lines));
        Self {
            disk,
            lines,
            serialized_len,
        }
    }

    pub(crate) fn append(&mut self, lines: Vec<ScrollbackLine>) {
        let start = self.lines.len();
        self.lines.extend(lines.into_iter().map(Arc::new));
        self.serialized_len = self
            .serialized_len
            .saturating_add(records_len(&self.lines[start..]));
    }

    /// Length [`serialize_into`](Self::serialize_into) adds. It adds less only when the swap file
    /// can no longer be read.
    pub fn serialized_len(&self) -> usize {
        self.serialized_len
    }

    /// Append the bytes `serialize_lines` would produce for these rows. Swap rows that cannot be
    /// read are left out.
    pub fn serialize_into(&self, out: &mut Vec<u8>) {
        tasty_utils::loop_thread::assert_may_wait("terminal history serialization");
        out.reserve(self.serialized_len);
        disk_scrollback::push_header(out);
        if let Some(disk) = &self.disk
            && let Err(e) = disk.read_into(out)
        {
            tracing::warn!("disk scrollback snapshot read failed: {e}");
        }
        disk_scrollback::push_records(out, &self.lines);
    }
}

fn records_len(lines: &[Arc<ScrollbackLine>]) -> usize {
    lines
        .iter()
        .map(|line| disk_scrollback::serialized_record_len(line))
        .sum()
}

#[cfg(test)]
#[path = "tests/history_snapshot_tests.rs"]
mod tests;
