//! 공식 플러그인 받기(`scripts/fetch-official-plugins.sh`)의 종료 코드 계약을 셸 시험
//! (`scripts/tests/fetch-official-plugins.sh`)으로 실행한다. 셸 시험은 이 시험이 빌드한 `official-plugins`
//! 실행 파일을 쓰고 curl·검증 예제는 스텁으로 둔다. 실행 비트와 스텁 실행에 기대므로 Unix에서만 돈다.
//! 태그 실행이 미리보기 판을 넘기지 않는지는 `release.yml` 원문으로 본다(모든 플랫폼).

use tasty_doc_guards::local_path::LocalPathExt as _;
#[cfg(unix)]
#[test]
fn fetch_exit_codes_follow_the_resolver_contract() {
    use tasty_doc_guards::repo_root;
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("fetch-official-plugins");
    let output = tasty_doc_guards::git_env::command("bash")
        .arg(repo_root().join_local("scripts/tests/fetch-official-plugins.sh"))
        .arg(repo_root())
        .arg(scratch.path())
        .env(
            "TASTY_OFFICIAL_PLUGINS_BIN",
            env!("CARGO_BIN_EXE_official-plugins"),
        )
        .env_remove("TASTY_VALIDATE_PLUGIN_DIRS_BIN")
        .output()
        .expect("run fetch shell test");
    assert!(
        output.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 태그 실행(`release.yml` push)은 언제나 체크아웃의 실제 판으로 받는다. 미리보기 판 인자·변수가
/// 그 워크플로에 나오면 실패한다. 수동 실행의 미리보기 경로를 따로 두면 이 시험을 push 경로 잡으로 좁힌다.
#[test]
fn the_release_workflow_never_passes_a_preview_version() {
    let path = tasty_doc_guards::repo_root().join_local(".github/workflows/release.yml");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}를 읽지 못했다: {e}", path.display()));
    for needle in ["--preview-tasty-version", "TASTY_PREVIEW_TASTY_VERSION"] {
        let lines: Vec<usize> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.contains(needle))
            .map(|(i, _)| i + 1)
            .collect();
        assert!(
            lines.is_empty(),
            "release.yml 이 미리보기 판({needle})을 넘긴다: 줄 {lines:?}"
        );
    }
}

/// 배포 패키징의 Bash 이중 확인(`scripts/lib/bundled-plugins.sh`의 `fetch_bundled_plugins`)과 받기 단계의
/// `official-plugins presigned`가 같은 트리에 같은 판정을 내린다: 대소문자 무시 일반 파일 `.sig`는 둘 다 거부,
/// 이름만 `.sig`인 폴더는 둘 다 통과. 받기 스크립트 자리에는 트리를 만드는 스텁을 둔다.
#[cfg(unix)]
#[test]
fn the_bash_packaging_signature_check_agrees_with_presigned() {
    use std::process::Command;
    use tasty_doc_guards::repo_root;
    let scratch = tasty_doc_guards::temp_scratch::Scratch::new("bundled-plugins-presigned");
    let fake_root = scratch.path().join_local("root");
    std::fs::create_dir_all(fake_root.join_local("scripts")).expect("mkdir");
    let stub = fake_root.join_local("scripts/fetch-official-plugins.sh");
    std::fs::write(
        &stub,
        "#!/usr/bin/env bash\nout=\"\"\nwhile [ $# -gt 0 ]; do case \"$1\" in --out) out=\"$2\"; shift 2 ;; *) shift ;; esac; done\n\
         mkdir -p \"$out/com.tasty.a/lang\"\nprintf 'id = \"com.tasty.a\"\\n' > \"$out/com.tasty.a/tasty-plugin.toml\"\n\
         case \"$FAKE_SIG\" in\n  dir) mkdir -p \"$out/com.tasty.a/lang/extra.sig\" ;;\n  file) printf x > \"$out/com.tasty.a/lang/extra.SIG\" ;;\nesac\n",
    )
    .expect("write stub");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let lib = repo_root().join_local("scripts/lib/bundled-plugins.sh");
    for (case, want_ok) in [("none", true), ("dir", true), ("file", false)] {
        let tree = scratch.path().join_local(format!("tree-{case}"));
        let made = tasty_doc_guards::git_env::command("bash")
            .arg(&stub)
            .args(["--out"])
            .arg(&tree)
            .env("FAKE_SIG", case)
            .status()
            .expect("run stub");
        assert!(made.success(), "{case}: stub failed");
        let presigned = Command::new(env!("CARGO_BIN_EXE_official-plugins"))
            .args(["presigned", "--dir"])
            .arg(&tree)
            .output()
            .expect("run presigned");
        assert_eq!(
            presigned.status.code(),
            Some(if want_ok { 0 } else { 1 }),
            "{case}: presigned {}",
            String::from_utf8_lossy(&presigned.stderr)
        );
        let packaging = tasty_doc_guards::git_env::command("bash")
            .arg("-c")
            .arg("set -euo pipefail; . \"$1\"; fetch_bundled_plugins linux-x64")
            .arg("bash")
            .arg(&lib)
            .current_dir(&fake_root)
            .env("FAKE_SIG", case)
            .output()
            .expect("run bundled-plugins");
        assert_eq!(
            packaging.status.success(),
            want_ok,
            "{case}: bundled-plugins {}",
            String::from_utf8_lossy(&packaging.stderr)
        );
    }
}
