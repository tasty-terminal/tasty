//! `scripts/build-linux.sh`가 tar 묶음에 넣는 런처 `tasty`를 실제로 실행해 본다.
//! 런처를 `~/.local/bin` 같은 곳의 링크로 실행해도 원래 설치 폴더의 `tasty.bin`을 실행해야 한다.
//! 런처 본문은 스크립트의 here-document에서 그대로 꺼낸다.

#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::temp_scratch::Scratch;

/// build-linux.sh의 `write_launcher`가 쓰는 본문.
fn launcher_body() -> String {
    let script =
        std::fs::read_to_string(tasty_doc_guards::repo_root().join_local("scripts/build-linux.sh"))
            .expect("build-linux.sh");
    let start_tag = "<<'WRAPPER_EOF'\n";
    let start = script.find(start_tag).expect("launcher here-document") + start_tag.len();
    let len = script[start..]
        .find("\nWRAPPER_EOF\n")
        .expect("launcher here-document end");
    format!("{}\n", &script[start..start + len])
}

/// 쓰기는 자식 셸이 한다. 이 프로세스가 실행 파일을 쓰기로 열면 다른 시험 스레드가 fork 한 자식이 그 fd를
/// 물려받아 실행이 `ETXTBSY`로 거부될 수 있다(`docs/dev-guide/unit-test-isolation.md` 형태 E).
fn write_exec(path: &Path, body: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("쓰기 셸");
    writer
        .stdin
        .take()
        .expect("쓰기 셸 stdin")
        .write_all(body.as_bytes())
        .expect("파일 쓰기");
    assert!(writer.wait().expect("쓰기 셸 대기").success());
}

fn run(program: &Path) -> String {
    let out = Command::new(program)
        .arg("--probe")
        .output()
        .expect("런처 실행");
    assert!(
        out.status.success(),
        "{}: {}",
        program.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
// reason: 독립 빌드 도구의 fixture와 실제 절대 경로 대조
#[allow(
    clippy::disallowed_methods,
    reason = "독립 빌드 도구의 fixture와 실제 절대 경로 대조"
)]
fn a_linked_launcher_runs_the_original_binary() {
    let dir = Scratch::new("tar-launcher");
    let install = dir.path().join("install");
    let bin_dir = dir.path().join("home/.local/bin");
    std::fs::create_dir_all(&install).expect("install");
    std::fs::create_dir_all(&bin_dir).expect("bin");
    write_exec(&install.join("tasty"), &launcher_body());
    write_exec(
        &install.join("tasty.bin"),
        "#!/bin/sh\nprintf 'real %s %s' \"$0\" \"$1\"\n",
    );
    let real = install.canonicalize().expect("install path");
    let expected = format!("real {}/tasty.bin --probe", real.display());

    assert_eq!(run(&install.join("tasty")), expected, "direct run");

    // 상대 대상 링크.
    let relative = bin_dir.join("tasty");
    std::os::unix::fs::symlink("../../../install/tasty", &relative).expect("relative link");
    assert_eq!(run(&relative), expected, "relative link");

    // 링크를 가리키는 링크.
    let chained = dir.path().join("chained");
    std::os::unix::fs::symlink(&relative, &chained).expect("chained link");
    assert_eq!(run(&chained), expected, "chained link");
}
