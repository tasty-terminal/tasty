use termwiz::cell::CellAttributes;

#[cfg(unix)]
use crate::disk_scrollback::DiskScrollback;
use crate::disk_scrollback::serialize_lines;
use crate::{HistorySnapshot, ScrollbackLine, Terminal};

fn row(i: usize) -> ScrollbackLine {
    ScrollbackLine::new(
        format!("row {i:05}")
            .chars()
            .map(|c| (c.to_string(), CellAttributes::default()))
            .collect(),
        i.is_multiple_of(7),
    )
}

/// 60 rows on disk, 8 in memory and one on the screen.
fn terminal(surface_id: u32) -> Terminal {
    let mut terminal = Terminal::new_detached(20, 4);
    terminal.enable_disk_scrollback(surface_id);
    terminal.set_scrollback_limit(8);
    terminal.inject_scrollback((0..68).map(row).collect());
    terminal.feed_bytes(b"on screen");
    terminal
}

fn copied(terminal: &Terminal) -> Vec<u8> {
    let mut lines = terminal.scrollback_lines_all();
    lines.extend(terminal.screen_snapshot_lines());
    serialize_lines(&lines)
}

fn bytes(snapshot: &HistorySnapshot) -> Vec<u8> {
    let mut out = b"header".to_vec();
    snapshot.serialize_into(&mut out);
    assert_eq!(&out[..6], b"header");
    out.split_off(6)
}

#[test]
fn a_snapshot_serializes_the_same_bytes_as_a_copy_of_every_row() {
    let terminal = terminal(u32::MAX - 821);
    let expected = copied(&terminal);
    let snapshot = terminal.history_snapshot();
    assert_eq!(snapshot.serialized_len(), expected.len());
    assert_eq!(bytes(&snapshot), expected);
}

#[test]
fn output_after_the_snapshot_does_not_change_it() {
    let mut terminal = terminal(u32::MAX - 822);
    let expected = copied(&terminal);
    let snapshot = terminal.history_snapshot();
    terminal.inject_scrollback((100..200).map(row).collect());
    terminal.feed_bytes(b"\r\nmore");
    assert_ne!(copied(&terminal), expected);
    assert_eq!(bytes(&snapshot), expected);
}

#[test]
fn erasing_and_refilling_the_history_does_not_change_the_snapshot() {
    let mut terminal = terminal(u32::MAX - 823);
    let expected = copied(&terminal);
    let snapshot = terminal.history_snapshot();
    terminal.feed_bytes(b"\x1b[3J");
    assert_eq!(terminal.scrollback_len(), 0);
    terminal.inject_scrollback((500..600).map(row).collect());
    assert_eq!(bytes(&snapshot), expected);
    let refilled = terminal.history_snapshot();
    assert_eq!(bytes(&refilled), copied(&terminal));
}

#[test]
fn a_compacted_swap_file_does_not_change_the_snapshot() {
    let mut terminal = terminal(u32::MAX - 824);
    let expected = copied(&terminal);
    let snapshot = terminal.history_snapshot();
    terminal.set_disk_scrollback_limit(Some(16));
    terminal.inject_scrollback((0..6000).map(row).collect());
    assert_eq!(terminal.scrollback_len(), 24);
    assert_eq!(bytes(&snapshot), expected);
}

/// The folder is gone and cannot be made again, so neither the compaction nor a fresh file works.
/// The open file still takes writes, and those must not land on the rows the snapshot reads.
#[cfg(unix)]
#[test]
fn a_failed_compaction_does_not_let_later_rows_overwrite_the_snapshot() {
    use tasty_utils::local_path::LocalPathExt as _;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join_local("swap");
    std::fs::create_dir(&folder).unwrap();
    let mut disk = DiskScrollback::new_in(&folder, 1).unwrap();
    disk.push_lines(&(0..60).map(row).collect::<Vec<_>>())
        .unwrap();
    let read = |frozen: &crate::disk_scrollback::FrozenRecords| {
        let mut records = Vec::new();
        frozen.read_into(&mut records).unwrap();
        records
    };
    let frozen = disk.freeze().unwrap().expect("stored rows");
    let expected = read(&frozen);

    std::fs::rename(&folder, dir.path().join_local("moved")).unwrap();
    std::fs::write(&folder, b"not a folder").unwrap();
    disk.drop_front(60, 16);
    assert_eq!(disk.line_count(), 0);
    disk.push_lines(&(1000..1060).map(row).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(disk.line_count(), 60);
    assert!(read(&frozen) == expected, "the snapshot reads later rows");
}

/// The rows are shared, so taking a snapshot does not copy their text.
#[test]
fn a_snapshot_shares_the_stored_rows() {
    let mut terminal = Terminal::new_detached(20, 4);
    terminal.inject_scrollback((0..10).map(row).collect());
    let first = terminal.history_snapshot();
    let second = terminal.history_snapshot();
    for index in 0..10 {
        assert!(std::sync::Arc::ptr_eq(
            &first.lines[index],
            &second.lines[index]
        ));
    }
}

#[test]
fn a_loop_thread_may_take_a_snapshot_but_not_serialize_it() {
    let terminal = terminal(u32::MAX - 825);
    let serialized = std::thread::spawn(move || {
        tasty_utils::loop_thread::mark();
        let snapshot = terminal.history_snapshot();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bytes(&snapshot))).is_ok()
    })
    .join()
    .expect("taking a snapshot must not be refused");
    assert_eq!(serialized, !cfg!(debug_assertions));
}
