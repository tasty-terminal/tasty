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

fn scan_cut(chunks: &[&[u8]]) -> Vec<(String, u64)> {
    let mut s = MarkerScanner::new(b"::tasty-report::");
    let mut out = Vec::new();
    for c in chunks {
        s.feed(c, |t, cut| out.push((t.to_string(), cut)));
    }
    s.finish(|t, cut| out.push((t.to_string(), cut)));
    out
}

fn scan(chunks: &[&[u8]]) -> Vec<String> {
    scan_cut(chunks).into_iter().map(|(t, _)| t).collect()
}

#[test]
fn only_whole_marker_lines_are_picked_from_stderr() {
    assert_eq!(
        scan(&[
            b"warn\n::tasty-report::one\r\n  ::tasty-report::indented\n::tasty-re",
            b"port::two"
        ]),
        ["one", "two"]
    );
    assert_eq!(scan(&[b"::tasty-report::\n"]), [""]);
    assert!(scan(&[b"no markers\nat all"]).is_empty());
}

#[test]
fn an_overlong_marker_line_keeps_its_head_and_the_next_line_still_counts() {
    let mut long = b"::tasty-report::".to_vec();
    long.extend(std::iter::repeat_n(b'x', MARKER_LINE_CAP * 2));
    long.extend_from_slice(b"\n::tasty-report::next\n");
    let got = scan(&[&long]);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].len(), MARKER_LINE_CAP - "::tasty-report::".len());
    assert_eq!(got[1], "next");
}

/// 줄 상한을 넘어 버린 바이트는 수로 넘어간다(줄 끝 `\r` 제외). 버린 것이 없는 줄은 0 이다.
#[test]
fn bytes_dropped_past_the_line_cap_are_counted() {
    let prefix = "::tasty-report::";
    let body = "a".repeat(70_000);
    let line = format!("{prefix}{body}\r\n{prefix}short\r\n");
    let got = scan_cut(&[line.as_bytes()]);
    let kept = MARKER_LINE_CAP - prefix.len();
    assert_eq!(got[0].0.len(), kept);
    assert_eq!(got[0].1, (body.len() - kept) as u64);
    assert_eq!(got[1], ("short".to_string(), 0));
}
