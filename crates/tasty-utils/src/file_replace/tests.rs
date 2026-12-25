use super::*;

fn leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

#[test]
fn a_new_file_is_created_and_an_existing_one_is_replaced_without_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("config.toml");
    replace(&path, b"a = 1\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a = 1\n");
    replace(&path, b"a = 2\n").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a = 2\n");
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_failed_replace_keeps_the_original_and_removes_its_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("config.toml");
    fs::write(&path, b"original").unwrap();
    // 대상 이름이 디렉터리라 이름 바꾸기가 실패한다.
    let blocked = dir.path().join_local("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join_local("inside"), b"x").unwrap();
    assert!(replace(&blocked, b"new").is_err());
    assert!(blocked.is_dir());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn a_missing_directory_is_an_error_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("absent").join_local("config.toml");
    let error = replace(&path, b"x").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(!path.exists());
}

#[test]
fn a_new_destination_can_inherit_source_security_without_changing_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join_local("source");
    let target = dir.path().join_local("destination");
    fs::write(&source, b"source").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
    }
    replace_preserving(&target, b"destination", &source).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(fs::read(&target).unwrap(), b"destination");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let absent = dir.path().join_local("not-created");
    assert!(
        replace_preserving(
            &absent,
            b"private",
            &dir.path().join_local("missing-source")
        )
        .is_err()
    );
    assert!(!absent.exists());
    assert!(leftovers(dir.path()).is_empty());
}

#[test]
fn existing_destination_keeps_its_own_security_when_a_source_is_provided() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join_local("source");
    let target = dir.path().join_local("destination");
    fs::write(&source, b"source").unwrap();
    fs::write(&target, b"old").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    }
    replace_preserving(&target, b"new", &source).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(fs::read(&target).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(leftovers(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn the_existing_mode_is_kept_and_a_new_secret_starts_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("hooks.toml");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    replace(&path, b"new").unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let secret = dir.path().join_local("passkey");
    replace_with(
        &secret,
        b"secret",
        Options {
            new_mode: Some(0o600),
            sync: true,
        },
    )
    .unwrap();
    assert_eq!(
        fs::metadata(&secret).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[cfg(unix)]
#[test]
fn a_link_keeps_pointing_at_the_replaced_file_and_a_dangling_link_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let real_dir = dir.path().join_local("dotfiles");
    fs::create_dir(&real_dir).unwrap();
    let real = real_dir.join_local("config.toml");
    fs::write(&real, b"old").unwrap();
    let link = dir.path().join_local("config.toml");
    std::os::unix::fs::symlink("dotfiles/config.toml", &link).unwrap();

    replace(&link, b"new").unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&real).unwrap(), b"new");
    assert!(leftovers(&real_dir).is_empty());

    let dangling = dir.path().join_local("dangling.toml");
    std::os::unix::fs::symlink("dotfiles/absent.toml", &dangling).unwrap();
    let error = replace(&dangling, b"x").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(!real_dir.join_local("absent.toml").exists());
}

#[test]
fn the_lock_file_serializes_writers_across_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("remote-profiles.toml");
    let held = lock(&path).unwrap();
    replace(&path, b"first").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let other = path.clone();
    let waiter = std::thread::spawn(move || {
        let _second = lock(&other).unwrap();
        tx.send(()).unwrap();
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(100))
            .is_err(),
        "the second writer waits while the first holds the lock"
    );
    drop(held);
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .expect("the second writer gets the lock once it is released");
    waiter.join().unwrap();
}

#[test]
fn a_fingerprint_sees_content_changes_and_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("webhooks.toml");
    assert_eq!(Fingerprint::read(&path).unwrap(), Fingerprint::Missing);
    fs::write(&path, b"a").unwrap();
    let first = Fingerprint::read(&path).unwrap();
    assert_eq!(first, Fingerprint::of_bytes(b"a"));
    fs::write(&path, b"b").unwrap();
    assert_ne!(Fingerprint::read(&path).unwrap(), first);
}

#[cfg(unix)]
#[test]
fn an_existing_secret_is_private_before_any_payload_is_written() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("secret");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    replace_using(&path, Options::default(), |file| {
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
        assert_eq!(file.metadata()?.len(), 0);
        file.write_all(b"private new bytes")
    })
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"private new bytes");
}

#[cfg(unix)]
fn mode(file: &File) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    file.metadata().unwrap().permissions().mode() & 0o777
}

/// 넓은 권한이던 파일을 비밀로 바꾸면, 쓰기 전부터 0600이고 있던 파일을 열어 둔 쪽은 비밀을 보지 못한다.
#[cfg(unix)]
#[test]
fn a_wide_file_is_replaced_by_a_private_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("key.txt");
    let link = dir.path().join_local("link.txt");
    fs::write(&path, b"old").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut opened = File::open(&path).unwrap();
    replace_private_using(&link, |file| {
        assert_eq!((mode(file), file.metadata()?.len()), (0o600, 0));
        file.write_all(b"secret")?;
        assert_eq!(fs::read(&path)?, b"old");
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"secret");
    assert_eq!(mode(&File::open(&path).unwrap()), 0o600);
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    let mut seen = String::new();
    io::Read::read_to_string(&mut opened, &mut seen).unwrap();
    assert_eq!(seen, "old");
    assert!(leftovers(dir.path()).is_empty());

    replace_private(&dir.path().join_local("new.txt"), b"secret").unwrap();
    let new = File::open(dir.path().join_local("new.txt")).unwrap();
    assert_eq!(mode(&new), 0o600);
}

#[cfg(unix)]
#[test]
fn rename_does_not_bypass_existing_file_write_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("readonly");
    fs::write(&path, b"original").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let direct = OpenOptions::new().write(true).open(&path);
    // Privileged test runners can write read-only files; compare the actual prior access result.
    if direct.is_err() {
        assert_eq!(
            replace(&path, b"new").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(leftovers(dir.path()).is_empty());
    } else {
        replace(&path, b"new").unwrap();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn owner_group_extended_attributes_and_acl_survive_before_and_after_writing() {
    use rustix::fs::{XattrFlags, fgetxattr, fsetxattr};
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("controlled");
    fs::write(&path, b"old").unwrap();
    let source = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let before = source.metadata().unwrap();
    fsetxattr(&source, "user.test", b"kept", XattrFlags::empty()).unwrap();
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, permissions, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 0, before.uid() + 1),
        (4, 0, u32::MAX),
        (16, 0, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    fsetxattr(
        &source,
        "system.posix_acl_access",
        &acl,
        XattrFlags::empty(),
    )
    .unwrap();
    let check = |file: &File| {
        let meta = file.metadata().unwrap();
        assert_eq!((meta.uid(), meta.gid()), (before.uid(), before.gid()));
        let mut value = vec![0u8; acl.len()];
        let len = fgetxattr(file, "system.posix_acl_access", value.as_mut_slice()).unwrap();
        assert_eq!(&value[..len], acl.as_slice());
        let len = fgetxattr(file, "user.test", value.as_mut_slice()).unwrap();
        assert_eq!(&value[..len], b"kept");
    };
    replace_using(&path, Options::default(), |file| {
        check(file);
        assert_eq!(file.metadata()?.len(), 0);
        file.write_all(b"new")
    })
    .unwrap();
    check(&File::open(&path).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"new");
    let destination = dir.path().join_local("new-destination");
    let source = Some(path.as_path());
    replace_using_source(&destination, Options::default(), source, false, |file| {
        check(file);
        assert_eq!(file.metadata()?.len(), 0);
        file.write_all(b"copy")
    })
    .unwrap();
    check(&File::open(&destination).unwrap());
    assert_eq!(fs::read(&destination).unwrap(), b"copy");
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

#[cfg(windows)]
#[test]
fn a_windows_readonly_target_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("readonly");
    fs::write(&path, b"original").unwrap();
    let original_permission = fs::metadata(&path).unwrap().permissions();
    let mut permission = original_permission.clone();
    permission.set_readonly(true);
    fs::set_permissions(&path, permission).unwrap();
    assert!(replace(&path, b"new").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    fs::set_permissions(&path, original_permission).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn macos_custom_acl_and_extended_attribute_survive_replacement() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("controlled");
    fs::write(&path, b"old").unwrap();
    let identity = Command::new("id").arg("-un").output().unwrap();
    assert!(identity.status.success());
    let user = String::from_utf8(identity.stdout).unwrap();
    let entry = format!(
        "user:{} allow read,write,readattr,writeattr,readextattr,writeextattr,readsecurity",
        user.trim()
    );
    assert!(
        Command::new("chmod")
            .args(["+a", &entry])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("xattr")
            .args(["-w", "user.test", "kept"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let acl = |path: &Path| {
        let output = Command::new("ls").arg("-le").arg(path).output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let before = acl(&path);
    assert!(!before.is_empty());
    replace(&path, b"new").unwrap();
    assert_eq!(acl(&path), before);
    let output = Command::new("xattr")
        .args(["-p", "user.test"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "kept");
}

#[test]
fn nonblocking_participant_lock_uses_the_blocking_namespace_and_releases_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("settings.toml");
    // Other parallel tests spawn OS commands: inherited descriptors can briefly retain a
    // released lock until exec. Only this test's post-release observation retries; the product
    // try_lock and the held-lock cleanup test must still return after a single attempt.
    let acquire_released = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut result = None;
        // 잠금 획득이 곧 기다리는 결과다. 기한 뒤 마지막 시도도 같은 획득이라 판정을 바꾸지 않는다.
        assert!(
            crate::test_wait::holds_by_every(deadline, std::time::Duration::ZERO, |_| {
                result = try_lock(&path).unwrap();
                result.is_some()
            }),
            "released lock stayed held"
        );
        result
    };
    let held = lock(&path).unwrap();
    assert!(try_lock(&path).unwrap().is_none());
    drop(held);
    let acquired = acquire_released().expect("released participant lock");
    assert!(try_lock(&path).unwrap().is_none());
    drop(acquired);
    assert!(acquire_released().is_some());
    let bad = dir.path().join_local("missing/child.toml");
    assert!(try_lock(&bad).is_err(), "path errors are not contention");
}

/// A concurrent fork keeps a copy of the open file description until exec.
#[cfg(unix)]
#[test]
fn dropping_the_writer_releases_the_lock_even_with_a_duplicate_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("tasty.port");
    let writer = lock(&path).unwrap();
    let inherited = writer._file.try_clone().unwrap();
    assert!(try_lock(&path).unwrap().is_none());
    drop(writer);
    let next = try_lock(&path)
        .unwrap()
        .expect("the writer has released the lock");
    drop(inherited);
    assert!(try_lock(&path).unwrap().is_none());
    drop(next);
    assert!(try_lock(&path).unwrap().is_some());
}

#[test]
fn a_new_file_is_published_once_and_never_over_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("document.toml");
    create_new(&path, b"first", Access::Folder).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"first");
    let error = create_new(&path, b"second", Access::Folder).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"first");
    assert!(leftovers(dir.path()).is_empty());
}

/// 임시 파일을 쓰는 동안, 곧 존재 검사로는 잡을 수 없는 때에 같은 이름이 생긴다.
#[test]
fn a_file_that_appears_while_writing_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("document.toml");
    let write = |file: &mut File| {
        fs::write(&path, b"other").unwrap();
        file.write_all(b"mine")
    };
    let error = new_file::create_with(&path, Access::Owner, write, new_file::publish).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"other");
    assert!(leftovers(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_new_private_file_is_readable_by_its_owner_only_and_a_link_holds_its_name() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("record.json");
    create_new(&path, b"private", Access::Owner).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let dangling = dir.path().join_local("dangling");
    std::os::unix::fs::symlink("absent", &dangling).unwrap();
    let error = create_new(&dangling, b"x", Access::Folder).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert!(!dir.path().join_local("absent").exists());
}

#[cfg(unix)]
#[test]
fn the_link_fallback_also_refuses_an_existing_name() {
    let dir = tempfile::tempdir().unwrap();
    let (temp, path) = (dir.path().join_local("temp"), dir.path().join_local("name"));
    fs::write(&temp, b"mine").unwrap();
    fs::write(&path, b"other").unwrap();
    let error = new_file::link_then_unlink(&temp, &path).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"other");
    fs::remove_file(&path).unwrap();
    new_file::link_then_unlink(&temp, &path).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(!temp.exists());
}

/// 배타적 rename과 링크가 모두 지원되지 않는 파일 시스템.
#[cfg(unix)]
fn publish_unsupported(_temp: &Path, _path: &Path) -> io::Result<new_file::Published> {
    use rustix::io::Errno;
    new_file::publish_by(
        || Err(Errno::NOTSUP.into()),
        || Err(Errno::OPNOTSUPP.into()),
    )
}

#[cfg(unix)]
#[test]
fn without_any_exclusive_publish_the_file_is_written_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("document.toml");
    let write = |file: &mut File| write_temp(file, b"mine", true);
    new_file::create_or_in_place_with(&path, Access::Folder, write, publish_unsupported).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(leftovers(dir.path()).is_empty());

    let write = |file: &mut File| write_temp(file, b"second", true);
    let error =
        new_file::create_or_in_place_with(&path, Access::Folder, write, publish_unsupported)
            .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert!(leftovers(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_failed_write_in_place_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("document.toml");
    // 임시 파일에는 다 쓰고, 대상에는 일부만 쓴 뒤 실패한다.
    let write = |file: &mut File| {
        file.write_all(b"part")?;
        if path.exists() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    };
    let error =
        new_file::create_or_in_place_with(&path, Access::Folder, write, publish_unsupported)
            .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// 비밀은 이름을 붙이는 연산이 없는 파일 시스템에서도 만들 때부터 소유자만 읽는다.
#[cfg(unix)]
#[test]
fn a_private_file_written_in_place_starts_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("secret.txt");
    let write = |file: &mut File| {
        assert_eq!((mode(file), file.metadata()?.len()), (0o600, 0));
        write_temp(file, b"mine", true)
    };
    let owner = Access::Owner;
    new_file::create_or_in_place_with(&path, owner, write, publish_unsupported).unwrap();
    assert_eq!(mode(&File::open(&path).unwrap()), 0o600);
    assert_eq!(fs::read(&path).unwrap(), b"mine");
}

/// 덜 쓴 파일을 허용하지 않는 쪽은 미지원을 그대로 받고 아무 파일도 남기지 않는다.
#[cfg(unix)]
#[test]
fn without_permission_to_write_in_place_nothing_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("record.json");
    let write = |file: &mut File| write_temp(file, b"mine", true);
    let result = new_file::create_with(&path, Access::Owner, write, publish_unsupported).unwrap();
    assert!(matches!(result, new_file::Published::Unsupported(_)));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn only_errors_that_mean_unsupported_move_on_to_the_next_operation() {
    use new_file::{Published, publish_by};
    use rustix::io::Errno;
    let unsupported = |errno: Errno| {
        let result = publish_by(|| Err(Errno::INVAL.into()), || Err(errno.into()));
        matches!(result, Ok(Published::Unsupported(_)))
    };
    assert!(unsupported(Errno::NOTSUP));
    assert!(unsupported(Errno::OPNOTSUPP));
    let linux = cfg!(any(target_os = "linux", target_os = "android"));
    assert_eq!(unsupported(Errno::PERM), linux);
    assert_eq!(unsupported(Errno::NOSYS), linux);
    for errno in [Errno::EXIST, Errno::ACCESS, Errno::NOSPC, Errno::ROFS] {
        assert!(!unsupported(errno));
        let result = publish_by(|| Err(errno.into()), || panic!("the rename was refused"));
        assert_eq!(
            result.unwrap_err().raw_os_error(),
            Some(errno.raw_os_error())
        );
    }
}

#[cfg(windows)]
#[test]
fn a_new_file_is_published_under_a_path_longer_than_max_path() {
    let dir = tempfile::tempdir().unwrap();
    let folder = (0..6).fold(dir.path().to_path_buf(), |folder, _| {
        folder.join_local("d".repeat(60))
    });
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join_local("document.toml");
    create_new(&path, b"first", Access::Folder).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"first");
    let error = create_new_or_in_place(&path, b"second", Access::Folder).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"first");
    assert!(leftovers(&folder).is_empty());
}

#[cfg(windows)]
#[test]
fn a_new_file_is_published_through_the_parent_of_a_long_folder() {
    let dir = tempfile::tempdir().unwrap();
    let parent = (0..5).fold(dir.path().to_path_buf(), |folder, _| {
        folder.join_local("d".repeat(60))
    });
    let folder = parent.join_local("sub");
    fs::create_dir_all(&folder).unwrap();
    for access in [Access::Folder, Access::Owner] {
        let name = format!("{access:?}.toml");
        // `..`을 정리하지 않은 채로 넘긴다.
        let path = PathBuf::from(format!(r"{}\..\{name}", folder.display()));
        create_new(&path, b"first", access).unwrap();
        assert_eq!(fs::read(parent.join_local(&name)).unwrap(), b"first");
    }
    assert!(leftovers(&parent).is_empty());
}

#[cfg(windows)]
#[test]
fn a_verbatim_name_ending_in_a_dot_is_published_under_that_name() {
    let dir = tempfile::tempdir().unwrap();
    let folder = crate::path_resolve::canonical_native(dir.path()).unwrap();
    let path = PathBuf::from(format!(r"{}\name.", folder.display()));
    create_new(&path, b"first", Access::Folder).unwrap();
    let names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["name."]);
    fs::remove_file(&path).unwrap();
}

#[cfg(windows)]
#[test]
fn a_new_private_file_has_an_owner_only_dacl_even_in_an_open_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join_local("record.json");
    create_new(&path, b"private", Access::Owner).unwrap();
    let file = crate::windows_private_file::open_without_following(&path).unwrap();
    assert!(crate::windows_private_file::is_owned_and_private(&file).unwrap());
}

#[cfg(unix)]
#[test]
fn linked_names_share_the_lock_target_of_the_real_file() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join_local("real.toml");
    let link = dir.path().join_local("link.toml");
    std::os::unix::fs::symlink("real.toml", &link).unwrap();
    fs::write(&real, b"").unwrap();
    assert_eq!(lock_target(&link).unwrap(), lock_target(&real).unwrap());
    let other = dir.path().join_local("other.toml");
    assert_ne!(lock_target(&other).unwrap(), lock_target(&real).unwrap());
    assert!(!dir.path().join_local("real.toml.lock").exists());
}
