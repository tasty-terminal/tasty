//! 행↔포크 대조 래퍼(`scripts/release-fork-check.sh`)의 종료 코드를 셸 시험
//! (`scripts/tests/release-fork-check.sh`)으로 실행한다. cargo는 스텁이라 실제 포크를 보지 않는다.
//! 통과 줄이 정확히 하나인지, 준비 실패·객체 없음이 3이고 mismatch만 1인지 본다. Unix에서만 돈다.

#[cfg(unix)]
use tasty_doc_guards::local_path::LocalPathExt as _;
#[cfg(unix)]
#[test]
fn the_fork_check_wrapper_needs_one_pass_and_tells_defects_from_environment() {
    use tasty_doc_guards::repo_root;
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("release-fork-check");
    let output = tasty_doc_guards::git_env::command("bash")
        .arg(repo_root().join_local("scripts/tests/release-fork-check.sh"))
        .arg(repo_root())
        .arg(scratch.path())
        .output()
        .expect("run release-fork-check shell test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.matches("ok   ").count() >= 11,
        "stdout={stdout}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}
