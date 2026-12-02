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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("directory.port");
    fs::create_dir(&path).unwrap();
    assert!(publish_port_file_to(4242, Some(&path)).is_err());
    let parent = dir.path().join("file");
    fs::write(&parent, b"original").unwrap();
    assert!(write_port_file_to(4242, Some(&parent.join("tasty.port"))).is_err());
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
    let target = dir.path().join("actual");
    write_port_file_to(4242, Some(&target)).unwrap();
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
    let mut publication = publish_port_file_to(4242, Some(&path)).unwrap();
    publication.identity = None;
    assert!(!publication.cleanup_if_owned().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"4242");
}

#[cfg(unix)]
#[test]
fn publication_generation_live_symlink_keeps_new_publication_and_target_file() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("actual");
    fs::write(&target, b"4241").unwrap();
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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

/// Given 같은 포트 파일 경로, When `publish_port_file_with`가 `before`(호스트의 레코드 게시)를 실행하는
/// 동안, Then 그 경로의 게시 잠금은 이미 잡혀 있어 다른 게시자가 끼어들 수 없고, 숫자는 그 뒤에 쓰인다.
#[test]
fn the_record_step_runs_under_the_port_publication_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasty.port");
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
    let path = dir.path().join("tasty.port");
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
