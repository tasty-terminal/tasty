use super::common::fresh;
use crate::write_limits::MAX_WRITE_BYTES;
use crate::{EventStore, StoreError};

/// What the write limit counts for a payload besides its bytes.
const RECORD: usize = 256;

fn commits(store: &EventStore) -> u64 {
    store.commit_statistics().physical_commits
}

fn rows(store: &EventStore, table: &str) -> u64 {
    store
        .conn
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn refuse_bad(store: &EventStore) {
    store
        .conn
        .execute_batch(
            "CREATE TRIGGER refuse_bad BEFORE INSERT ON payloads WHEN NEW.bytes = x'626164'
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
}

#[test]
fn payloads_within_the_limit_share_one_commit() {
    let (_dir, mut store, epoch) = fresh();
    let before = commits(&store);
    let contents: [&[u8]; 3] = [b"one", b"two", b"one"];
    let stored = store
        .put_payload_groups_pinned(epoch, &contents, "h")
        .unwrap();
    assert_eq!(commits(&store) - before, 1);
    assert_eq!(stored.len(), 3);
    for (payload, bytes) in stored.iter().zip(contents) {
        assert_eq!(store.read_payload(*payload).unwrap(), bytes);
        assert_eq!(store.payload_holders(*payload).unwrap(), ["h"]);
    }
    assert!(
        store
            .put_payload_groups_pinned(epoch, &[], "h")
            .unwrap()
            .is_empty()
    );
    assert_eq!(commits(&store) - before, 1);
}

#[test]
fn a_total_over_the_limit_is_stored_in_one_commit_per_group() {
    let (_dir, mut store, epoch) = fresh();
    let half = vec![1u8; MAX_WRITE_BYTES / 2 - RECORD];
    let over = vec![2u8; MAX_WRITE_BYTES / 2 - RECORD + 1];

    // Two records that fill the limit exactly still fit together.
    let before = commits(&store);
    store
        .put_payload_groups_pinned(epoch, &[&half, &half], "h")
        .unwrap();
    assert_eq!(commits(&store) - before, 1);

    // One byte more does not. The payload after the split joins the second group.
    let contents: [&[u8]; 3] = [&half, &over, b"small"];
    let before = (commits(&store), rows(&store, "payloads"));
    let refused = store.put_payloads_pinned(epoch, &contents, "h");
    assert!(matches!(
        refused,
        Err(StoreError::WriteSizeExceeded { kind: "batch", .. })
    ));
    assert_eq!((commits(&store), rows(&store, "payloads")), before);

    let stored = store
        .put_payload_groups_pinned(epoch, &contents, "h")
        .unwrap();
    assert_eq!(commits(&store) - before.0, 2);
    for (payload, bytes) in stored.iter().zip(contents) {
        assert!(store.read_payload(*payload).unwrap() == bytes);
        assert_eq!(store.payload_holders(*payload).unwrap(), ["h"]);
    }
}

#[test]
fn a_payload_as_large_as_the_blob_limit_is_stored_alone() {
    let (_dir, mut store, epoch) = fresh();
    let largest = vec![3u8; MAX_WRITE_BYTES];
    let before = commits(&store);
    let stored = store
        .put_payload_groups_pinned(epoch, &[b"small", &largest], "h")
        .unwrap();
    assert_eq!((commits(&store) - before, stored.len()), (2, 2));

    let too_large = vec![3u8; MAX_WRITE_BYTES + 1];
    let refused = store.put_payload_groups_pinned(epoch, &[&too_large], "h");
    assert!(matches!(
        refused,
        Err(StoreError::WriteSizeExceeded {
            kind: "payload",
            ..
        })
    ));
    assert_eq!(rows(&store, "payloads"), 2);
}

#[test]
fn a_failed_group_leaves_no_rows_and_the_holder_releases_the_earlier_groups() {
    let (_dir, mut store, epoch) = fresh();
    refuse_bad(&store);
    let large = vec![4u8; MAX_WRITE_BYTES - RECORD];
    let contents: [&[u8]; 3] = [&large, b"good", b"bad"];
    assert!(
        store
            .put_payload_groups_pinned(epoch, &contents, "h")
            .is_err()
    );
    // Only the first group is left. "good" was in the failed group.
    assert_eq!(rows(&store, "payloads"), 1);
    assert_eq!(rows(&store, "payload_pins"), 1);

    store.release_payload_holder(epoch, "h").unwrap();
    assert_eq!(rows(&store, "payload_pins"), 0);
    store.gc_payloads(epoch).unwrap();
    assert_eq!(rows(&store, "payloads"), 0);
}
