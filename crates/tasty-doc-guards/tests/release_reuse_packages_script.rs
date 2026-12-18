//! Build Check 패키지 재사용 도구(`scripts/release-reuse-packages.sh`)를 셸 시험
//! (`scripts/tests/release-reuse-packages.sh`)으로 실행한다. gh는 스텁이라 실제 GitHub를 보지 않는다.
//! 파일 이름은 실제 `release.yml`의 업로드 줄에서 읽으므로, 그 줄의 꼴이 바뀌어 이름을 읽지 못하면 여기서 실패한다.
//! 아티팩트가 맞을 때만 다시 쓰고, 없거나 검증에 실패하면 dist에 파일을 두지 않고 빌드로 돌아가는지 본다. Unix에서만 돈다.

#[cfg(unix)]
use tasty_doc_guards::local_path::LocalPathExt as _;
#[cfg(unix)]
#[test]
fn packages_are_reused_only_when_the_artifact_matches_the_upload_list() {
    use tasty_doc_guards::repo_root;
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("release-reuse-packages");
    let output = tasty_doc_guards::git_env::command("bash")
        .arg(repo_root().join_local("scripts/tests/release-reuse-packages.sh"))
        .arg(repo_root())
        .arg(scratch.path())
        .output()
        .expect("run release-reuse-packages shell test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.matches("ok   ").count() >= 29,
        "stdout={stdout}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}
