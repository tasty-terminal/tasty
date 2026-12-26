//! 초안에서 멈춘 릴리스를 이어서 배포하는 도구(`scripts/release-resume.sh`)와 `release.yml`의 배선.
//! 셸 시험(`scripts/tests/release-resume.sh`)은 스텁 gh로 돌아 실제 GitHub를 보지 않는다. Unix에서만 돈다.

use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::repo_root;

const BUILD_JOBS: [&str; 5] = [
    "build-macos",
    "build-windows",
    "build-windows-arm64",
    "build-linux-x64",
    "build-linux-arm64",
];

#[cfg(unix)]
#[test]
fn only_missing_jobs_are_built_and_only_a_complete_draft_is_published() {
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("release-resume");
    let output = tasty_doc_guards::git_env::command("bash")
        .arg(repo_root().join_local("scripts/tests/release-resume.sh"))
        .arg(repo_root())
        .arg(scratch.path())
        .output()
        .expect("run release-resume shell test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.matches("ok   ").count() >= 16,
        "stdout={stdout}\nstderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 잡 머리(`  이름:`)부터 다음 잡 머리 전까지.
fn job(workflow: &str, name: &str) -> String {
    let head = format!("  {name}:");
    let is_head = |l: &str| l.starts_with("  ") && !l.starts_with("   ") && !l.starts_with("  #");
    let mut lines = workflow.lines().skip_while(|l| *l != head);
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("잡 {name}을 찾지 못했다"));
    std::iter::once(first)
        .chain(lines.take_while(|l| !is_head(l)))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_build_job_builds_the_tag_commit_and_skips_itself_by_name() {
    let workflow = std::fs::read_to_string(repo_root().join_local(".github/workflows/release.yml"))
        .expect("release.yml");
    for name in BUILD_JOBS {
        let body = job(&workflow, name);
        for want in [
            format!(
                "!contains(needs.create-release.outputs.skip_jobs, ',{name},')) || (github.event_name == 'workflow_dispatch' && inputs.resume_tag == '')"
            ),
            "ref: ${{ needs.create-release.outputs.commit }}".to_string(),
        ] {
            assert!(body.contains(&want), "{name}에 `{want}`가 없다");
        }
        let draft = body
            .find("--json isDraft")
            .unwrap_or_else(|| panic!("{name}이 업로드 전에 초안인지 확인하지 않는다"));
        let upload = body
            .find("gh release upload ")
            .unwrap_or_else(|| panic!("{name}에 업로드 줄이 없다"));
        assert!(draft < upload, "{name}의 초안 확인이 업로드 뒤에 있다");
    }
    let publish = job(&workflow, "publish-release");
    let verify = publish
        .find("scripts/release-resume.sh verify")
        .expect("publish-release가 초안을 확인하지 않는다");
    let open = publish.find("--draft=false").expect("공개 명령");
    assert!(verify < open, "초안 확인이 공개 뒤에 있다");
    for want in [
        "needs.create-release.result == 'success'",
        "!contains(needs.*.result, 'failure')",
        "!contains(needs.*.result, 'cancelled')",
    ] {
        assert!(publish.contains(want), "publish-release에 `{want}`가 없다");
    }
}
