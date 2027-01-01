use super::*;
use crate::install_approval::{AuthResult, Origin, record};
use crate::package_files::PackageFiles;
use std::fs;
use std::io::{self, ErrorKind};

fn files(home: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dest = home.join_local("helper.exe");
    let tmp = home.join_local("new");
    fs::write(&dest, "old").unwrap();
    fs::write(&tmp, "new").unwrap();
    (tmp, dest, displaced::parking(home))
}

fn parked(parking: &Path) -> Vec<PathBuf> {
    fs::read_dir(parking)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

fn denied() -> io::Error {
    io::Error::new(ErrorKind::PermissionDenied, "locked")
}

#[test]
fn denied_replace_moves_the_old_file_before_publishing() {
    let home = tempfile::tempdir().unwrap();
    let (tmp, dest, parking) = files(home.path());
    displaced::publish_with(&tmp, &dest, &parking, true, |from, to| {
        if to.exists() {
            return Err(denied());
        }
        fs::rename(from, to)
    })
    .unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"new");
    let old = parked(&parking);
    assert_eq!(old.len(), 1);
    assert_eq!(fs::read(&old[0]).unwrap(), b"old");
}

#[test]
fn failed_retry_restores_the_old_file_or_reports_both_failures() {
    for restore in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let (tmp, dest, parking) = files(home.path());
        let error = displaced::publish_with(&tmp, &dest, &parking, true, |from, to| {
            if to.exists() {
                Err(denied())
            } else if from == tmp {
                Err(io::Error::other("retry failed"))
            } else if restore {
                fs::rename(from, to)
            } else {
                Err(io::Error::other("rollback failed"))
            }
        })
        .unwrap_err()
        .to_string();
        assert!(error.contains("retry failed"));
        assert_eq!(fs::read(&tmp).unwrap(), b"new");
        if restore {
            assert_eq!(fs::read(&dest).unwrap(), b"old");
            assert!(parked(&parking).is_empty());
        } else {
            let old = &parked(&parking)[0];
            assert_eq!(fs::read(old).unwrap(), b"old");
            assert!(error.contains("rollback failed"));
            assert!(error.contains(old.file_name().unwrap().to_str().unwrap()));
            assert!(!error.contains(home.path().to_str().unwrap()));
        }
    }
}

#[test]
fn unavailable_parking_preserves_the_first_error_and_destination() {
    let home = tempfile::tempdir().unwrap();
    let (tmp, dest, parking) = files(home.path());
    fs::write(&parking, "occupied").unwrap();
    let error =
        displaced::publish_with(&tmp, &dest, &parking, true, |_, _| Err(denied())).unwrap_err();
    assert_eq!(error.to_string(), "locked");
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert_eq!(fs::read(&parking).unwrap(), b"occupied");
}

#[test]
fn only_windows_permission_denials_can_displace_files() {
    let home = tempfile::tempdir().unwrap();
    let (tmp, dest, parking) = files(home.path());
    for (windows, kind) in [
        (true, ErrorKind::Other),
        (false, ErrorKind::PermissionDenied),
    ] {
        let error =
            displaced::publish_with(&tmp, &dest, &parking, windows, |_, _| Err(kind.into()))
                .unwrap_err();
        assert_eq!(error.kind(), kind);
        let error =
            displaced::remove_with(&dest, &parking, windows, |_| Err(kind.into())).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert!(!parking.exists());
    }
}

#[test]
fn denied_delete_is_retried_only_for_top_level_files() {
    let home = tempfile::tempdir().unwrap();
    let (_, dest, parking) = files(home.path());
    displaced::sweep(&parking);
    assert!(!parking.exists());
    displaced::remove_with(&dest, &parking, true, |_| Err(denied())).unwrap();
    assert!(!dest.exists());
    let old = &parked(&parking)[0];
    assert_eq!(fs::read(old).unwrap(), b"old");
    let sub = parking.join_local("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join_local("keep"), "keep").unwrap();
    let mut permissions = fs::metadata(old).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(old, permissions).unwrap();
    displaced::sweep(&parking);
    assert!(!old.exists());
    assert_eq!(fs::read(sub.join_local("keep")).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn links_cannot_redirect_parking_or_cleanup() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    let (_, dest, parking) = files(home.path());
    let other = home.path().join_local("other");
    fs::create_dir(&other).unwrap();
    let keep = other.join_local("keep");
    fs::write(&keep, "keep").unwrap();
    symlink(&other, &parking).unwrap();
    assert!(displaced::remove_with(&dest, &parking, true, |_| Err(denied())).is_err());
    displaced::sweep(&parking);
    fs::remove_file(&parking).unwrap();
    fs::create_dir(&parking).unwrap();
    let link = parking.join_local("link");
    symlink(&keep, &link).unwrap();
    assert!(displaced::remove_with(&link, &parking, true, |_| Err(denied())).is_err());
    displaced::sweep(&parking);
    assert!(link.is_symlink());
    assert_eq!(fs::read(&keep).unwrap(), b"keep");
}

#[test]
fn copy_failure_names_the_relative_file_and_keeps_the_error_kind() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join_local("plugin");
    fs::create_dir_all(root.join_local("sub")).unwrap();
    let error = copy_atomic(
        &home.path().join_local("missing"),
        &root.join_local("sub/name"),
        &DirWrite::new(&root, home.path()),
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(error.to_string().starts_with("sub/name: "), "{error}");
    assert!(!error.to_string().contains(home.path().to_str().unwrap()));
    assert_eq!(fs::read_dir(root.join_local("sub")).unwrap().count(), 0);
}

const ID: &str = "com.tasty.html";

fn fixture(home: &Path) -> (PathBuf, PathBuf) {
    let src = home.join_local("bundle").join_local(ID);
    let dest = home.join_local("plugins").join_local(ID);
    for (dir, version) in [(&src, "2.0.0"), (&dest, "1.0.0")] {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join_local("tasty-plugin.toml"),
            format!(
                "manifest_version=1\nid='{ID}'\nname='test'\nversion='{version}'\napi_version='1'\n[entry]\ntype='process'\ncommand='helper.exe'\n"
            ),
        )
        .unwrap();
    }
    fs::write(src.join_local("helper.exe"), "new").unwrap();
    (src, dest)
}

fn approved_overwrite(home: &Path) -> (file_upgrade::Write, PluginsConfig) {
    use file_upgrade::{Approval, Entry};
    let plan = file_upgrade::prepare_for(
        home.join_local("plugins"),
        Some(home.join_local("bundle")),
        PluginsConfig::load_from(home.join_local("plugins.toml")),
        (false, &[], false),
        Approval {
            required: true,
            origin: Origin::Host,
            report: |_: &[String]| true,
            authorize: |request: crate::install_approval::Request| {
                request.finish(AuthResult::Approved)
            },
        },
    )
    .unwrap();
    let write = plan
        .entries
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Write(write) if write.id == ID => Some(write),
            _ => None,
        })
        .unwrap();
    assert!(write.stops_running());
    (write, plan.config)
}

fn check_execution(home: &Path, dest: &Path, write: file_upgrade::Write, config: PluginsConfig) {
    let written = file_upgrade::execute(write, config);
    assert!(
        matches!(written.item.action, BuiltinUpgradeAction::Upgraded { .. }),
        "{:?}",
        written.item
    );
    assert!(written.package.is_some());
    assert!(!written.uncertain);
    assert_eq!(record::check(home, dest, ID), record::Status::Approved);
}

#[test]
fn parked_files_do_not_change_approval_or_trigger_another_sync() {
    let home = tempfile::tempdir().unwrap();
    let (src, dest) = fixture(home.path());
    let (write, config) = approved_overwrite(home.path());
    let parking = displaced::parking(home.path());
    let old = dest.join_local("stale.exe");
    fs::write(&old, "old").unwrap();
    displaced::remove_with(&old, &parking, true, |_| Err(denied())).unwrap();
    check_execution(home.path(), &dest, write, config);
    assert_eq!(parked(&parking).len(), 1);
    assert_eq!(
        PackageFiles::capture(&src).unwrap(),
        PackageFiles::capture(&dest).unwrap()
    );
    assert!(!sync_probe::sync_would_touch(&src, &dest));
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};

    const MODE: &str = "DISPLACED_TEST_HELPER";

    #[test]
    fn wait_for_stdin() {
        if std::env::var_os(MODE).is_some() {
            io::stdout().write_all(b"helper ready\n").unwrap();
            io::stdout().flush().unwrap();
            let mut bytes = Vec::new();
            io::stdin().read_to_end(&mut bytes).unwrap();
        }
    }

    struct Helper(Child);

    impl Helper {
        fn start(home: &Path, path: &Path) -> Self {
            fs::copy(std::env::current_exe().unwrap(), path).unwrap();
            let child = Command::new(path)
                .current_dir(home)
                .env("TASTY_HOME", home)
                .env(MODE, "1")
                .args([
                    "--exact",
                    "builtin::displaced_tests::windows::wait_for_stdin",
                    "--nocapture",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut helper = Self(child);
            let output = BufReader::new(helper.0.stdout.as_mut().unwrap());
            assert!(
                output
                    .lines()
                    .any(|line| line.unwrap().contains("helper ready"))
            );
            helper
        }
    }

    impl Drop for Helper {
        fn drop(&mut self) {
            // Close only the pipe of this test's child, including on assertion failure.
            drop(self.0.stdin.take());
            let result = self.0.wait();
            if !std::thread::panicking() {
                assert!(result.unwrap().success());
            }
        }
    }

    fn with_running_helpers(operation: impl FnOnce(&Path, &Path, &Path)) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let (src, dest) = fixture(home);
        let parking = displaced::parking(home);
        let mut helpers = [
            Helper::start(home, &dest.join_local("helper.exe")),
            Helper::start(home, &dest.join_local("stale.exe")),
        ];
        operation(home, &src, &dest);
        assert_eq!(parked(&parking).len(), 2);
        displaced::sweep(&parking);
        assert_eq!(parked(&parking).len(), 2);
        for helper in &mut helpers {
            assert!(helper.0.try_wait().unwrap().is_none());
        }
        drop(helpers);
        displaced::sweep(&parking);
        assert!(parked(&parking).is_empty());
    }

    #[test]
    fn overwrite_replaces_and_prunes_running_executables() {
        with_running_helpers(|home, src, dest| {
            overwrite_builtin_dir(src, &DirWrite::new(dest, home)).unwrap();
            assert_eq!(fs::read(dest.join_local("helper.exe")).unwrap(), b"new");
            assert!(!dest.join_local("stale.exe").exists());
            assert_eq!(
                PackageFiles::capture(src).unwrap(),
                PackageFiles::capture(dest).unwrap()
            );
        });
    }

    #[test]
    fn approved_update_publishes_a_package_while_helpers_run() {
        with_running_helpers(|home, _, dest| {
            let (write, config) = approved_overwrite(home);
            check_execution(home, dest, write, config);
        });
    }

    #[test]
    fn removal_leaves_no_plugin_directory_while_helpers_run() {
        with_running_helpers(|home, _, dest| {
            displaced::remove_dir_all(dest, &displaced::parking(home)).unwrap();
            assert!(!dest.exists());
        });
    }
}
