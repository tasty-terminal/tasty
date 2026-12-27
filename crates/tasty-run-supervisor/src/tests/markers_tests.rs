use super::*;
use tasty_utils::local_path::LocalPathExt as _;

#[test]
fn a_full_spool_counts_the_lines_it_leaves_out() {
    let root = tempfile::tempdir().expect("root");
    let path = root.path().join_local("markers.jsonl");
    let mut spool = MarkerSpool::new(File::create(&path));
    // NUL 하나는 JSON 에서 여섯 바이트다. 파일에 쓰는 길이로 상한을 센다.
    let wide = "\0".repeat(MARKER_SPOOL_CAP / 6 / 2);
    for text in ["first", &wide, &wide, "last"] {
        spool.push(text, 7);
    }
    assert_eq!(spool.finish(), (4, 2));
    assert!(std::fs::metadata(&path).expect("file").len() <= MARKER_SPOOL_CAP as u64);
    let kept = read_after(&path, 0).expect("read");
    let seqs: Vec<_> = kept.iter().map(|r| (r.seq, r.cut_before)).collect();
    assert_eq!(seqs, [(1, 7), (2, 7)]);
    assert_eq!(kept[0].text, "first");
}

#[test]
fn reading_after_a_cursor_repeats_and_skips_a_half_written_line() {
    let root = tempfile::tempdir().expect("root");
    let path = root.path().join_local("markers.jsonl");
    assert_eq!(read_after(&path, 0).expect("no file yet"), []);
    let mut spool = MarkerSpool::new(File::create(&path));
    for text in ["a", "b\nc", "d"] {
        spool.push(text, 0);
    }
    assert_eq!(spool.finish(), (3, 0));
    let mut bytes = std::fs::read(&path).expect("bytes");
    bytes.extend_from_slice(br#"{"seq":4,"at_ms":0,"te"#);
    std::fs::write(&path, bytes).expect("half a line");
    let first = read_after(&path, 1).expect("read");
    let texts: Vec<_> = first.iter().map(|r| (r.seq, r.text.as_str())).collect();
    assert_eq!(texts, [(2, "b\nc"), (3, "d")]);
    assert_eq!(read_after(&path, 1).expect("again"), first);
}
