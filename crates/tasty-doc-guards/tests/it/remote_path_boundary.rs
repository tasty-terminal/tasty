//! Check only branches which must never use the client's OS to parse server paths.
use tasty_doc_guards::source_text::mask_non_code;

fn remote_code(fragment: &str) -> bool {
    let source: String = mask_non_code(fragment).split_whitespace().collect();
    ![
        "Path::new(",
        "PathBuf::",
        ".canonicalize(",
        ".exists(",
        ".is_dir(",
        ".is_file(",
        ".ancestors(",
        ".components(",
    ]
    .iter()
    .any(|item| source.replace("RemotePath::new(", "").contains(item))
}

#[test]
fn explorer_entries_and_drops_keep_remote_syntax() {
    let entry = include_str!("../../../../src/app/attach/attach_client/output/remote_entry.rs");
    let entry = entry
        .split_once("let path = match dir")
        .unwrap()
        .1
        .split_once("DirEntryInfo {")
        .unwrap()
        .0;
    assert!(remote_code(entry));
    assert!(entry.contains("RemotePath::new("));
    let drag = include_str!("../../../../src/adapters/ui/surface/explorer/view/drag.rs");
    let drag = drag
        .split_once("fn remote_verdict(")
        .unwrap()
        .1
        .split_once("fn blocked(")
        .unwrap()
        .0;
    assert!(remote_code(drag));
    assert!(drag.contains("RemotePath::new("));
}

#[test]
fn picker_keeps_native_operations_in_local_branches() {
    let src = include_str!("../../../../src/adapters/ui/popup/kinds/file_picker/paths.rs");
    let mut count = 0;
    for branch in src.split("if let Some(syntax) = syntax {").skip(1) {
        let remote = branch.split_once("} else {").unwrap().0;
        assert!(remote_code(remote));
        assert!(remote.contains("remote_path("));
        count += 1;
    }
    assert_eq!(count, 3);
}

#[test]
fn local_operators_cannot_be_reintroduced_even_with_whitespace() {
    assert!(!remote_code("std::path::Path :: new (dir).join(name)"));
    assert!(!remote_code("PathBuf::from(dir).parent()"));
    assert!(!remote_code("dir.exists()"));
    assert!(remote_code("RemotePath::new(syntax, raw).join(name)"));
}
