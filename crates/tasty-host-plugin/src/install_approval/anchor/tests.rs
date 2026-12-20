use super::*;
use tasty_utils::local_path::LocalPathExt as _;

fn hex_of(byte: u8) -> String {
    hex::encode([byte; 32])
}

#[test]
fn a_scope_is_stable_for_one_folder_and_distinct_across_folders_and_plugins() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let scope_of = |home: &Path, id: &str| scope(home, id).unwrap();
    let first = scope_of(home.path(), "org.example.a");
    assert!(is_hex(&first));
    assert_eq!(
        first,
        scope_of(&home.path().join_local("."), "org.example.a")
    );
    assert_ne!(first, scope_of(home.path(), "org.example.b"));
    assert_ne!(first, scope_of(other.path(), "org.example.a"));
    assert!(scope(&home.path().join_local("missing"), "org.example.a").is_err());
}

#[test]
fn only_64_lowercase_hex_digits_are_accepted_as_names() {
    assert!(is_hex(&hex_of(0xab)));
    for bad in ["", "-", &"A".repeat(64), &"a".repeat(63), &"g".repeat(64)] {
        assert!(!is_hex(bad), "{bad}");
    }
    assert!(!is_hex(&format!("{}/", "a".repeat(63))));
}

#[cfg(unix)]
mod unix_store {
    use super::super::unix::{SCRIPT, arguments, lookup_in};
    use super::super::{Change, Lookup};
    use super::hex_of;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use tasty_utils::local_path::LocalPathExt as _;

    /// Run the privileged script with this user's own rights against a private folder.
    fn apply(base: &Path, changes: &[Change]) -> bool {
        std::process::Command::new("/bin/sh")
            .args(arguments(base, changes))
            .status()
            .unwrap()
            .success()
    }

    struct Store {
        _root: tempfile::TempDir,
        base: PathBuf,
        owner: u32,
    }
    fn store() -> Store {
        let root = tempfile::tempdir().unwrap();
        // The parent of the base folder is checked too, so it gets the script's own mode.
        let parent = root.path().join_local("tasty");
        std::fs::create_dir(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let owner = std::fs::metadata(&parent).unwrap().uid();
        Store {
            base: parent.join_local("plugin-approvals"),
            _root: root,
            owner,
        }
    }

    #[test]
    fn the_script_sets_replaces_and_clears_anchors() {
        let s = store();
        let (a, b) = (hex_of(1), hex_of(2));
        let look = |scope: &str| lookup_in(&s.base, s.owner, scope);
        assert_eq!(look(&a), Lookup::Absent);
        assert!(apply(
            &s.base,
            &[
                Change::set(a.clone(), hex_of(0x10)),
                Change::set(b.clone(), hex_of(0x20)),
            ]
        ));
        assert_eq!(look(&a), Lookup::Present(hex_of(0x10)));
        assert_eq!(look(&b), Lookup::Present(hex_of(0x20)));
        // A newer approval leaves no trace of the previous one.
        assert!(apply(&s.base, &[Change::set(a.clone(), hex_of(0x11))]));
        assert_eq!(look(&a), Lookup::Present(hex_of(0x11)));
        assert!(!s.base.join_local(&a).join_local(hex_of(0x10)).exists());
        assert!(apply(&s.base, &[Change::clear(a.clone())]));
        assert_eq!(look(&a), Lookup::Absent);
        assert_eq!(look(&b), Lookup::Present(hex_of(0x20)));
        // Clearing what is not there succeeds.
        assert!(apply(&s.base, &[Change::clear(a)]));
    }

    #[test]
    fn the_script_carries_through_a_second_shell_in_single_quotes() {
        assert!(!SCRIPT.contains('\''));
        let s = store();
        let scope = hex_of(3);
        let line = format!(
            "/bin/sh -c '{SCRIPT}' name '{}' {scope} {}",
            s.base.display(),
            hex_of(4)
        );
        assert!(
            std::process::Command::new("/bin/sh")
                .args(["-c", &line])
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(
            lookup_in(&s.base, s.owner, &scope),
            Lookup::Present(hex_of(4))
        );
    }

    #[test]
    fn an_entry_somebody_else_could_have_written_is_not_trusted() {
        let s = store();
        let scope = hex_of(5);
        assert!(apply(&s.base, &[Change::set(scope.clone(), hex_of(6))]));
        // Another owner: what a user-created copy of the store looks like to the real check.
        assert_eq!(
            lookup_in(&s.base, s.owner.wrapping_add(1), &scope),
            Lookup::Untrusted
        );
        let entry = s.base.join_local(&scope);
        for dir in [
            entry.join_local(hex_of(6)),
            entry.clone(),
            s.base.clone(),
            s.base.parent().unwrap().to_owned(),
        ] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
            assert_eq!(
                lookup_in(&s.base, s.owner, &scope),
                Lookup::Untrusted,
                "{}",
                dir.display()
            );
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            lookup_in(&s.base, s.owner, &scope),
            Lookup::Present(hex_of(6))
        );
    }

    #[test]
    fn links_extra_entries_and_foreign_names_are_not_trusted() {
        let s = store();
        let scope = hex_of(7);
        assert!(apply(&s.base, &[Change::set(scope.clone(), hex_of(8))]));
        let entry = s.base.join_local(&scope);
        std::fs::create_dir(entry.join_local(hex_of(9))).unwrap();
        assert_eq!(lookup_in(&s.base, s.owner, &scope), Lookup::Untrusted);
        std::fs::remove_dir(entry.join_local(hex_of(9))).unwrap();

        std::fs::remove_dir(entry.join_local(hex_of(8))).unwrap();
        std::fs::write(entry.join_local(hex_of(8)), "").unwrap();
        assert_eq!(lookup_in(&s.base, s.owner, &scope), Lookup::Untrusted);
        std::fs::remove_file(entry.join_local(hex_of(8))).unwrap();
        std::fs::create_dir(entry.join_local("note")).unwrap();
        assert_eq!(lookup_in(&s.base, s.owner, &scope), Lookup::Untrusted);

        // A link in place of the entry never leads the check elsewhere.
        let linked = hex_of(10);
        let elsewhere = s.base.parent().unwrap().join_local("elsewhere");
        std::fs::create_dir_all(elsewhere.join_local(hex_of(11))).unwrap();
        std::os::unix::fs::symlink(&elsewhere, s.base.join_local(&linked)).unwrap();
        assert_eq!(lookup_in(&s.base, s.owner, &linked), Lookup::Untrusted);
        assert_eq!(lookup_in(&s.base, s.owner, "../x"), Lookup::Untrusted);
    }
}

#[cfg(windows)]
#[test]
fn the_elevated_command_names_reg_by_its_full_path_and_stays_within_the_limit() {
    use super::windows::{KEY, parameters};
    let change = |n: u8| Change::set(hex_of(n), hex_of(n.wrapping_add(100)));
    let one = parameters(
        r"C:\Windows\System32",
        &[change(1), Change::clear(hex_of(2))],
    )
    .unwrap();
    assert!(one.starts_with("/d /s /c \""));
    assert_eq!(
        one.matches(r#""C:\Windows\System32\reg.exe" add"#).count(),
        2
    );
    assert!(one.contains(&format!(
        r#""HKLM\{KEY}" /v {} /t REG_SZ /d {} /f"#,
        hex_of(1),
        hex_of(101)
    )));
    assert!(one.contains(&format!("/v {} /t REG_SZ /d - /f", hex_of(2))));
    let many: Vec<_> = (0..64).map(change).collect();
    assert!(parameters(r"C:\Windows\System32", &many).is_err());
}
