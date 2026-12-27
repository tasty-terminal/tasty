//! Index from a request key to the runs submitted with it.
//!
//! Without the index, finding a run by its request key reads and parses every run record,
//! finished runs included, and hosts poll by request key. The index is one small record for
//! each key.
//!
//! Every write that creates or deletes a run record with a request key changes the index in the
//! same commit. A store written before the index existed has runs without an entry, so a lookup
//! trusts the index only after [`index_request_keys`] has written [`READY_KEY`]. Until then
//! [`lookup`] answers `None` and the caller reads the run records.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::ports::{RunStore, Write};
use crate::record::{RUN_FORMAT, RUN_KEY_PREFIX, RunRecord, decode};

const ENTRY_KEY_PREFIX: &str = "tasty.workflow.by_request_key.";
/// Present once every run in the store has its entry.
const READY_KEY: &str = "tasty.workflow.request_keys_indexed";

/// The runs of every request key whose hash is the entry's key. A request key is any string and
/// a store key is not, so the entry is found by hash and holds the request keys themselves.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Entry {
    runs: BTreeMap<String, BTreeSet<String>>,
}

/// FNV-1a. The entry holds the request keys, so a collision costs nothing but a shared record.
fn entry_key(request_key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in request_key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{ENTRY_KEY_PREFIX}{hash:016x}")
}

fn read(store: &dyn RunStore, key: &str) -> Result<Entry> {
    match store.get(key).map_err(Error::Store)? {
        Some(value) => decode(key, value, None),
        None => Ok(Entry::default()),
    }
}

fn write_of(key: String, entry: &Entry) -> Result<Write> {
    if entry.runs.is_empty() {
        return Ok(Write::Delete { key });
    }
    let value = serde_json::to_value(entry).map_err(|e| Error::Unreadable(e.to_string()))?;
    Ok(Write::Put { key, value })
}

/// Index changes gathered for one commit. Entries are read from the store once and changed in
/// memory, so two changes to the same entry in one commit do not overwrite each other.
#[derive(Default)]
pub(crate) struct Changes {
    entries: BTreeMap<String, (bool, Entry)>,
}

impl Changes {
    fn entry(&mut self, store: &dyn RunStore, request_key: &str) -> Result<&mut Entry> {
        let key = entry_key(request_key);
        if !self.entries.contains_key(&key) {
            let entry = read(store, &key)?;
            let existed = !entry.runs.is_empty();
            self.entries.insert(key.clone(), (existed, entry));
        }
        Ok(&mut self.entries.get_mut(&key).expect("inserted above").1)
    }

    pub(crate) fn add(
        &mut self,
        store: &dyn RunStore,
        request_key: &str,
        run_id: &str,
    ) -> Result<()> {
        let runs = &mut self.entry(store, request_key)?.runs;
        runs.entry(request_key.to_string())
            .or_default()
            .insert(run_id.to_string());
        Ok(())
    }

    pub(crate) fn remove(
        &mut self,
        store: &dyn RunStore,
        request_key: &str,
        run_id: &str,
    ) -> Result<()> {
        let runs = &mut self.entry(store, request_key)?.runs;
        if let Some(ids) = runs.get_mut(request_key) {
            ids.remove(run_id);
            if ids.is_empty() {
                runs.remove(request_key);
            }
        }
        Ok(())
    }

    /// The writes for the commit. An entry that was absent and stays empty needs none: deleting
    /// a missing key fails the commit.
    pub(crate) fn writes(self) -> Result<Vec<Write>> {
        self.entries
            .into_iter()
            .filter(|(_, (existed, entry))| *existed || !entry.runs.is_empty())
            .map(|(key, (_, entry))| write_of(key, &entry))
            .collect()
    }
}

/// What [`READY_KEY`] holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Ready {
    /// Runs whose record could not be decoded and showed no request key when the store was
    /// indexed. Any request key may be theirs.
    #[serde(default)]
    unreadable: BTreeSet<String>,
}

/// The runs whose record may have been submitted with `request_key`, in run id order: the runs
/// indexed under the key and the runs whose key could not be read. A run in the answer may have
/// been deleted since. `None` when the store has not been indexed yet and every run record has
/// to be read.
pub(crate) fn lookup(store: &dyn RunStore, request_key: &str) -> Result<Option<Vec<String>>> {
    let Some(ready) = store.get(READY_KEY).map_err(Error::Store)? else {
        return Ok(None);
    };
    let ready: Ready = decode(READY_KEY, ready, None)?;
    let mut entry = read(store, &entry_key(request_key))?;
    let mut runs = entry.runs.remove(request_key).unwrap_or_default();
    runs.extend(ready.unreadable);
    Ok(Some(runs.into_iter().collect()))
}

/// Writes the entry of every run that has a request key, then marks the index complete. Does
/// nothing when it is already complete. Reads every run record, so call it once when the engine
/// starts. A run record that cannot be decoded is indexed by the `request_key` field it shows,
/// and stays a candidate for every request key when it shows none.
pub fn index_request_keys(store: &mut dyn RunStore) -> Result<()> {
    if store.get(READY_KEY).map_err(Error::Store)?.is_some() {
        return Ok(());
    }
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    let mut ready = Ready::default();
    for (key, value) in store.list(RUN_KEY_PREFIX).map_err(Error::Store)? {
        let run_id = key.strip_prefix(RUN_KEY_PREFIX).unwrap_or(&key).to_string();
        let shown = value.get("request_key").and_then(Value::as_str);
        let request_key = match shown.map(str::to_string) {
            Some(shown) => Some(shown),
            None => match decode::<RunRecord>(&key, value, Some(RUN_FORMAT)) {
                Ok(run) => run.request_key,
                Err(_) => {
                    ready.unreadable.insert(run_id.clone());
                    None
                }
            },
        };
        if let Some(request_key) = request_key {
            let entry = entries.entry(entry_key(&request_key)).or_default();
            entry.runs.entry(request_key).or_default().insert(run_id);
        }
    }
    let mut writes = Vec::new();
    for (key, _) in store.list(ENTRY_KEY_PREFIX).map_err(Error::Store)? {
        if !entries.contains_key(&key) {
            writes.push(Write::Delete { key });
        }
    }
    for (key, entry) in &entries {
        writes.push(write_of(key.clone(), entry)?);
    }
    writes.push(Write::Put {
        key: READY_KEY.to_string(),
        value: serde_json::to_value(&ready).map_err(|e| Error::Unreadable(e.to_string()))?,
    });
    store.commit(writes).map_err(Error::Store)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::{Changes, ENTRY_KEY_PREFIX, index_request_keys, lookup};
    use crate::ports::{RunStore, Write};
    use crate::read::find_by_request_key;
    use crate::record::run_key;
    use crate::tests::support::Disk;

    fn disk() -> Disk {
        Disk {
            entries: BTreeMap::new(),
            left: None,
            commits: 0,
            entry_max: usize::MAX,
        }
    }

    /// A run record as a store from before the index holds it: no index entry.
    fn old_run(disk: &mut Disk, run_id: &str, request_key: &str) {
        let value = json!({ "run_id": run_id, "request_key": request_key });
        disk.entries.insert(run_key(run_id), value);
    }

    fn commit(disk: &mut Disk, changes: Changes) {
        disk.commit(changes.writes().unwrap()).unwrap();
    }

    fn entries(disk: &Disk) -> usize {
        disk.list(ENTRY_KEY_PREFIX).unwrap().len()
    }

    #[test]
    fn a_store_is_not_trusted_until_it_has_been_indexed() {
        let mut disk = disk();
        old_run(&mut disk, "w-1", "Key One");
        old_run(&mut disk, "w-2", "key-two");
        old_run(&mut disk, "w-3", "Key One");
        // A record that shows neither a format nor a request key: any key may be its key.
        disk.entries.insert(run_key("w-4"), json!({}));
        assert_eq!(lookup(&disk, "Key One").unwrap(), None);
        let scanned = find_by_request_key(&disk, "Key One").unwrap();
        assert_eq!(scanned.unreadable, ["w-1", "w-3", "w-4"]);

        index_request_keys(&mut disk).unwrap();
        let found = |key: &str| lookup(&disk, key).unwrap().unwrap();
        assert_eq!(found("Key One"), ["w-1", "w-3", "w-4"]);
        assert_eq!(found("key-two"), ["w-2", "w-4"]);
        assert_eq!(
            found("key one"),
            ["w-4"],
            "a request key is matched by case"
        );
        assert_eq!(find_by_request_key(&disk, "Key One").unwrap(), scanned);
    }

    #[test]
    fn indexing_again_reads_nothing_and_drops_entries_without_a_run() {
        let mut disk = disk();
        let mut changes = Changes::default();
        changes.add(&disk, "gone", "w-9").unwrap();
        commit(&mut disk, changes);
        old_run(&mut disk, "w-1", "kept");
        index_request_keys(&mut disk).unwrap();
        assert_eq!(
            lookup(&disk, "gone").unwrap().unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(entries(&disk), 1);

        let commits = disk.commits;
        index_request_keys(&mut disk).unwrap();
        assert_eq!(disk.commits, commits);
    }

    #[test]
    fn changes_to_one_key_in_one_commit_add_up() {
        let mut disk = disk();
        index_request_keys(&mut disk).unwrap();
        let mut changes = Changes::default();
        changes.add(&disk, "k", "w-1").unwrap();
        changes.add(&disk, "k", "w-2").unwrap();
        commit(&mut disk, changes);
        assert_eq!(lookup(&disk, "k").unwrap().unwrap(), ["w-1", "w-2"]);

        let mut changes = Changes::default();
        changes.remove(&disk, "k", "w-1").unwrap();
        changes.remove(&disk, "k", "w-2").unwrap();
        commit(&mut disk, changes);
        assert_eq!(entries(&disk), 0, "the entry of the last run is deleted");
    }

    /// A commit fails when it deletes a missing key, so removing a run that was never indexed
    /// writes nothing.
    #[test]
    fn removing_a_run_without_an_entry_writes_nothing() {
        let disk = disk();
        let mut changes = Changes::default();
        changes.remove(&disk, "k", "w-1").unwrap();
        assert_eq!(changes.writes().unwrap(), Vec::<Write>::new());
    }
}
