//! 릴리스와 Build Check가 공식 플러그인 해석기(`scripts/resolve-official-plugins.sh`)의 잠금을 번들하는 배선.
//!
//! 해석은 워크플로 실행마다 한 번 하고, 고른 잠금은 아티팩트 `official-plugins-lock`으로 빌드 잡에 넘긴다.
//! 빌드 잡은 그 경로를 `TASTY_OFFICIAL_PLUGINS_LOCK`에 두고, 패키징의 받기 스크립트가 그 값을 기본 잠금으로 읽는다
//! (docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절). 배선이 빠지면 패키지가 개발용 잠금의 플러그인을
//! 조용히 번들하므로 원문에서 확인한다. 실제 실행 결과는 보지 않는다.

use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::repo_root;

const RELEASE: &str = ".github/workflows/release.yml";
const BUILD_CHECK: &str = ".github/workflows/build-check.yml";
const FORK_CHECK: &str = "bash scripts/release-fork-check.sh";
const RESOLVE: &str = "bash scripts/resolve-official-plugins.sh";
const LOCK_ARTIFACT: &str = "name: official-plugins-lock\n";
const LOCK_ENV: &str = "TASTY_OFFICIAL_PLUGINS_LOCK=";
const RELEASE_BUILDS: [(&str, &str); 5] = [
    ("build-macos", "scripts/build-macos-dmg.sh"),
    ("build-windows", "./scripts/build-windows.ps1 -Arch x64"),
    (
        "build-windows-arm64",
        "./scripts/build-windows.ps1 -Arch arm64",
    ),
    ("build-linux-x64", "scripts/build-linux.sh"),
    ("build-linux-arm64", "scripts/build-linux.sh"),
];
/// 태그 실행이 패키지를 다시 쓰는 잡. Build Check에도 같은 이름으로 있다.
const REUSED_BUILDS: [&str; 3] = ["build-macos", "build-windows", "build-linux-x64"];

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

/// 2칸 들여쓴 잡 하나의 본문(머리줄 포함, 다음 잡 머리 전까지). 주석 줄은 뺀다.
fn job(workflow: &str, name: &str) -> String {
    let head = format!("  {name}:");
    let is_head = |l: &str| l.starts_with("  ") && !l.starts_with("   ");
    let mut lines = workflow
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .skip_while(|l| *l != head);
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("잡 {name}을 찾지 못했다"));
    std::iter::once(first)
        .chain(lines.take_while(|l| !is_head(l)))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// 잡을 `      - `로 시작하는 스텝으로 나눈다. 첫 조각(잡 머리)은 뺀다.
fn steps(job: &str) -> Vec<&str> {
    job.split("\n      - ").skip(1).collect()
}

/// `needle`이 든 스텝의 순번. 정확히 하나여야 한다.
fn at(what: &str, steps: &[&str], needle: &str) -> usize {
    let hits: Vec<usize> = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.contains(needle))
        .map(|(i, _)| i)
        .collect();
    let [one] = hits[..] else {
        panic!(
            "{what}에 `{needle}` 스텝이 {}개다(하나여야 한다)",
            hits.len()
        );
    };
    one
}

fn assert_no_key(what: &str, step: &str, keys: &[&str]) {
    for key in keys {
        assert!(
            !step.lines().any(|l| l.trim_start().starts_with(key)),
            "{what} 스텝에 `{key}`가 있다:\n{step}"
        );
    }
}

/// 전체 이력 checkout → Cargo PATH → 포크 대조 → 해석 → 잠금 아티팩트 순서와, 실패를 숨기는 키가 없는지 본다.
/// 해석 스텝의 순번과 잠금을 올리는 스텝의 순번을 돌려준다.
fn check_resolving_job(file: &str, name: &str, steps: &[&str]) -> (usize, usize) {
    let what = format!("{file} {name}");
    assert!(
        steps[0].contains("actions/checkout@") && steps[0].contains("fetch-depth: 0"),
        "{what}의 첫 스텝이 전체 이력 checkout이 아니다. 하한 계산이 옛 태그를 읽지 못한다"
    );
    let path = at(&what, steps, "$HOME/.cargo/bin");
    let fork = at(&what, steps, FORK_CHECK);
    let resolve = at(&what, steps, RESOLVE);
    let keep = at(&what, steps, LOCK_ARTIFACT);
    assert!(
        path < fork && fork < resolve && resolve < keep,
        "{what}의 순서가 PATH({path}) → 포크 대조({fork}) → 해석({resolve}) → 잠금 올리기({keep})가 아니다"
    );
    assert_no_key(&what, steps[fork], &["if:", "continue-on-error:"]);
    assert_no_key(&what, steps[resolve], &["continue-on-error:"]);
    assert_no_key(&what, steps[keep], &["if:", "continue-on-error:"]);
    assert!(
        steps[keep].contains("actions/upload-artifact@")
            && steps[keep].contains("/official-plugins/official-plugins.lock.toml")
            && steps[keep].contains("if-no-files-found: error"),
        "{what}가 해석 잠금을 올리지 않는다:\n{}",
        steps[keep]
    );
    (resolve, keep)
}

/// 빌드 잡은 잠금을 받아 환경변수에 둔 뒤에만 재사용·빌드 스텝을 돈다.
fn check_building_job(file: &str, name: &str, steps: &[&str], build: &str) {
    let what = format!("{file} {name}");
    let checkout = at(&what, steps, "actions/checkout@");
    let download = at(&what, steps, LOCK_ARTIFACT);
    let export = at(&what, steps, LOCK_ENV);
    let build = at(&what, steps, build);
    assert!(
        steps[download].contains("actions/download-artifact@"),
        "{what}가 해석 잠금을 받지 않는다:\n{}",
        steps[download]
    );
    assert!(
        steps[export].contains("GITHUB_ENV"),
        "{what}가 잠금 경로를 뒤 스텝에 넘기지 않는다:\n{}",
        steps[export]
    );
    assert!(
        checkout < download && download < export && export < build,
        "{what}의 순서가 checkout({checkout}) → 받기({download}) → 환경변수({export}) → 빌드({build})가 아니다"
    );
    for i in [download, export] {
        assert_no_key(&what, steps[i], &["if:", "continue-on-error:"]);
    }
    if let Some(reuse) = steps
        .iter()
        .position(|s| s.contains("release-reuse-packages.sh fetch"))
    {
        assert!(export < reuse, "{what}의 재사용이 잠금보다 앞에 있다");
    }
}

#[test]
fn the_tag_run_resolves_the_plugins_before_it_creates_the_draft() {
    let wf = read(RELEASE);
    let create = job(&wf, "create-release");
    let steps_ = steps(&create);
    let (resolve, keep) = check_resolving_job(RELEASE, "create-release", &steps_);
    assert!(
        steps_[resolve].contains(
            "if: github.event_name == 'push' || steps.resume.outputs.resolution == 'absent'"
        ),
        "태그 push와 해석 기록이 없는 초안에서 해석하지 않는다:\n{}",
        steps_[resolve]
    );
    let draft = at("create-release", &steps_, "gh release create ");
    assert!(keep < draft, "잠금 아티팩트를 draft 생성 뒤에 올린다");
    assert!(
        steps_[draft].contains("official-plugins-resolution.tar.gz"),
        "draft에 해석 기록을 붙이지 않는다:\n{}",
        steps_[draft]
    );
    let resume = at("create-release", &steps_, "release-resume.sh plan");
    let plan_step = steps_[resume];
    let lock = plan_step
        .find("release-resume.sh lock")
        .expect("이어 배포가 초안의 잠금을 꺼내지 않는다");
    let checkout = plan_step
        .find("git checkout --detach")
        .expect("태그 checkout");
    assert!(
        lock < checkout && resume < resolve,
        "초안의 잠금을 태그 checkout이나 해석보다 늦게 꺼낸다"
    );
}

#[test]
fn a_run_without_a_tag_resolves_the_plugins_in_its_own_job() {
    let release = read(RELEASE);
    let preview = job(&release, "resolve-preview");
    assert!(
        preview.contains("if: github.event_name == 'workflow_dispatch' && inputs.resume_tag == ''"),
        "resolve-preview가 태그 없는 수동 실행에서만 돌지 않는다"
    );
    let build_check = read(BUILD_CHECK);
    let plugins = job(&build_check, "resolve-plugins");
    for (file, name, body) in [
        (RELEASE, "resolve-preview", &preview),
        (BUILD_CHECK, "resolve-plugins", &plugins),
    ] {
        let steps_ = steps(body);
        let (resolve, _) = check_resolving_job(file, name, &steps_);
        assert_no_key(name, steps_[resolve], &["if:"]);
        // 패키징은 Cargo.toml 판으로 최소 판을 판정하므로 다른 목표 판으로 고르지 않는다.
        for flag in ["--target-version", "--version-mode"] {
            assert!(!body.contains(flag), "{name}이 {flag}를 넘긴다");
        }
    }
}

#[test]
fn every_package_job_bundles_the_resolved_lock() {
    let release = read(RELEASE);
    let build_check = read(BUILD_CHECK);
    for (name, build) in RELEASE_BUILDS {
        let body = job(&release, name);
        assert!(
            body.contains("    needs: [create-release, resolve-preview]\n"),
            "{name}이 해석하는 두 잡을 needs로 두지 않는다"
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
        check_building_job(RELEASE, name, &steps(&body), build);
        if REUSED_BUILDS.contains(&name) {
            let body = job(&build_check, name);
            assert!(
                body.contains("    needs: resolve-plugins\n"),
                "build-check.yml {name}이 resolve-plugins를 needs로 두지 않는다"
            );
            check_building_job(BUILD_CHECK, name, &steps(&body), build);
        }
    }
    let publish = job(&release, "publish-release");
    let needs = publish
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("needs:"))
        .expect("publish-release needs");
    for name in std::iter::once("create-release").chain(RELEASE_BUILDS.map(|(n, _)| n)) {
        assert!(
            needs.contains(name),
            "publish-release가 {name}을 needs로 두지 않는다: {needs}"
        );
    }
}

/// 같은 태그의 두 실행이 함께 돌면 해석 기록 없는 초안에 서로 다른 플러그인의 묶음과 패키지를 섞어 올릴 수 있다.
#[test]
fn runs_of_the_same_tag_do_not_overlap() {
    let wf = read(RELEASE);
    let block: Vec<&str> = wf
        .lines()
        .skip_while(|l| *l != "concurrency:")
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .map(str::trim)
        .collect();
    let group = block
        .iter()
        .find(|l| l.starts_with("group:"))
        .expect("release.yml 최상위에 concurrency 그룹이 없다");
    for part in [
        "inputs.resume_tag ||",
        "(github.event_name == 'push' && github.ref_name) ||",
        "github.run_id",
    ] {
        assert!(
            group.contains(part),
            "concurrency 그룹에 `{part}`가 없다: {group}"
        );
    }
    assert!(
        block.contains(&"cancel-in-progress: false"),
        "진행 중인 릴리스를 취소할 수 있다: {block:?}"
    );
}

/// 패키징을 하는 잡이 늘면 위 목록에 없는 잡이 개발용 잠금을 번들할 수 있다.
#[test]
fn no_other_job_builds_packages() {
    for (file, want) in [
        (RELEASE, RELEASE_BUILDS.len()),
        (BUILD_CHECK, REUSED_BUILDS.len()),
    ] {
        let text = read(file);
        let builds = text
            .lines()
            .filter(|l| {
                let l = l.trim_start();
                l.starts_with("run: bash scripts/build-") || l.starts_with("run: ./scripts/build-")
            })
            .count();
        assert_eq!(builds, want, "{file}의 패키징 스텝 수");
    }
}
