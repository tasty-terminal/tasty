use super::*;
use std::fs;

// Parallel OS-command fixtures can temporarily inherit lock descriptors until exec.
// This post-release positive observation may retry; held-lock/stale-generation calls never do.
fn cleanup_after_release(publication: &PortFilePublication) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    tasty_utils::test_wait::holds_by(deadline, || publication.cleanup_if_owned().unwrap())
}

#[test]
fn publication_is_complete_before_return_and_cleanup_preserves_a_foreign_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let publication = publish_port_file_to(4242, Some(&path)).unwrap();
    assert_eq!(
        read_port_file_from(Some(path.to_str().unwrap())).unwrap(),
        4242
    );
    fs::write(&path, b"4243").unwrap();
    assert!(!publication.cleanup_if_owned().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"4243");
    let publication = publish_port_file_to(4244, Some(&path)).unwrap();
    assert!(cleanup_after_release(&publication));
    assert!(!publication.cleanup_if_owned().unwrap());
    assert!(!path.exists());
}

#[test]
fn nonregular_target_and_failed_parent_creation_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("directory.port");
    fs::create_dir(&path).unwrap();
    assert!(publish_port_file_to(4242, Some(&path)).is_err());
    let parent = dir.path().join_local("file");
    fs::write(&parent, b"original").unwrap();
    assert!(write_port_file_to(4242, Some(&parent.join_local("tasty.port"))).is_err());
    assert_eq!(fs::read(parent).unwrap(), b"original");
    assert!(
        fs::read_dir(dir.path()).unwrap().all(|x| !x
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}

#[cfg(unix)]
#[test]
fn owner_permissions_readonly_unreadable_and_live_symlink_are_preserved() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join_local("actual");
    write_port_file_to(4242, Some(&target)).unwrap();
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.path().join_local("tasty.port");
    symlink("actual", &link).unwrap();
    write_port_file_to(4243, Some(&link)).unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&target).unwrap(), b"4243");
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o640
    );
    fs::set_permissions(&target, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(write_port_file_to(4244, Some(&link)).is_err());
    fs::set_permissions(&target, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(write_port_file_to(4244, Some(&link)).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"4243");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&target).unwrap();
    assert!(write_port_file_to(4244, Some(&link)).is_err());
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn edit_after_observation_does_not_get_overwritten() {
    use tasty_utils::file_replace::{self, Fingerprint};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    fs::write(&path, b"4242").unwrap();
    let target = file_replace::resolve_link(&path).unwrap();
    let observed = Fingerprint::read(&target).unwrap();
    fs::write(&path, b"4243").unwrap();
    let prepared = PreparedPublication {
        path: path.clone(),
        target,
        observed,
    };
    let mut ran = false;
    assert!(
        publish_observed(
            4244,
            prepared,
            RecordStep::Beside,
            || {
                ran = true;
                Ok(())
            },
            |()| {}
        )
        .is_err()
    );
    assert!(!ran, "nothing runs under a publication that was refused");
    assert_eq!(fs::read(path).unwrap(), b"4243");
}

#[test]
fn publication_generation_same_port_replacement_belongs_to_the_new_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let old = publish_port_file_to(4242, Some(&path)).unwrap();
    let new = publish_port_file_to(4242, Some(&path)).unwrap();
    assert!(
        !old.cleanup_if_owned().unwrap(),
        "old generation must not unlink new file"
    );
    assert_eq!(fs::read(&path).unwrap(), b"4242");
    assert!(cleanup_after_release(&new));
}

#[test]
fn publication_generation_cleanup_leaves_a_participant_locked_file_without_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let publication = publish_port_file_to(4242, Some(&path)).unwrap();
    let held = tasty_utils::file_replace::lock(&path).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let cleanup = std::thread::spawn(move || {
        let result = publication.cleanup_if_owned();
        tx.send(result).unwrap();
        publication
    });
    // Keep the lock held across the observation: a blocking cleanup cannot pass this test.
    let result = rx.recv_timeout(std::time::Duration::from_secs(2));
    drop(held);
    let publication = cleanup.join().unwrap();
    assert!(
        !result
            .expect("cleanup waited for participant lock")
            .unwrap()
    );
    assert_eq!(fs::read(&path).unwrap(), b"4242");
    assert!(cleanup_after_release(&publication));
}

#[test]
fn publication_generation_different_port_and_repeated_recreation_preserve_latest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let old = publish_port_file_to(4242, Some(&path)).unwrap();
    let different = publish_port_file_to(4243, Some(&path)).unwrap();
    assert!(!old.cleanup_if_owned().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"4243");
    assert!(cleanup_after_release(&different));
    for _ in 0..8 {
        let latest = publish_port_file_to(4242, Some(&path)).unwrap();
        assert!(!old.cleanup_if_owned().unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"4242");
        assert!(cleanup_after_release(&latest));
    }
}

#[test]
fn publication_generation_unknown_identity_never_deletes_even_matching_contents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let mut publication = publish_port_file_to(4242, Some(&path)).unwrap();
    publication.identity = None;
    assert!(!publication.cleanup_if_owned().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"4242");
}

#[cfg(unix)]
#[test]
fn publication_generation_live_symlink_keeps_new_publication_and_target_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join_local("actual");
    fs::write(&target, b"4241").unwrap();
    let path = dir.path().join_local("tasty.port");
    std::os::unix::fs::symlink("actual", &path).unwrap();
    let old = publish_port_file_to(4242, Some(&path)).unwrap();
    let latest = publish_port_file_to(4242, Some(&path)).unwrap();
    assert!(!old.cleanup_if_owned().unwrap());
    assert!(path.is_symlink());
    assert!(cleanup_after_release(&latest));
    assert!(!path.is_symlink());
    assert_eq!(fs::read(target).unwrap(), b"4242");
}

#[cfg(unix)]
#[test]
fn publication_generation_nonregular_replacement_is_preserved_without_opening_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let publication = publish_port_file_to(4242, Some(&path)).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let cleanup = std::thread::spawn(move || tx.send(publication.cleanup_if_owned()).unwrap());
    let result = rx.recv_timeout(std::time::Duration::from_secs(2));
    if result.is_err() {
        // Unblock a regressed FIFO reader so a failed assertion cannot leave an owned thread.
        let _writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    }
    cleanup.join().unwrap();
    assert!(
        !result
            .expect("cleanup opened a FIFO and waited for a peer")
            .unwrap()
    );
    use std::os::unix::fs::FileTypeExt;
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
}

/// Given 숫자 포트 파일이 옆의 기존 레코드 파일을 가리키는 링크, When 레코드를 게시하며 숫자 포트를
/// 게시하면, Then 두 게시 잠금이 같은 파일이라 기다리지 않고 레코드 단계 전에 오류로 끝난다.
#[cfg(unix)]
#[test]
fn a_port_file_leading_to_its_own_record_is_refused_before_the_record_lock() {
    use crate::connection_record::{InstanceIdentity, PublishedRecord, record_path_for};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let record = record_path_for(&path);
    let previous = PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 4241, &record)
        .expect("existing record");
    std::os::unix::fs::symlink(record.file_name().unwrap(), &path).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let link = path.clone();
    std::thread::spawn(move || {
        let ran = std::cell::Cell::new(false);
        let outcome = publish_port_file_with(
            4242,
            Some(&link),
            || {
                ran.set(true);
                PublishedRecord::publish(
                    InstanceIdentity::issue().unwrap(),
                    4242,
                    &record_path_for(&link),
                )
                .map_err(anyhow::Error::from)
            },
            |_| {},
        );
        tx.send((outcome.is_err(), ran.get()))
            .expect("the test waits for the outcome");
    });
    let (refused, ran) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the publication waited on its own lock");
    assert!(refused);
    assert!(!ran, "the record step ran under the colliding lock");
    previous.retire().unwrap();
}

/// Given 일반 숫자 포트 파일과 그 파일을 가리키는 링크인 옆 레코드 경로, When 레코드 잠금을 잡는 게시를
/// 하면, Then 레코드 잠금이 링크를 따라 숫자 파일의 잠금과 같으므로 기다리지 않고 레코드 단계 전에
/// 오류로 끝나며 숫자 파일은 그대로다.
#[cfg(unix)]
#[test]
fn a_record_leading_to_its_own_port_file_is_refused_before_the_record_lock() {
    use crate::connection_record::record_path_for;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    fs::write(&path, b"4241").unwrap();
    let record = record_path_for(&path);
    std::os::unix::fs::symlink(path.file_name().unwrap(), &record).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let port_path = path.clone();
    std::thread::spawn(move || {
        let ran = std::cell::Cell::new(false);
        let outcome = publish_port_file_with(
            4242,
            Some(&port_path),
            || {
                ran.set(true);
                tasty_utils::file_replace::lock(&record_path_for(&port_path))
                    .map_err(anyhow::Error::from)
            },
            |_| {},
        );
        tx.send((outcome.is_err(), ran.get()))
            .expect("the test waits for the outcome");
    });
    let (refused, ran) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the publication waited on its own lock");
    assert!(refused);
    assert!(!ran, "the record step ran under the colliding lock");
    assert_eq!(fs::read(&path).unwrap(), b"4241");
}

/// 실행 폴더에서 루트까지 `..`로 올라간 뒤 절대 경로 `path`로 내려가는 상대 경로. OS는 `..`를 실제 폴더
/// 기준으로 풀므로 실행 폴더의 실제 경로 깊이만큼 올라간다.
#[cfg(unix)]
fn relative_from_launch_dir(path: &Path) -> PathBuf {
    use tasty_utils::path_resolve::{LaunchDir, canonical, launch_dir};
    let LaunchDir::Known(launch) = launch_dir() else {
        panic!("the test needs a launch folder");
    };
    let depth = canonical(&launch).unwrap().components().count() - 1;
    let mut relative = PathBuf::new();
    for _ in 0..depth {
        relative.push("..");
    }
    relative.push(path.strip_prefix("/").unwrap());
    assert!(relative.is_relative());
    relative
}

/// Given 실행 폴더 기준 상대 경로의 숫자 포트 파일(옆 레코드 없음), When 레코드를 다루는 게시를 하면, Then
/// 충돌 검사가 상대 경로를 절대화해 비교하므로 거절하지 않고 레코드 단계를 거쳐 숫자를 쓴다.
#[cfg(unix)]
#[test]
fn a_relative_port_file_publishes_through_its_record_step() {
    let dir = tempfile::tempdir().unwrap();
    let path = tasty_utils::path_resolve::canonical(dir.path())
        .unwrap()
        .join_local("tasty.port");
    let relative = relative_from_launch_dir(&path);
    let ran = std::cell::Cell::new(false);
    publish_port_file_with(
        4242,
        Some(&relative),
        || {
            ran.set(true);
            anyhow::Ok(())
        },
        |()| {},
    )
    .expect("a relative port file publication");
    assert!(ran.get(), "the record step ran");
    assert_eq!(fs::read(&path).unwrap(), b"4242");
}

/// Given 일반 숫자 포트 파일과 그 파일을 가리키는 링크인 옆 레코드 경로를 실행 폴더 기준 상대 경로로 주고,
/// When 레코드 잠금을 잡는 게시를 하면, Then 상대 경로도 경로 유틸로 절대화해 같은 잠금으로 판정하므로
/// 기다리지 않고 레코드 단계 전에 오류로 끝난다.
#[cfg(unix)]
#[test]
fn a_relative_record_leading_to_its_own_port_file_is_refused_before_the_record_lock() {
    use crate::connection_record::record_path_for;
    let dir = tempfile::tempdir().unwrap();
    let path = tasty_utils::path_resolve::canonical(dir.path())
        .unwrap()
        .join_local("tasty.port");
    fs::write(&path, b"4241").unwrap();
    std::os::unix::fs::symlink(path.file_name().unwrap(), record_path_for(&path)).unwrap();
    let relative = relative_from_launch_dir(&path);
    assert_eq!(
        fs::read(&relative).unwrap(),
        b"4241",
        "the relative path reaches the file"
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let port_path = relative.clone();
    std::thread::spawn(move || {
        let ran = std::cell::Cell::new(false);
        let outcome = publish_port_file_with(
            4242,
            Some(&port_path),
            || {
                ran.set(true);
                tasty_utils::file_replace::lock(&record_path_for(&port_path))
                    .map_err(anyhow::Error::from)
            },
            |_| {},
        );
        tx.send((outcome.is_err(), ran.get()))
            .expect("the test waits for the outcome");
    });
    let (refused, ran) = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the relative publication waited on its own lock");
    assert!(refused);
    assert!(!ran, "the record step ran under the colliding lock");
    assert_eq!(fs::read(&path).unwrap(), b"4241");
}

/// Given 실행 폴더 `<tmp>\launch`, When 숫자 게시 대상을 실행 드라이브의 드라이브 상대 경로나 드라이브 없는
/// 루트 상대 경로로 주면, Then 같은 위치 판정은 그 값을 경로 유틸의 Windows 규칙으로 푼 자리(실행 폴더 아래,
/// 실행 드라이브 루트 아래)로 본다. 스레드 override는 유틸이 보는 실행 폴더만 바꾸므로 여기서는 판정만 본다.
/// 게시가 원문을 OS에 넘겨 여는 자리는 호스트가 실행 중 현재 폴더와 드라이브별 현재 폴더를 바꾸지 않는
/// 동안 이 판정과 같다.
#[cfg(windows)]
#[test]
fn a_drive_relative_or_rooted_port_file_is_judged_where_the_path_utility_resolves_it() {
    use tasty_utils::path_resolve::{LaunchDir, pop_launch_dir_override, push_launch_dir_override};
    struct Launch;
    impl Drop for Launch {
        fn drop(&mut self) {
            pop_launch_dir_override();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let launch = dir.path().join_local("launch");
    fs::create_dir(&launch).unwrap();
    let text = dir.path().to_str().expect("unicode tempdir");
    assert!(
        text.as_bytes()[1] == b':' && text.as_bytes()[2] == b'\\',
        "the temp folder is not a drive path: {text}"
    );
    let (drive, rest) = text.split_at(2);
    push_launch_dir_override(LaunchDir::Known(launch.clone()));
    let _launch = Launch;
    let drive_relative = PathBuf::from(format!("{drive}tasty.port"));
    let rooted = PathBuf::from(format!(r"{rest}\launch\tasty.port"));
    assert!(!drive_relative.is_absolute() && !rooted.is_absolute());
    let same = |a: &Path, b: &Path| same_publication_location(a, b).expect("a judged pair");
    assert!(same(&drive_relative, &launch.join_local("tasty.port")));
    assert!(same(&rooted, &launch.join_local("tasty.port")));
    assert!(same(&drive_relative, &rooted));
    assert!(!same(&drive_relative, &dir.path().join_local("tasty.port")));
    assert!(!same(&rooted, &dir.path().join_local("tasty.port")));
}

/// Given 같은 포트 파일 경로, When `publish_port_file_with`가 `before`(호스트의 레코드 게시)를 실행하는
/// 동안, Then 그 경로의 게시 잠금은 이미 잡혀 있어 다른 게시자가 끼어들 수 없고, 숫자는 그 뒤에 쓰인다.
#[test]
fn the_record_step_runs_under_the_port_publication_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let (publication, held) = publish_port_file_with(
        4242,
        Some(&path),
        || {
            let other = tasty_utils::file_replace::try_lock(&path).unwrap();
            let held = other.is_none();
            drop(other);
            Ok((held, path.exists()))
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(held, (true, false), "(lock held, port written yet)");
    assert_eq!(fs::read(&path).unwrap(), b"4242");
    assert!(cleanup_after_release(&publication));
    // 대조: 게시가 끝난 뒤에는 잠금이 풀려 있다.
    assert!(
        tasty_utils::file_replace::try_lock(&path)
            .unwrap()
            .is_some()
    );
}

/// Given 숫자 포트 파일을 바꿀 수 없는 경로(읽기 전용 파일), When `before`(호스트의 레코드 게시) 뒤
/// 숫자 쓰기가 실패하면, Then `undo`는 그 경로의 게시 잠금을 쥔 채 `before`의 결과를 받아 되돌린다.
/// 잠금을 놓은 뒤 되돌리면 그사이 게시한 다른 인스턴스의 레코드를 덮을 수 있다.
#[cfg(unix)]
#[test]
fn a_failed_numeric_write_is_undone_under_the_publication_lock() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    fs::write(&path, b"4241").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let undone = std::cell::Cell::new(None);
    let outcome = publish_port_file_with(
        4242,
        Some(&path),
        || Ok("record"),
        |done| {
            let other = tasty_utils::file_replace::try_lock(&path).unwrap();
            undone.set(Some((done, other.is_none())));
        },
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(outcome.is_err(), "the numeric write must fail");
    assert_eq!(undone.get(), Some(("record", true)), "(undone, lock held)");
    assert_eq!(fs::read(&path).unwrap(), b"4241");
}

/// Given 일반 숫자 포트 파일과 그 파일을 가리키는 링크인 옆 레코드 경로, When 레코드를 다루지 않는 숫자 전용
/// 게시를 하면, Then 레코드 잠금을 잡지 않으므로 거절하지 않고 숫자를 바꾼다.
#[cfg(unix)]
#[test]
fn a_numeric_only_publication_ignores_a_record_leading_to_its_port_file() {
    use crate::connection_record::record_path_for;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    fs::write(&path, b"4241").unwrap();
    std::os::unix::fs::symlink(path.file_name().unwrap(), record_path_for(&path)).unwrap();
    publish_port_file_to(4242, Some(&path)).expect("a numeric only publication");
    assert_eq!(fs::read(&path).unwrap(), b"4242");
    write_port_file_to(4243, Some(&path)).expect("a numeric only write");
    assert_eq!(fs::read(&path).unwrap(), b"4243");
}

#[test]
fn a_port_file_cannot_replace_the_device_key() {
    struct RestoreHome;
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            tasty_utils::path::pop_home_override();
        }
    }
    let root = tempfile::tempdir().unwrap();
    tasty_utils::path::push_home_override(root.path().to_owned());
    let _home = RestoreHome;
    let reserved = root.path().join_local(tasty_net_identity::DEVICE_KEY_FILE);
    assert!(publish_port_file_to(4242, Some(&reserved)).is_err());
    assert!(!reserved.exists());
    fs::write(&reserved, b"fixture").unwrap();
    let result = publish_port_file_with(
        4242,
        Some(&reserved),
        || -> Result<()> { panic!("the record must not be published") },
        |()| {},
    );
    assert!(result.is_err());
    #[cfg(unix)]
    {
        let alias = root.path().join_local("alias");
        std::os::unix::fs::symlink(&reserved, &alias).unwrap();
        assert!(publish_port_file_to(4242, Some(&alias)).is_err());
    }
    let other = root
        .path()
        .join_local("other")
        .join_local(tasty_net_identity::DEVICE_KEY_FILE);
    let publication = publish_port_file_to(4242, Some(&other)).unwrap();
    assert!(cleanup_after_release(&publication));
    assert_eq!(fs::read(&reserved).unwrap(), b"fixture");
}

#[test]
fn publication_and_lookup_use_the_same_launch_folder_and_literal_tilde() {
    use tasty_utils::path_resolve::{LaunchDir, pop_launch_dir_override, push_launch_dir_override};
    let dir = tempfile::tempdir().unwrap();
    push_launch_dir_override(LaunchDir::Known(dir.path().to_owned()));
    let arg = "~/custom.port";
    let path = resolve_port_file_path(Some(arg));
    let publication = publish_port_file_to(4321, Some(Path::new(arg)));
    let read = read_port_file_from(Some(arg));
    pop_launch_dir_override();
    let expected = dir.path().join_local("~").join_local("custom.port");
    assert_eq!(path.unwrap(), expected);
    assert_eq!(fs::read(&expected).unwrap(), b"4321");
    assert_eq!(read.unwrap(), 4321);
    assert!(cleanup_after_release(&publication.unwrap()));
}

#[cfg(windows)]
#[test]
fn msys_port_path_uses_its_own_drive_for_the_number_and_record() {
    let path = resolve_port_file_path(Some("/c/run/tasty.port")).unwrap();
    assert_eq!(path, Path::new(r"C:\run\tasty.port"));
    assert_eq!(
        crate::connection_record::record_path_for(&path),
        Path::new(r"C:\run\tasty.port.record-v2")
    );
}
