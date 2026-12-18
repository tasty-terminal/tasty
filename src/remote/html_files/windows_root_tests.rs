use super::super::Entry;
use super::*;
use std::{io::Read, path::PathBuf, process::Command};
use tasty_utils::local_path::LocalPathExt as _;

fn junction(link: &Path, target: &Path) {
    let output = Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success(), "junction: {:?}", output);
}
fn fixture(ancestor: bool) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let approved = dir.path().join_local("approved");
    let outside = dir.path().join_local("outside");
    let suffix = if ancestor { "sub" } else { "" };
    std::fs::create_dir_all(approved.join_local(suffix)).unwrap();
    std::fs::create_dir_all(outside.join_local(suffix)).unwrap();
    let source = approved.join_local(suffix).join_local("entry.html");
    std::fs::write(&source, b"approved entry").unwrap();
    std::fs::write(
        outside.join_local(suffix).join_local("entry.html"),
        vec![b'X'; 49152],
    )
    .unwrap();
    (dir, approved, outside, source)
}
#[test]
fn root_and_ancestor_redirect_before_pin_are_rejected() {
    for ancestor in [false, true] {
        let (dir, approved, outside, source) = fixture(ancestor);
        let canonical =
            tasty_utils::path_resolve::canonical_native(source.parent().unwrap()).unwrap();
        let held = dir.path().join_local("held");
        for _ in 0..3 {
            std::fs::rename(&approved, &held).unwrap();
            junction(&approved, &outside);
            assert!(Root::open(&canonical).is_err());
            std::fs::remove_dir(&approved).unwrap();
            std::fs::rename(&held, &approved).unwrap();
        }
        dir.close().unwrap();
    }
}
#[test]
fn original_root_survives_repeated_root_and_ancestor_redirects() {
    for ancestor in [false, true] {
        let (dir, approved, outside, source) = fixture(ancestor);
        let canonical =
            tasty_utils::path_resolve::canonical_native(source.parent().unwrap()).unwrap();
        let root = Root::open(&canonical).unwrap();
        let held = dir.path().join_local("held");
        for _ in 0..3 {
            let swapped = match std::fs::rename(&approved, &held) {
                Ok(()) => true,
                // Some Windows filesystems forbid renaming an ancestor of an open
                // directory. This is an observed additional boundary, not a successful swap.
                Err(e) if ancestor && matches!(e.raw_os_error(), Some(5 | 32)) => false,
                Err(e) => panic!("rename ancestor={ancestor}: {e}"),
            };
            if swapped {
                junction(&approved, &outside);
            }
            let mut file = root.open_file(Path::new("entry.html")).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"approved entry");
            assert_eq!(root.is_current(&canonical).unwrap_or(false), !swapped);
            drop(file);
            if swapped {
                std::fs::remove_dir(&approved).unwrap();
                std::fs::rename(&held, &approved).unwrap();
            }
            assert!(root.is_current(&canonical).unwrap());
        }
        drop(root);
        dir.close().unwrap();
    }
}
#[test]
fn relative_intermediate_junction_and_traversal_are_rejected() {
    let (dir, approved, outside, source) = fixture(false);
    let root =
        Root::open(&tasty_utils::path_resolve::canonical_native(source.parent().unwrap()).unwrap())
            .unwrap();
    let sub = approved.join_local("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join_local("entry.html"), b"inside").unwrap();
    let relative = Path::new(r"sub\entry.html");
    let mut control = root.open_file(relative).unwrap();
    let mut bytes = Vec::new();
    control.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"inside");
    drop(control);
    std::fs::remove_file(sub.join_local("entry.html")).unwrap();
    std::fs::remove_dir(&sub).unwrap();
    junction(&sub, &outside);
    assert!(root.open_file(relative).is_err());
    for path in [
        "",
        "../outside/entry.html",
        "C:\\entry.html",
        "\\entry.html",
    ] {
        assert!(root.open_file(Path::new(path)).is_err());
    }
    std::fs::remove_dir(approved.join_local("sub")).unwrap();
    drop(root);
    dir.close().unwrap();
}

#[test]
fn ordinary_root_replacement_does_not_reauthorize_a_new_identity() {
    let (dir, approved, _outside, source) = fixture(false);
    let canonical = tasty_utils::path_resolve::canonical_native(source.parent().unwrap()).unwrap();
    let root = Root::open(&canonical).unwrap();
    let held = dir.path().join_local("held");
    // Swap in the pin-to-file-open gap. Windows may refuse ancestor renames once a
    // descendant file is open, so do not rely on that additional OS restriction.
    std::fs::rename(&approved, &held).unwrap();
    std::fs::create_dir(&approved).unwrap();
    std::fs::write(&source, b"approved entry").unwrap();
    let file = root.open_file(Path::new("entry.html")).unwrap();
    let stamp = Stamp::of(&file).unwrap();
    let entry = Entry {
        file,
        stamp,
        root: canonical,
        source: source.clone(),
        authorized_root: std::sync::Arc::new(root),
    };
    assert!(!entry.authorized_root.is_current(&entry.root).unwrap());
    assert!(!entry.unchanged());
    let mut original = entry
        .authorized_root
        .open_file(Path::new("entry.html"))
        .unwrap();
    let mut bytes = Vec::new();
    original.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"approved entry");
    drop(original);
    std::fs::remove_file(&source).unwrap();
    std::fs::remove_dir(&approved).unwrap();
    drop(entry);
    std::fs::rename(&held, &approved).unwrap();
    assert!(Entry::open(&source).unwrap().unchanged());
    dir.close().unwrap();
}
