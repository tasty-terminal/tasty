//! Requests wait behind the worker's current capture, and each of its commits waits for a disk sync.
//! A capture of more surfaces must therefore not take more commits.
use super::*;
use crate::runtime::journaling::journal_product::EngineBinding;
use crate::runtime::surfaces::surface_capture::CapturedSurface;
use tasty_utils::local_path::LocalPathExt as _;

const JOURNAL_ID: &str = "journal-00112233445566778899aabbccddeeff";
const STREAM_SLOT: u32 = 1;

struct NoHistory;
impl crate::core::layout_persistence::import::ScrollbackSource for NoHistory {
    fn read_bytes(&self, _: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

/// A journal whose only engine shows `terminals` tabs.
fn home_with_terminals(home: &std::path::Path, terminals: usize) {
    let directory = home.join_local("structure");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join_local("journal.json"),
        serde_json::to_vec(
            &serde_json::json!({"version":1,"journal_id":JOURNAL_ID,"phase":"Preparing"}),
        )
        .unwrap(),
    )
    .unwrap();
    let mut store =
        tasty_event_store::EventStore::open(&directory.join_local("journal.db"), JOURNAL_ID)
            .unwrap();
    let epoch = store.acquire_writer().unwrap();
    let tab = serde_json::json!({"name":"t","explicit_name":null,"surface":{"Leaf":{"Terminal":{"cwd":null,"restore_command":null,"scrollback_ref":null}}}});
    let layout = serde_json::json!({"version":2,"active_workspace":0,"workspaces":[{"name":"w","subtitle":"","description":"","category":0,"focused_pane_index":0,"pane_layout":{"Leaf":{"tabs":vec![tab; terminals],"active_tab":0}}}]});
    crate::core::layout_persistence::import::import_slot(
        &mut store,
        epoch,
        STREAM_SLOT,
        &layout.to_string(),
        &NoHistory,
    )
    .unwrap();
}

/// Captures every terminal once and returns the commits it took.
fn commits_of_a_capture(terminals: usize) -> u64 {
    let dir = tempfile::tempdir().unwrap();
    home_with_terminals(dir.path(), terminals);
    let executor = Executor::open(
        StructureDecider::default(),
        identity::open(dir.path(), None).unwrap(),
    )
    .unwrap();
    let stream = crate::runtime::journaling::journal::engine_stream(STREAM_SLOT).to_string();
    let model = executor
        .with_state(|models| models.stream(&stream))
        .unwrap();
    assert_eq!(model.surfaces.len(), terminals);
    let content = |surface: u32| format!("content of {surface}").into_bytes();
    let captures = model
        .surfaces
        .iter()
        .map(|(&surface, state)| CapturedSurface {
            surface,
            kind: state.kind.clone(),
            activation: state.activation.map(|activation| activation.generation),
            bytes: content(surface),
            restore_pending: false,
            history: None,
        })
        .collect();
    let physical = || {
        let inner = executor.inner.lock().unwrap();
        inner.store.commit_statistics().physical_commits
    };
    let binding = {
        let inner = executor.inner.lock().unwrap();
        EngineBinding {
            journal_id: inner.store.journal_id().into(),
            stream: stream.clone(),
            incarnation: model.engine_incarnation,
            runtime_epoch: inner.epoch.0,
            published_cut: model.applied.batch,
            revision: model.applied.revision,
        }
    };
    let before = physical();
    capture::persist(&executor, 1, binding, captures, false).unwrap();
    let commits = physical() - before;

    let model = executor
        .with_state(|models| models.stream(&stream))
        .unwrap();
    let mut generations = std::collections::BTreeSet::new();
    for (&surface, state) in &model.surfaces {
        let inner = executor.inner.lock().unwrap();
        let payload = tasty_event_store::PayloadRef(state.data.unwrap().0);
        assert_eq!(inner.store.read_payload(payload).unwrap(), content(surface));
        generations.insert(state.content_generation);
    }
    assert_eq!(
        generations.len(),
        terminals,
        "each capture has its own generation"
    );
    commits
}

#[test]
fn a_capture_of_more_surfaces_takes_no_more_commits() {
    assert_eq!(commits_of_a_capture(8), commits_of_a_capture(1));
}
