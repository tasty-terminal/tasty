//! 실행 중인 인스턴스 없이 CLI 진입점의 도움말·clap 오류를 확인한다.
use crate::spawn_diag;

use tasty_utils::local_path::LocalPathExt as _;

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Output},
};

fn cli(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(spawn_diag::instance_bin());
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("TASTY_") {
            cmd.env_remove(key);
        }
    }
    // 상속 변수를 지운 뒤 적용해야 빈 번들 경로가 남는다.
    spawn_diag::apply_bundle_opt_in(&mut cmd, home);
    cmd.env("TASTY_HOME", home)
        .env("NO_COLOR", "1")
        .args(args)
        .output()
        .unwrap()
}

/// 언어, 사용법 제목, 오류 머리말, 안내 문구.
const EXPECTED: &[(&str, &str, &str, &str)] = &[
    ("en", "Usage:", "error:", "for full details"),
    ("ko", "사용법:", "오류:", "자세한 내용"),
    ("ja", "使い方:", "エラー:", "詳細は"),
    ("zh-Hans", "用法：", "错误：", "查看完整详情"),
];

#[test]
fn help_and_parse_errors_follow_locale_while_wire_messages_stay_unchanged() {
    let root = tempfile::tempdir().unwrap();
    let covered: Vec<&str> = EXPECTED.iter().map(|row| row.0).collect();
    assert_eq!(
        covered,
        tasty_i18n::BUILTIN_CODES,
        "EXPECTED must list every builtin language with its expected help words"
    );
    for (locale, usage, error, details) in EXPECTED.iter().copied() {
        let home = root.path().join_local(locale);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join_local("config.toml"),
            format!("[general]\nlanguage='{locale}'\n"),
        )
        .unwrap();
        for args in [
            &["--help"][..],
            &["new", "--help"],
            &["surface", "completion", "--help"],
        ] {
            let output = cli(&home, args);
            assert_eq!(output.status.code(), Some(0), "{locale} {args:?}");
            let out = String::from_utf8_lossy(&output.stdout);
            assert!(out.contains(usage), "{locale} {args:?}: {out}");
            assert!(!out.contains("cli.help_frame."), "{out}");
        }
        let output = cli(&home, &["-a"]);
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("completion"));
        for args in [
            &["new", "--unknown-option"][..],
            &["surface", "completion"],
            &["surface", "completion", "--surface", "not-a-number"],
        ] {
            let output = cli(&home, args);
            assert_eq!(output.status.code(), Some(2));
            let err = String::from_utf8_lossy(&output.stderr);
            assert!(err.contains(error), "{locale} {args:?}: {err}");
            assert!(err.contains(details), "{locale} {args:?}: {err}");
        }
        // 로컬 모의 서버는 기존 응답 형식을 쓰고 CLI의 표시만 검증한다.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let port_file = home.join_local("fixture.port");
        std::fs::write(&port_file, port.to_string()).unwrap();
        tasty_ipc::connection_record::PublishedRecord::publish(
            tasty_ipc::connection_record::InstanceIdentity::issue().unwrap(),
            port,
            &tasty_ipc::connection_record::record_path_for(&port_file),
        )
        .expect("test listener record");
        let server = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut accepted = None;
            // 기한 뒤 읽기도 이미 들어와 대기 중인 연결을 꺼내는 accept 하나뿐이다.
            let held = tasty_utils::test_wait::holds_by_every(
                deadline,
                std::time::Duration::from_millis(10),
                |_| match listener.accept() {
                    Ok((stream, _)) => {
                        accepted = Some(stream);
                        true
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => false,
                    Err(e) => panic!("fixture accept failed: {e}"),
                },
            );
            assert!(held, "fixture accept failed: no connection within 10s");
            let mut stream = accepted.expect("held implies an accepted stream");
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            let response = serde_json::json!({"jsonrpc":"2.0", "id":request["id"], "error":{"code":-32602,"message":"fixture wire error"}});
            writeln!(stream, "{response}").unwrap();
        });
        let output = cli(
            &home,
            &[
                "--port-file",
                port_file.to_str().unwrap(),
                "surface",
                "completion",
                "--surface",
                "999",
            ],
        );
        server.join().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("fixture wire error"));
    }
}

/// 서브커맨드 없는 response-timeout-ms를 거절하는지 확인한다. 거절이 빠져도 GUI가 뜨지 않도록 augmented-help 환경을 사용한다.
#[test]
fn a_reply_bound_without_a_command_is_refused_instead_of_dropped() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join_local("en");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join_local("config.toml"), "[general]\nlanguage='en'\n").unwrap();
    let mut cmd = Command::new(spawn_diag::instance_bin());
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("TASTY_") {
            cmd.env_remove(key);
        }
    }
    // 상속 변수를 지운 뒤 적용해야 빈 번들 경로가 남는다.
    spawn_diag::apply_bundle_opt_in(&mut cmd, &home);
    let output = cmd
        .env("TASTY_HOME", &home)
        .env("TASTY_SURFACE_ID", "1")
        .env("NO_COLOR", "1")
        .args(["--response-timeout-ms", "500"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("--response-timeout-ms"), "{err}");
    assert!(err.contains("Nothing was sent"), "{err}");
}
