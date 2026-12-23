//! Task records written before records moved out of the workspace memory scope.
//!
//! Those records stay where they were written. They are not moved, deleted, listed or run. The
//! host only counts the unfinished ones at boot so it can say they exist.

use tasty_memory::{ListOpts, MemoryStorage, MemoryValue, Scope};
use tasty_utils::id::WorkspaceId;

use super::{TASK_KEY_PREFIX, TYPED_TASK_KEY_PREFIX};

/// State names a finished task carries. Only this one value of a record is read.
const FINISHED: [&str; 4] = ["succeeded", "failed", "cancelled", "skipped"];

/// How many task records in the workspace scopes of `workspaces` are not finished. A record whose
/// state cannot be read counts as unfinished.
pub fn count_unfinished(
    mem: &dyn MemoryStorage,
    workspaces: &[WorkspaceId],
) -> tasty_memory::Result<u64> {
    let mut count = 0;
    for workspace in workspaces {
        let scope = Scope::Workspace(*workspace);
        for (prefix, typed) in [(TASK_KEY_PREFIX, false), (TYPED_TASK_KEY_PREFIX, true)] {
            let opts = ListOpts {
                prefix: Some(prefix.to_string()),
                ..Default::default()
            };
            for entry in mem.list(&scope, &opts)? {
                if !finished(&entry.value, typed) {
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

fn finished(value: &MemoryValue, typed: bool) -> bool {
    let MemoryValue::Json(record) = value else {
        return false;
    };
    let task = if typed { &record["task"] } else { record };
    task["state"]["kind"]
        .as_str()
        .is_some_and(|kind| FINISHED.contains(&kind))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tasty_memory::{MemoryStore, PutOpts};

    use super::*;

    fn put(mem: &mut MemoryStore, workspace: u32, key: &str, value: serde_json::Value) {
        mem.put(
            "test",
            &Scope::Workspace(workspace),
            key,
            &MemoryValue::Json(value),
            &PutOpts::default(),
        )
        .unwrap();
    }

    #[test]
    fn only_unfinished_records_of_the_given_workspaces_are_counted() {
        let mut mem = MemoryStore::open_in_memory().unwrap();
        let v1 = |id: &str| format!("{TASK_KEY_PREFIX}{id}");
        let v2 = |id: &str| format!("{TYPED_TASK_KEY_PREFIX}{id}");
        put(&mut mem, 1, &v1("a"), json!({"state": {"kind": "ready"}}));
        put(
            &mut mem,
            1,
            &v1("b"),
            json!({"state": {"kind": "succeeded"}}),
        );
        put(
            &mut mem,
            1,
            &v2("c"),
            json!({"task": {"state": {"kind": "running"}}}),
        );
        put(
            &mut mem,
            1,
            &v2("d"),
            json!({"task": {"state": {"kind": "failed", "error": "x"}}}),
        );
        put(&mut mem, 1, &v1("e"), json!({"unreadable": true}));
        put(&mut mem, 2, &v1("f"), json!({"state": {"kind": "waiting"}}));
        // 다른 종류의 키와 주지 않은 workspace 는 세지 않는다.
        put(
            &mut mem,
            1,
            "tasty.other",
            json!({"state": {"kind": "ready"}}),
        );

        assert_eq!(count_unfinished(&mem, &[1]).unwrap(), 3);
        assert_eq!(count_unfinished(&mem, &[1, 2]).unwrap(), 4);
        assert_eq!(count_unfinished(&mem, &[3]).unwrap(), 0);
    }
}
