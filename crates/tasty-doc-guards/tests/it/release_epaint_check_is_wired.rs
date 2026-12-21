//! 릴리스 검사(`scripts/release-epaint-check.sh`)의 배선.
//!
//! 공식 플러그인 잠금과 계약 행의 epaint 트리 대조는 develop 검사에서 빠지고 이 스크립트만 본다
//! (docs/dev-guide/plugin-packaging.md 의 "계약 호환 가드" 절). 그래서 스크립트가 고르는 시험,
//! 태그 잡에서 draft를 막는 자리, 미리 알리는 자리, 손으로 돌리는 절차를 원문에서 확인한다.

use std::path::PathBuf;
use tasty_doc_guards::local_path::LocalPathExt as _;

const SCRIPT: &str = "scripts/release-epaint-check.sh";
const LOCK_TESTS: &str = "crates/tasty-doc-guards/tests/it/official_plugins_lock.rs";
const RUN_LINE: &str = "run: bash scripts/release-epaint-check.sh";
const BUILD_JOBS: [&str; 5] = [
    "build-macos",
    "build-windows",
    "build-windows-arm64",
    "build-linux-x64",
    "build-linux-arm64",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("repo root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join_local(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// 스크립트의 `REQUIRED_TEST="<이름>"` 값.
fn required_test() -> String {
    let script = read(SCRIPT);
    let values: Vec<&str> = script
        .lines()
        .filter_map(|l| l.strip_prefix("REQUIRED_TEST=\""))
        .filter_map(|v| v.strip_suffix('"'))
        .collect();
    let [one] = values[..] else {
        panic!("{SCRIPT}의 REQUIRED_TEST 정의가 {}개다", values.len());
    };
    one.to_string()
}

/// 워크플로에서 2칸 들여쓴 잡 하나의 본문(머리줄 포함, 다음 잡 머리 전까지).
fn job<'a>(workflow: &'a str, name: &str) -> &'a str {
    let head = format!("\n  {name}:\n");
    let start = workflow
        .find(&head)
        .unwrap_or_else(|| panic!("잡 {name}을 찾지 못했다"))
        + 1;
    let rest = &workflow[start + head.len() - 1..];
    let end = rest
        .match_indices('\n')
        .map(|(i, _)| i + 1)
        .find(|&i| {
            let line = &rest[i..];
            line.starts_with("  ") && !line.starts_with("   ") && !line.starts_with("  #")
        })
        .map_or(workflow.len(), |i| start + head.len() - 1 + i);
    &workflow[start..end]
}

/// `- name:`으로 시작하는 스텝 하나의 본문.
fn step<'a>(job: &'a str, run_line: &str) -> &'a str {
    let at = job
        .find(run_line)
        .unwrap_or_else(|| panic!("`{run_line}` 스텝이 없다"));
    let start = job[..at].rfind("- name:").expect("스텝 머리");
    let end = job[at..].find("- name:").map_or(job.len(), |i| at + i);
    &job[start..end]
}

#[test]
fn the_script_selects_an_ignored_lock_test_that_compares_the_fork_and_the_lock() {
    let name = required_test();
    let tests = read(LOCK_TESTS);
    let head = format!("fn {name}() {{");
    let hits = tests.matches(&head).count();
    assert_eq!(hits, 1, "{LOCK_TESTS}에 `{head}`가 {hits}개다");
    let at = tests.find(&head).expect("시험 머리");
    let attrs: Vec<&str> = tests[..at]
        .lines()
        .rev()
        .map(str::trim)
        .take_while(|l| l.starts_with("#[") || l.starts_with("///"))
        .collect();
    assert!(attrs.contains(&"#[test]"), "{name}에 #[test]가 없다");
    assert!(
        attrs.iter().any(|l| l.starts_with("#[ignore")),
        "{name}에 #[ignore]가 없어 일반 doc-guards 실행이 고른다"
    );
    let body_end = tests[at..].find("\n}\n").map_or(tests.len(), |i| at + i);
    let body = &tests[at..body_end];
    for call in ["epaint_fork::compare(", "epaint_fork::release_link("] {
        assert!(body.contains(call), "{name} 몸통이 {call}를 부르지 않는다");
    }
    let script = read(SCRIPT);
    assert!(
        script.contains("--include-ignored --exact \"$TEST_PATH\"")
            && script.contains("TEST_PATH=\"official_plugins_lock::$REQUIRED_TEST\""),
        "{SCRIPT}가 시험을 이름으로 고르지 않는다"
    );
    assert!(
        script.contains("--no-fail-fast"),
        "{SCRIPT}의 cargo test에 --no-fail-fast가 없다"
    );
    // 시험은 포크 커밋을 Cargo Git 캐시에서 찾으므로, 객체 준비가 시험 호출보다 먼저 와야 한다.
    let code_line = |needle: &str| {
        script
            .lines()
            .position(|l| {
                let t = l.trim_start();
                !t.starts_with('#') && !t.starts_with("echo") && t.contains(needle)
            })
            .unwrap_or_else(|| panic!("{SCRIPT}에 `{needle}` 줄이 없다"))
    };
    let fetch = code_line("cargo fetch --locked");
    let test = code_line("cargo test -p tasty-doc-guards");
    assert!(
        fetch < test,
        "{SCRIPT}에서 cargo fetch --locked({fetch}행)가 cargo test({test}행)보다 먼저 오지 않는다"
    );
}

#[test]
fn the_tag_run_stops_before_the_draft_when_the_release_check_fails() {
    let wf = read(".github/workflows/release.yml");
    let create = job(&wf, "create-release");
    let check = step(create, RUN_LINE);
    for banned in ["if:", "continue-on-error"] {
        assert!(
            !check.contains(banned),
            "create-release의 릴리스 검사 스텝에 `{banned}`가 있다:\n{check}"
        );
    }
    let check_at = create.find(RUN_LINE).expect("검사 스텝");
    let draft_at = create
        .find("- name: Create draft release")
        .expect("draft 스텝");
    assert!(check_at < draft_at, "릴리스 검사가 draft 생성 뒤에 있다");
    let path_at = create
        .find("echo \"$HOME/.cargo/bin\" >> \"$GITHUB_PATH\"")
        .expect("create-release에 Cargo PATH 준비가 없다");
    assert!(
        path_at < check_at,
        "Cargo PATH 준비가 릴리스 검사 뒤에 있다"
    );

    for name in BUILD_JOBS {
        let body = job(&wf, name);
        assert!(
            body.contains("needs: create-release"),
            "{name}이 create-release를 needs로 두지 않는다"
        );
        let cond = body
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with("if:"))
            .unwrap_or_else(|| panic!("{name}에 if가 없다"));
        assert!(
            cond.contains("needs.create-release.result == 'success'"),
            "{name}의 if가 태그 push에서 성공한 create-release를 요구하지 않는다: {cond}"
        );
    }
    let publish = job(&wf, "publish-release");
    let needs = publish
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("needs:"))
        .expect("publish-release needs");
    for name in std::iter::once("create-release").chain(BUILD_JOBS) {
        assert!(
            needs.contains(name),
            "publish-release가 {name}을 needs로 두지 않는다: {needs}"
        );
    }
}

#[test]
fn doc_guards_runs_the_release_check_early_only_on_release_and_main() {
    let wf = read(".github/workflows/doc-guards.yml");
    let check = step(&wf, RUN_LINE);
    let cond = check
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("if:"))
        .expect("doc-guards 릴리스 검사 스텝에 조건이 없다");
    for want in [
        "github.ref_name == 'release'",
        "github.ref_name == 'main'",
        "github.base_ref == 'release'",
        "github.base_ref == 'main'",
    ] {
        assert!(cond.contains(want), "조건에 `{want}`가 없다: {cond}");
    }
    assert!(
        !cond.contains("develop"),
        "조건이 develop에서도 돈다: {cond}"
    );
}

#[test]
fn the_release_procedure_runs_the_same_script() {
    for doc in [
        "docs/dev-guide/release.md",
        "docs/dev-guide/plugin-packaging.md",
    ] {
        let text = read(doc);
        assert!(
            text.contains("bash scripts/release-epaint-check.sh"),
            "{doc}에 릴리스 검사 명령이 없다"
        );
    }
}
