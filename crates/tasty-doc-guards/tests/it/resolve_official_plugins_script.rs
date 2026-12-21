//! 공식 플러그인 해석 래퍼(`scripts/resolve-official-plugins.sh`)를 셸 시험
//! (`scripts/tests/resolve-official-plugins.sh`)으로 실행한다. 셸 시험은 합성 체크아웃과 합성 Release를 만들고
//! gh·curl·검증 예제를 스텁으로 둔 채, 이 시험이 빌드한 `official-plugins`로 고르기·감사 묶음·결과 분류·
//! 목록 페이지·하한·미리보기 판을 본다. 계약 행 값은 이 크레이트의 `epaint_fork::ACTIVE`를 넘긴다.
//! 실행 비트와 스텁 실행에 기대므로 Unix에서만 돈다.

#[cfg(unix)]
use tasty_doc_guards::local_path::LocalPathExt as _;
#[cfg(unix)]
#[test]
fn the_resolver_picks_classifies_and_records() {
    use tasty_doc_guards::epaint_fork::ACTIVE;
    use tasty_doc_guards::repo_root;
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("resolve-official-plugins");
    let output = tasty_doc_guards::git_env::command("bash")
        .arg(repo_root().join_local("scripts/tests/resolve-official-plugins.sh"))
        .arg(repo_root())
        .arg(scratch.path())
        .env(
            "TASTY_OFFICIAL_PLUGINS_BIN",
            env!("CARGO_BIN_EXE_official-plugins"),
        )
        .env("FAKE_EPAINT_VERSION", ACTIVE.version)
        .env("FAKE_EPAINT_SOURCE", ACTIVE.source)
        .env("FAKE_EPAINT_TREE", ACTIVE.vendor_tree)
        .env_remove("TASTY_VALIDATE_PLUGIN_DIRS_BIN")
        .env_remove("TASTY_OFFICIAL_PLUGINS_REPO")
        .env_remove("TASTY_RELEASE_REPO")
        .output()
        .expect("run resolve shell test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "stdout={stdout}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    // 사례가 실제로 돌았는지: 각 사례는 `ok   ` 줄을 하나 낸다.
    assert!(
        stdout.lines().filter(|l| l.starts_with("ok   ")).count() >= 21,
        "{stdout}"
    );
}
