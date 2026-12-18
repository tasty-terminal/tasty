//! `validate-plugin-dirs` 예제의 종료 코드 계약: 거부는 1, 매니페스트 파일 읽기 오류는 3이다.
//! 공식 플러그인 해석기는 1만 후보 결함으로, 3은 환경 오류로 다룬다
//! (docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절).
//! `cargo test -p tasty-plugin-manifest`가 예제를 함께 빌드한 `target/<profile>/examples/`의 실행 파일을 쓴다.

use std::path::PathBuf;
use std::process::{Command, Output};
use tasty_utils::local_path::LocalPathExt as _;

fn example() -> PathBuf {
    let exe = std::env::current_exe().expect("current exe");
    // <target>/<profile>/deps/<시험> → <target>/<profile>/examples/<예제>
    let profile = exe
        .parent()
        .and_then(|deps| deps.parent())
        .expect("profile dir");
    let path = profile.join_local("examples").join_local(format!(
        "validate-plugin-dirs{}",
        std::env::consts::EXE_SUFFIX
    ));
    assert!(
        path.is_file(),
        "{} 이 없다. `cargo test -p tasty-plugin-manifest`(--test 필터 없이)가 예제를 함께 빌드한다",
        path.display()
    );
    path
}

fn run(dirs: &[&std::path::Path]) -> Output {
    run_with(&[], dirs)
}

fn run_with(options: &[&str], dirs: &[&std::path::Path]) -> Output {
    Command::new(example())
        .args(options)
        .args(dirs)
        .output()
        .expect("run example")
}

fn text(out: &Output) -> String {
    format!(
        "status={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_refused_manifest_is_one_and_an_unreadable_manifest_is_three() {
    let bad = tempfile::tempdir().expect("tempdir");
    std::fs::write(bad.path().join_local("tasty-plugin.toml"), "not = [toml").expect("write");
    let out = run(&[bad.path()]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("invalid\t"), "{}", text(&out));

    // 매니페스트 자리에 폴더가 있으면 읽기가 실패한다.
    let unreadable = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(unreadable.path().join_local("tasty-plugin.toml")).expect("mkdir");
    let out = run(&[unreadable.path()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("unreadable\t"), "{}", text(&out));

    // 거부와 읽기 오류가 함께 있으면 환경 오류가 앞선다.
    let out = run(&[bad.path(), unreadable.path()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));

    // UTF-8이 아닌 매니페스트는 읽은 바이트의 결함이라 거부다.
    let binary = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        binary.path().join_local("tasty-plugin.toml"),
        b"id = \"\xff\xfe\"\n",
    )
    .expect("write");
    let out = run(&[binary.path()]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
}

/// 최소 매니페스트에 최상위 줄 하나를 더한 플러그인 폴더.
fn plugin_dir(extra: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join_local("tasty-plugin.toml"),
        format!(
            "manifest_version = 1\nid = \"com.example.x\"\nname = \"X\"\nversion = \"0.1.0\"\n\
             api_version = \"1\"\n{extra}\n[entry]\ntype = \"process\"\ncommand = \"x\"\n"
        ),
    )
    .expect("write manifest");
    dir
}

/// `--require-bundle`은 TOML로 읽은 `bundle`을 본다. 인용 키·이스케이프 키로 적은 false도 거부(1)하고,
/// 키가 없으면 기본값 true라 통과한다. 옵션이 없으면 bundle 값과 무관하게 통과한다.
#[test]
fn require_bundle_reads_the_bundle_key_in_any_toml_spelling() {
    let plain = plugin_dir("");
    let out = run_with(&["--require-bundle"], &[plain.path()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    for spelling in [
        "bundle = false",
        "\"bundle\" = false",
        "'bundle' = false",
        "\"bun\\u0064le\" = false",
    ] {
        let dir = plugin_dir(spelling);
        let out = run(&[dir.path()]);
        assert_eq!(out.status.code(), Some(0), "{spelling}: {}", text(&out));
        let out = run_with(
            &["--tasty-version", "99.0.0", "--require-bundle"],
            &[dir.path()],
        );
        assert_eq!(out.status.code(), Some(1), "{spelling}: {}", text(&out));
        assert!(text(&out).contains("번들 판정 불일치"), "{}", text(&out));
    }
}
