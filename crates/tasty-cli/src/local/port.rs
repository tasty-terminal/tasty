//! 원격 포트 발견의 첫 단계인 tasty port를 처리한다. IPC 연결 없이 포트 파일을 읽는다.
//! Windows GUI release의 비-PTY PowerShell/cmd에서는 stdout을 받지 못할 수 있어
//! auto 발견은 file-unix/file-windows fallback도 사용한다(crate::ssh::discover_remote_record).

use anyhow::Result;

use crate::out::outln;

/// tasty.port의 포트를 출력한다. 기본 루트는 release ~/.tasty/, debug ~/.tasty-debug/다.
/// --port-file로 별도 파일을 지정할 수 있다. 포트 파일 옆 인스턴스 파일이 그 포트의 인스턴스가
/// 끝났다고 말하면 포트를 출력하지 않고 tasty_remote::ssh::PORT_COMMAND_EXITED_INSTANCE_CODE로 끝낸다.
/// 부팅 중인 인스턴스는 기다리지 않는다.
pub fn run_port(port_file: Option<&str>) -> Result<()> {
    let port = crate::port_file::read_port_now(port_file)?;
    if let Some(record) = crate::port_file::exited_owner(port_file, port) {
        crate::out::errln!(
            "{}",
            crate::port_file::exited_message(port_file, port, record.pid)
        );
        std::process::exit(tasty_remote::ssh::PORT_COMMAND_EXITED_INSTANCE_CODE);
    }
    outln!("{port}")?;
    Ok(())
}

/// 포트 파일 옆 연결 레코드(포트 파일 경로 + `.record-v2`)를 JSON 한 줄로 출력한다. 원격 dialer가
/// `ssh host tasty port --record`로 읽는다. 레코드는 권한 계약대로 읽고, 그 포트의 인스턴스가
/// 끝났으면 [`run_port`]와 같이 출력하지 않고 종료 코드 3으로 끝낸다. 토큰은 stdout에만 나간다.
pub fn run_port_record(port_file: Option<&str>) -> Result<()> {
    let record = crate::port_file::read_record(port_file)?;
    if let Some(owner) = crate::port_file::exited_owner(port_file, record.port) {
        crate::out::errln!(
            "{}",
            crate::port_file::exited_message(port_file, record.port, owner.pid)
        );
        std::process::exit(tasty_remote::ssh::PORT_COMMAND_EXITED_INSTANCE_CODE);
    }
    outln!("{}", record.to_line().trim_end())?;
    Ok(())
}

/// Synchronous standalone participant. Returns after the shared webhooks.toml guard drops;
/// caller-side output/publication must follow this result rather than run under the lock.
pub fn save_webhook_port_at(path: &std::path::Path, port: Option<u16>) -> std::io::Result<()> {
    match port {
        Some(port) => tasty_settings::webhook_port_file::set_port(path, port),
        None => tasty_settings::webhook_port_file::clear_port(path),
    }
}

#[cfg(test)]
mod webhook_file_tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    /// Owned cross-process file fixture; no IPC, listener or real user port is used.
    #[test]
    fn file_participant_child() {
        if std::env::var_os("TASTY_WEBHOOK_FILE_CHILD").as_deref()
            != Some(std::ffi::OsStr::new("port"))
        {
            return;
        }
        let path = std::path::PathBuf::from(std::env::var_os("TASTY_WEBHOOK_FILE_PATH").unwrap());
        let ready = std::path::PathBuf::from(std::env::var_os("TASTY_WEBHOOK_FILE_READY").unwrap());
        std::fs::write(ready, b"ready").unwrap();
        for n in 0..16 {
            assert!(
                save_webhook_port_at(&path, Some(40000 + n)).is_ok(),
                "offline port mutation failed"
            );
        }
    }
    /// The final try_lock fails when a child spawned by another test in this binary inherits the
    /// lock file description between fork and exec. This test therefore reruns itself alone in a
    /// child process with one test thread; the parent only checks that the child passed.
    #[test]
    fn actual_offline_adapter_preserves_webhook_and_releases_lock_before_return() {
        const ISOLATED: &str = "TASTY_CLI_WEBHOOK_LOCK_ISOLATED";
        if std::env::var_os(ISOLATED).is_none() {
            let name = "local::port::webhook_file_tests::actual_offline_adapter_preserves_webhook_and_releases_lock_before_return";
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--test-threads=1"])
                .env(ISOLATED, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            // "1 passed" also rejects a misspelled name, which would filter out every test.
            assert!(
                output.status.success() && stdout.contains("test result: ok. 1 passed"),
                "isolated run failed: {}\nstdout:\n{stdout}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("webhooks.toml");
        std::fs::write(
            &path,
            "format=2\n[[webhook]]\nid='fixture'\n[webhook.auth]\ntoken='isolated-cli-fixture'\n",
        )
        .unwrap();
        save_webhook_port_at(&path, Some(41000)).unwrap();
        let table = tasty_settings::webhook_port_file::read_table(&path).unwrap();
        assert_eq!(table["port"].as_integer(), Some(41000));
        assert!(table["webhook"][0]["auth"]["token"].as_str() == Some("isolated-cli-fixture"));
        save_webhook_port_at(&path, None).unwrap();
        let lock_file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.path().join_local("webhooks.toml.lock"))
            .unwrap();
        assert!(lock_file.try_lock().is_ok());
    }
    #[test]
    fn actual_offline_adapter_does_not_replace_malformed_original_or_expose_its_body() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("webhooks.toml");
        let original = "token='isolated-cli-fixture'\nbroken=[";
        std::fs::write(&path, original).unwrap();
        let error = save_webhook_port_at(&path, Some(41000)).unwrap_err();
        assert!(!error.to_string().contains("isolated-cli-fixture"));
        assert!(save_webhook_port_at(&path, None).is_err());
        assert!(std::fs::read_to_string(&path).unwrap() == original);
    }
}

#[cfg(test)]
mod record_tests {
    use clap::Parser;
    use tasty_ipc::connection_record::{self as cr, InstanceIdentity, PublishedRecord};
    use tasty_utils::local_path::LocalPathExt as _;

    /// 원격 발견(tasty-remote::ssh)이 찾는 이름과 게시하는 쪽(tasty-ipc)·CLI 선언이 같다.
    #[test]
    fn discovery_names_match_the_publisher_and_the_cli() {
        assert_eq!(
            tasty_remote::ssh::RECORD_FILE_NAME,
            cr::record_file_name("tasty.port")
        );
        assert_eq!(tasty_remote::ssh::RECORD_FLAG, cr::RECORD_FLAG);
        let cli =
            crate::Cli::try_parse_from(["tasty", "port", tasty_remote::ssh::RECORD_FLAG]).unwrap();
        assert!(matches!(
            cli.command,
            Some(crate::Commands::Port { record: true })
        ));
        let bare = crate::Cli::try_parse_from(["tasty", "port"]).unwrap();
        assert!(matches!(
            bare.command,
            Some(crate::Commands::Port { record: false })
        ));
    }

    #[test]
    fn the_record_beside_the_port_file_is_read_and_a_missing_one_names_its_path() {
        tasty_i18n::init("en");
        let dir = tempfile::tempdir().unwrap();
        let port_file = dir.path().join_local("tasty.port");
        let port_arg = port_file.to_string_lossy().into_owned();

        let error = crate::port_file::read_record(Some(&port_arg)).unwrap_err();
        let record_path = cr::record_path_for(&port_file);
        assert!(
            error
                .to_string()
                .contains(&record_path.display().to_string()),
            "{error}"
        );

        let identity = InstanceIdentity::issue().unwrap();
        let published = PublishedRecord::publish(identity.clone(), 4242, &record_path).unwrap();
        let record = crate::port_file::read_record(Some(&port_arg)).unwrap();
        assert_eq!(record.port, 4242);
        assert_eq!(record.instance_id, identity.instance_id());
        published.retire().unwrap();
    }

    /// Given 숫자 포트 파일과 그 옆 레코드, When 두 포트가 다르면, Then debug 직접 연결이 읽는 레코드는
    /// 직접 포트 attach와 같은 불일치 오류로 거절되고, 같으면 그 레코드를 준다(양성 대조).
    #[test]
    fn a_record_for_another_port_than_the_port_file_is_refused() {
        tasty_i18n::init("en");
        let dir = tempfile::tempdir().unwrap();
        let port_file = dir.path().join_local("tasty.port");
        let port_arg = port_file.to_string_lossy().into_owned();
        let record_path = cr::record_path_for(&port_file);
        let identity = InstanceIdentity::issue().unwrap();
        let published = PublishedRecord::publish(identity, 4242, &record_path).unwrap();

        std::fs::write(&port_file, "4243").unwrap();
        let error = crate::port_file::read_matching_record(Some(&port_arg)).unwrap_err();
        let expected = tasty_ipc::remote_link::ensure_record_port(&record_path, 4242, 4243)
            .unwrap_err()
            .to_string();
        assert_eq!(error.to_string(), expected);

        std::fs::write(&port_file, "4242").unwrap();
        let record = crate::port_file::read_matching_record(Some(&port_arg)).unwrap();
        assert_eq!(record.port, 4242);
        published.retire().unwrap();
    }

    /// 숫자만 든 레코드 파일은 형식 오류이고 내용을 싣지 않는다.
    #[test]
    fn a_numeric_record_file_is_invalid() {
        tasty_i18n::init("en");
        let dir = tempfile::tempdir().unwrap();
        let port_file = dir.path().join_local("tasty.port");
        let record_path = cr::record_path_for(&port_file);
        std::fs::write(&record_path, "4242").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&record_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let error = crate::port_file::read_record(Some(&port_file.to_string_lossy())).unwrap_err();
        assert_eq!(
            error.to_string(),
            tasty_i18n::t("cli.port_file.invalid_contents")
        );
    }
}
