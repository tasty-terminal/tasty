//! in-crate-probe 바이너리를 임시 미니 크레이트에서 실제 cargo로 돌려 종료 코드·판정 줄·원문 복원을 확인한다.
//! 미니 크레이트는 비공개 필드 구조체 `S`를 모듈 `a`에 두고 형제 모듈 `b`가 생성자로만 쓴다.
//! 저장소 프로브 묶음의 실제 판정(`probes/selftest`·`probes/u2a`)은 빌드가 무거워 이 시험이 아니라 빌드 머신에서
//! 바이너리를 직접 돌려 본다(`docs/dev-guide/guard-verification.md` "컴파일 실패를 크레이트 안 위치에서 재기").

// 이유: 테스트의 값 무시를 제품 코드의 lint 목록에서 제외한다.
#![allow(clippy::let_underscore_must_use)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tasty_doc_guards::local_path::LocalPathExt as _;

const BIN: &str = env!("CARGO_BIN_EXE_in-crate-probe");

/// PID와 테스트별 태그로 임시 디렉터리를 구분한다.
struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let ordinal = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join_local(format!(
            "tasty-probebin-{}-{tag}-{ordinal}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).expect("임시 디렉토리");
        Self(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        // 정리 실패가 원래 테스트 실패를 가리지 않게 한다.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const B_RS: &str = "pub(crate) fn uses() -> u8 {\n    super::a::S::new().x()\n}\n";

fn crate_fixture(root: &Path) {
    std::fs::create_dir_all(root.join_local("src")).unwrap();
    std::fs::write(
        root.join_local("Cargo.toml"),
        "[package]\nname = \"probedemo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(
        root.join_local("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"probedemo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join_local("src/lib.rs"),
        "mod a;\nmod b;\npub fn run() -> u8 {\n    b::uses()\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join_local("src/a.rs"),
        "pub(crate) struct S {\n    x: u8,\n}\nimpl S {\n    pub(crate) fn new() -> Self {\n        S { x: 0 }\n    }\n    \
         pub(crate) fn x(&self) -> u8 {\n        self.x\n    }\n}\n",
    )
    .unwrap();
    std::fs::write(root.join_local("src/b.rs"), B_RS).unwrap();
}

fn probe(dir: &Path, name: &str, head: &str, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join_local(format!("{name}.probe")),
        format!("//@ why: 시험\n//@ package: probedemo\n{head}{body}\n"),
    )
    .unwrap();
}

fn run(root: &Path, args: &[&str]) -> (i32, String) {
    let out: Output = Command::new(BIN)
        .args(args)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join_local("target"))
        .output()
        .expect("in-crate-probe 실행");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

const LITERAL: &str =
    "#[allow(dead_code)]\nfn in_crate_probe_s() -> super::a::S {\n    super::a::S { x: 1 }\n}";

#[test]
fn location_decides_and_the_target_is_restored() {
    let tmp = Tmp::new("loc");
    let root = &tmp.0;
    crate_fixture(root);
    let set = root.join_local("probes/ok");
    probe(
        &set,
        "sibling_literal",
        "//@ target: src/b.rs\n//@ expect: fail E0451\n",
        LITERAL,
    );
    probe(
        &set,
        "defining_literal",
        "//@ target: src/a.rs\n//@ expect: pass\n",
        "#[allow(dead_code)]\nfn in_crate_probe_s() -> S {\n    S { x: 1 }\n}",
    );
    let (code, text) = run(root, &["probes/ok"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("BASELINE package=probedemo args=--lib OK"),
        "{text}"
    );
    assert!(
        text.contains("PROBE sibling_literal expect=fail E0451 target=src/b.rs OK"),
        "{text}"
    );
    assert!(
        text.contains("PROBE defining_literal expect=pass target=src/a.rs OK"),
        "{text}"
    );
    assert!(
        text.contains("PROBES ok=2 bad=0 not_run=0 total=2"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join_local("src/b.rs")).unwrap(),
        B_RS
    );
}

#[test]
fn a_failure_for_another_reason_or_a_compiling_body_is_not_ok() {
    let tmp = Tmp::new("bad");
    let root = &tmp.0;
    crate_fixture(root);
    let set = root.join_local("probes/bad");
    // 이름을 못 찾는 실패는 기대한 비공개 필드 실패가 아니다.
    probe(
        &set,
        "missing_type",
        "//@ target: src/b.rs\n//@ expect: fail E0451\n",
        "#[allow(dead_code)]\nfn in_crate_probe_t() -> super::a::Missing {\n    todo!()\n}",
    );
    // 정의 모듈에서는 컴파일되므로 실패 기대가 어긋난다.
    probe(
        &set,
        "compiles",
        "//@ target: src/a.rs\n//@ expect: fail E0451\n",
        LITERAL.replace("super::a::", "").as_str(),
    );
    let (code, text) = run(root, &["probes/bad"]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains("PROBE missing_type expect=fail E0451 target=src/b.rs WRONG_ERROR"),
        "{text}"
    );
    assert!(
        text.contains("PROBE compiles expect=fail E0451 target=src/a.rs UNEXPECTED_PASS"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join_local("src/b.rs")).unwrap(),
        B_RS
    );
}

#[test]
fn a_missing_target_is_not_run_and_not_a_pass() {
    let tmp = Tmp::new("miss");
    let root = &tmp.0;
    crate_fixture(root);
    let set = root.join_local("probes/miss");
    probe(
        &set,
        "later",
        "//@ target: src/b.rs\n//@ needs: src/later.rs\n//@ expect: pass\n",
        "fn f() {}",
    );
    let (code, text) = run(root, &["probes/miss"]);
    assert_eq!(code, 3, "{text}");
    assert!(
        text.contains("PROBE later expect=pass target=src/b.rs NOT_RUN src/later.rs 없음"),
        "{text}"
    );
    assert!(
        text.contains("PROBES ok=0 bad=0 not_run=1 total=1"),
        "{text}"
    );
}

#[test]
fn a_left_marker_and_bad_input_are_refused() {
    let tmp = Tmp::new("refuse");
    let root = &tmp.0;
    crate_fixture(root);
    let set = root.join_local("probes/one");
    probe(
        &set,
        "sibling_literal",
        "//@ target: src/b.rs\n//@ expect: fail E0451\n",
        LITERAL,
    );
    let left = format!("{B_RS}// in-crate-probe: old begin\n");
    std::fs::write(root.join_local("src/b.rs"), &left).unwrap();
    let (code, text) = run(root, &["probes/one"]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("앞 실행의 프로브 표지"), "{text}");
    assert_eq!(
        std::fs::read_to_string(root.join_local("src/b.rs")).unwrap(),
        left
    );
    let (code, text) = run(root, &["--help"]);
    assert_eq!(code, 2, "{text}");
    probe(
        &root.join_local("probes/broken"),
        "no_expect",
        "//@ target: src/b.rs\n",
        "fn f() {}",
    );
    let (code, text) = run(root, &["probes/broken"]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("`expect`가 없다"), "{text}");
}
