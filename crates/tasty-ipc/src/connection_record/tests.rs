use super::*;
use tasty_utils::local_path::LocalPathExt as _;

fn private_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn the_record_path_follows_its_port_file() {
    assert_eq!(
        record_path_for(Path::new("/h/.tasty/tasty.port")),
        PathBuf::from("/h/.tasty/tasty.port.record-v2")
    );
    assert_eq!(
        record_path_for(Path::new("/x/isolated")),
        PathBuf::from("/x/isolated.record-v2")
    );
    assert_eq!(record_file_name("tasty.port"), "tasty.port.record-v2");
}

#[test]
fn a_published_record_reads_back_and_retires() {
    let dir = private_dir();
    let path = record_path_for(&dir.path().join_local("tasty.port"));
    let identity = InstanceIdentity::issue().unwrap();
    let published = PublishedRecord::publish(identity.clone(), 4242, &path).unwrap();

    let read = read_record(&path).unwrap();
    assert_eq!(read.port, 4242);
    assert_eq!(read.token, *identity.token());
    assert_eq!(read.instance_id, identity.instance_id());

    assert_eq!(published.retire().unwrap(), RetireOutcome::Removed);
    assert!(matches!(
        read_record(&path),
        Err(RecordReadError::NotFound { .. })
    ));
}

/// 새 인스턴스가 같은 경로에 다시 게시하면 앞 인스턴스의 정리는 새 레코드를 지우지 않는다.
#[test]
fn retiring_an_old_publication_keeps_the_newer_record() {
    let dir = private_dir();
    let path = record_path_for(&dir.path().join_local("tasty.port"));
    let old = PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 4242, &path).unwrap();
    let newer = InstanceIdentity::issue().unwrap();
    let _kept = PublishedRecord::publish(newer.clone(), 4343, &path).unwrap();

    assert_eq!(old.retire().unwrap(), RetireOutcome::Replaced);
    let read = read_record(&path).unwrap();
    assert_eq!(read.port, 4343);
    assert_eq!(read.instance_id, newer.instance_id());
}

/// 발급마다 토큰은 새로 만들고, 인스턴스 ID는 이 프로세스의 것(`system.info`와 같은 값)이다.
#[test]
fn each_issue_gets_a_new_token_under_the_process_instance_id() {
    let a = InstanceIdentity::issue().unwrap();
    let b = InstanceIdentity::issue().unwrap();
    assert_ne!(a.token(), b.token());
    assert_eq!(a.instance_id(), crate::instance::instance_id());
    assert_eq!(a.instance_id(), b.instance_id());
}

/// 숫자 포트만 있는 파일은 레코드가 아니다.
#[test]
fn a_bare_port_is_not_a_record() {
    let dir = private_dir();
    let path = dir.path().join_local("tasty.port.record-v2");
    write_private(&path, b"4242\n");
    assert!(matches!(
        read_record(&path),
        Err(RecordReadError::Invalid { .. })
    ));
}

/// 레코드를 다루는 값의 Debug·Display와 읽기 오류에 토큰 hex가 없다.
#[test]
fn the_token_stays_out_of_debug_and_errors() {
    let dir = private_dir();
    let path = record_path_for(&dir.path().join_local("tasty.port"));
    let identity = InstanceIdentity::issue().unwrap();
    let hex = identity.token().expose_hex().to_string();
    let published = PublishedRecord::publish(identity.clone(), 4242, &path).unwrap();

    let shown = [
        format!("{identity:?}"),
        format!("{published:?}"),
        format!("{:?}", read_record(&path).unwrap()),
        format!("{}", identity.token()),
    ];
    for text in shown {
        assert!(!text.contains(&hex), "token in {text}");
    }

    // 레코드 뒤에 쓰레기가 붙은 파일의 오류에도 내용이 실리지 않는다.
    let broken = dir.path().join_local("broken.record-v2");
    let mut body = identity.record(4242).to_line();
    body.push_str("trailing");
    write_private(&broken, body.as_bytes());
    let error = read_record(&broken).unwrap_err();
    assert!(!format!("{error} {error:?}").contains(&hex));
    published.retire().unwrap();
}

fn write_private(path: &Path, bytes: &[u8]) {
    // Windows에는 0600이 없어, 라이브러리 게시로 보호된 DACL을 가진 파일을 먼저 만들고 내용만 바꾼다
    // (덮어쓰기는 DACL을 그대로 둔다).
    #[cfg(windows)]
    drop(PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 1, path).unwrap());
    std::fs::write(path, bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_link_to_a_record_is_refused() {
        let dir = private_dir();
        let real = record_path_for(&dir.path().join_local("tasty.port"));
        let published =
            PublishedRecord::publish(InstanceIdentity::issue().unwrap(), 4242, &real).unwrap();
        let link = dir.path().join_local("link.record-v2");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            read_record(&link),
            Err(RecordReadError::Unsafe { .. })
        ));
        // 양성 대조: 같은 레코드를 실제 경로로는 읽는다.
        assert!(read_record(&real).is_ok());
        published.retire().unwrap();
    }

    #[test]
    fn a_record_readable_by_others_is_refused() {
        let dir = private_dir();
        let path = dir.path().join_local("wide.record-v2");
        let line = InstanceIdentity::issue().unwrap().record(4242).to_line();
        write_private(&path, line.as_bytes());
        assert!(read_record(&path).is_ok());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            read_record(&path),
            Err(RecordReadError::Unsafe { .. })
        ));
    }

    #[test]
    fn a_fifo_is_refused_without_waiting() {
        let dir = private_dir();
        let path = dir.path().join_local("fifo.record-v2");
        // rustix의 mkfifoat는 Apple 대상에 없다.
        let made = std::process::Command::new("mkfifo")
            .arg("-m")
            .arg("600")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        assert!(matches!(
            read_record(&path),
            Err(RecordReadError::Unsafe { .. })
        ));
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    /// Given 같은 내용의 레코드, When 라이브러리가 게시한 파일(현재 사용자만 허용하는 보호된 DACL)과
    /// 폴더의 상속 권한으로 그냥 쓴 파일을 읽으면, Then 게시한 쪽만 읽히고 그냥 쓴 쪽은 Unsafe다.
    #[test]
    fn a_record_with_inherited_permissions_is_refused() {
        let dir = private_dir();
        let published = record_path_for(&dir.path().join_local("tasty.port"));
        let identity = InstanceIdentity::issue().unwrap();
        let record = PublishedRecord::publish(identity.clone(), 4242, &published).unwrap();
        assert!(read_record(&published).is_ok());

        let plain = dir.path().join_local("plain.record-v2");
        std::fs::write(&plain, identity.record(4242).to_line()).unwrap();
        assert!(matches!(
            read_record(&plain),
            Err(RecordReadError::Unsafe { .. })
        ));
        record.retire().unwrap();
    }

    /// Given 폴더, When 레코드로 읽으면, Then 연 핸들이 일반 파일이 아니어서 Unsafe다.
    #[test]
    fn a_directory_is_refused() {
        let dir = private_dir();
        assert!(matches!(
            read_record(dir.path()),
            Err(RecordReadError::Unsafe { .. })
        ));
    }
}
