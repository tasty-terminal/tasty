//! CI 작업 트리 준비 스크립트(scripts/ci-prepare-workspace.sh)의 판정과 정리를 임시 git 저장소로 고정한다.
//! 판정 경계는 df 없이 `--decide`로 재고, 본 실행은 임계값 0(유지)과 아주 큰 값(삭제)으로 df 값과 무관하게 만든다.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

use tasty_doc_guards::git_env::command;

const SCRIPT: &str = "scripts/ci-prepare-workspace.sh";
const MARKER: &str = "target/.ci-cache-day";

fn script_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join_local(SCRIPT)
}

fn decide(args: &[&str]) -> (i32, String) {
    let out = command("bash")
        .arg(script_src())
        .arg("--decide")
        .args(args)
        .output()
        .expect("bash 실행");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
    )
}

#[test]
fn decide_wipes_at_or_below_the_threshold_and_keeps_above_it() {
    let today = "2026-11-23";
    assert_eq!(
        decide(&[today, today, "1", "99", "100"]),
        (0, "wipe low-disk".into())
    );
    assert_eq!(
        decide(&[today, today, "1", "100", "100"]),
        (0, "wipe low-disk".into())
    );
    assert_eq!(
        decide(&[today, today, "1", "101", "100"]),
        (0, "keep cached".into())
    );
}

#[test]
fn decide_wipes_once_a_day_and_when_the_marker_is_missing() {
    let today = "2026-11-23";
    assert_eq!(
        decide(&[today, "2026-11-22", "1", "999", "100"]),
        (0, "wipe first-of-day".into())
    );
    assert_eq!(
        decide(&[today, "-", "1", "999", "100"]),
        (0, "wipe no-marker".into())
    );
    assert_eq!(
        decide(&[today, "-", "0", "1", "100"]),
        (0, "none target-absent".into())
    );
    assert_eq!(
        decide(&[today, "2026-11-22", "0", "1", "100"]).1,
        "none target-absent"
    );
}

#[test]
fn decide_rejects_malformed_numbers() {
    assert_eq!(decide(&["2026-11-23", "-", "1", "x", "100"]).0, 2);
    assert_eq!(decide(&["2026-11-23", "-", "1"]).0, 2);
    assert_eq!(decide(&["2026-11-23", "-", "2", "1", "100"]).0, 2);
    assert_eq!(
        decide(&["2026-11-23", "-", "1", "1234567890123456789", "100"]).0,
        2
    );
}

/// 앞자리 0은 10진수로 읽는다. 8진수로 읽으면 0101(65)이 0100(64)보다 커지지 않거나 090에서 산술 오류가 난다.
#[test]
fn decide_reads_leading_zeros_as_decimal() {
    let today = "2026-11-23";
    assert_eq!(
        decide(&[today, today, "1", "0100", "099"]),
        (0, "keep cached".into())
    );
    assert_eq!(
        decide(&[today, today, "1", "090", "0100"]),
        (0, "wipe low-disk".into())
    );
}

struct Repo {
    dir: tempfile::TempDir,
    root: PathBuf,
}

fn git(root: &Path, args: &[&str]) {
    let st = command("git")
        .current_dir(root)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("git 실행");
    assert!(st.success(), "git {args:?} 실패");
}

fn repo() -> Repo {
    repo_at("r")
}

/// 임시 디렉토리 아래 `rel`(공백 포함 가능)에 저장소를 만든다.
fn repo_at(rel: &str) -> Repo {
    let dir = tempfile::tempdir().expect("임시 디렉토리");
    let root = dir.path().join_local(rel);
    fs::create_dir_all(root.join_local("scripts")).expect("scripts");
    fs::copy(script_src(), root.join_local(SCRIPT)).expect("스크립트 복사");
    fs::write(root.join_local(".gitignore"), "target/\n*.sig\n").expect(".gitignore");
    fs::write(root.join_local("tracked.txt"), "committed\n").expect("추적 파일");
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "init",
        ],
    );
    Repo { dir, root }
}

fn put(root: &Path, rel: &str) {
    let p = root.join_local(rel);
    fs::create_dir_all(p.parent().expect("부모")).expect("폴더");
    fs::write(p, "x").expect("파일");
}

fn run(root: &Path, min_free_gb: &str) -> (i32, String) {
    run_with(root, min_free_gb, None)
}

/// `df_line`이 있으면 PATH 앞에 그 한 줄을 데이터 행으로 내는 가짜 df를 둔다.
fn run_with(root: &Path, min_free_gb: &str, df_line: Option<&str>) -> (i32, String) {
    let stubs: Vec<(&str, String)> = df_line
        .map(|line| {
            (
                "df",
                format!(
                    "#!/bin/sh\nprintf '%s\\n' 'Filesystem 1024-blocks Used Available Capacity Mounted on' '{line}'\n"
                ),
            )
        })
        .into_iter()
        .collect();
    run_stubbed(root, min_free_gb, &stubs, &[])
}

/// PATH 앞의 폴더에 `stubs`(이름, 셸 스크립트)를 두고 `envs`를 더해 준비 스크립트를 돌린다.
fn run_stubbed(
    root: &Path,
    min_free_gb: &str,
    stubs: &[(&str, String)],
    envs: &[(&str, &str)],
) -> (i32, String) {
    run_stubbed_in(root, root, min_free_gb, stubs, envs)
}

/// `cwd`에서 준비 스크립트를 돌린다. 스텁 폴더는 `root` 옆에 둔다. `envs`의 PWD로 bash의 논리 경로를 정할 수 있다.
fn run_stubbed_in(
    cwd: &Path,
    root: &Path,
    min_free_gb: &str,
    stubs: &[(&str, String)],
    envs: &[(&str, &str)],
) -> (i32, String) {
    let mut cmd = command("bash");
    cmd.current_dir(cwd)
        .arg(SCRIPT)
        .env("TASTY_CI_CACHE_MIN_FREE_GB", min_free_gb)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if !stubs.is_empty() {
        let fake_bin = root.parent().expect("부모").join_local("fake-bin");
        fs::create_dir_all(&fake_bin).expect("fake-bin");
        for (name, body) in stubs {
            tasty_test_support::write_executable(&fake_bin.join_local(name), body).expect("스텁");
        }
        let path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}:{path}", fake_bin.display()));
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("bash 실행");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

/// PATH에서 실행 가능한 `name`을 찾는다. 스텁이 진짜 명령으로 넘길 때 쓴다.
fn real_command(name: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|d| d.join_local(name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
        .unwrap_or_else(|| panic!("PATH 에 실행 가능한 {name} 이 없다"))
        .display()
        .to_string()
}

/// 자정을 넘기면 오늘이 바뀌므로 스크립트와 같은 명령으로 읽는다.
fn today() -> String {
    let out = command("date").arg("+%F").output().expect("date");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn marker(root: &Path) -> Option<String> {
    fs::read_to_string(root.join_local(MARKER))
        .ok()
        .map(|s| s.trim().to_string())
}

/// 표지가 오늘이고 여유가 충분하면 루트 target의 cargo 산출물은 남고, 그 밖의 미추적·무시 파일과
/// target 안의 cargo 밖 상태(번들·잠금·스테이징·스냅숏·대조 폴더)는 지워진다.
#[test]
fn a_cached_run_keeps_cargo_outputs_and_clears_everything_else() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, MARKER);
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    let kept = [
        "target/debug/deps/libfoo.rlib",
        "target/release/deps/bar",
        "target/official-plugins/v1/linux-x64/a.tar.gz",
    ];
    let cleared = [
        "target/debug/builtin-plugins/old-id/tasty-plugin.toml",
        "target/debug/builtin-plugins.lock",
        "target/debug/builtin-plugins.lock.123.456",
        "target/debug/.official-plugins-stage.ab12/x",
        "target/debug/test-bundle-links/0123/x",
        "target/x86_64-pc-windows-gnu/debug/builtin-plugins/id/x",
        "target/official-plugin-fixtures-sync/x",
        "target/official-plugin-fixtures-sync.lock",
        "crates/removed-crate/tasty-plugin.toml.sig",
        "crates/kept/target/debug/x",
        "dist/pkg.tar.gz",
        "untracked.txt",
    ];
    for p in kept.iter().chain(cleared.iter()) {
        put(root, p);
    }
    fs::write(
        root.join_local("tracked.txt"),
        "modified by an earlier job\n",
    )
    .expect("수정");

    let (code, log) = run(root, "0");
    // 실행 도중 날짜가 바뀌었으면 판정 대상이 아니므로 다시 준비해 한 번 더 잰다.
    // 재시도는 시계로만 정한다. 스크립트가 남긴 표지로 정하면 표지를 잃는 회귀가 끝없는 재귀가 된다.
    if today() != day {
        return a_cached_run_keeps_cargo_outputs_and_clears_everything_else();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=keep reason=cached"), "{log}");
    for p in kept {
        assert!(
            root.join_local(p).exists(),
            "남아야 할 {p}가 지워졌다\n{log}"
        );
    }
    for p in cleared {
        assert!(
            !root.join_local(p).exists(),
            "지워야 할 {p}가 남았다\n{log}"
        );
    }
    assert_eq!(
        fs::read_to_string(root.join_local("tracked.txt")).expect("추적 파일"),
        "committed\n",
        "이전 잡이 바꾼 추적 파일이 되돌아가지 않았다"
    );
    assert_eq!(marker(root).as_deref(), Some(day.as_str()));
}

#[test]
fn a_stale_marker_wipes_target_and_records_today() {
    let r = repo();
    let root = &r.root;
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), "2000-01-01\n").expect("표지");
    let (code, log) = run(root, "0");
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=wipe reason=first-of-day"), "{log}");
    assert!(!root.join_local("target/debug").exists(), "{log}");
    assert_eq!(marker(root), Some(today()));
}

#[test]
fn a_missing_marker_wipes_target() {
    let r = repo();
    let root = &r.root;
    put(root, "target/debug/deps/libfoo.rlib");
    let (code, log) = run(root, "0");
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=wipe reason=no-marker"), "{log}");
    assert!(!root.join_local("target/debug").exists(), "{log}");
    assert_eq!(marker(root), Some(today()));
}

/// release·build-check의 checkout이 target을 통째로 지운 뒤의 상태다. 다음 잡은 표지를 새로 쓴다.
#[test]
fn an_absent_target_starts_a_new_day_marker() {
    let r = repo();
    let root = &r.root;
    let (code, log) = run(root, "0");
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=none reason=target-absent"), "{log}");
    assert_eq!(marker(root), Some(today()));
}

#[test]
fn low_free_space_wipes_target() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    // 어떤 볼륨의 여유도 이 값(GB)을 넘지 않는다.
    let (code, log) = run(root, "999999999");
    if today() != day {
        return low_free_space_wipes_target();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=wipe reason=low-disk"), "{log}");
    assert!(!root.join_local("target/debug").exists(), "{log}");
}

#[test]
fn a_failed_wipe_removes_the_marker_and_fails() {
    use std::os::unix::fs::PermissionsExt;
    let r = repo();
    let root = &r.root;
    put(root, "target/locked/file");
    fs::write(root.join_local(MARKER), "2000-01-01\n").expect("표지");
    // root 는 권한을 무시해 쓰기 금지 폴더도 지우므로 이 재현을 건너뛴다.
    // 같은 계약은 rm 스텁 시험(a_stubbed_rm_failure_removes_the_marker_and_fails)이 root 에서도 잰다.
    // SAFETY: geteuid 는 인자 없이 현재 프로세스의 유효 사용자 ID 만 읽는다.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let locked = root.join_local("target/locked");
    let _restore = tasty_test_support::DirModeRestore::of([&locked]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("권한");
    let (code, log) = run(root, "0");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("권한 복원");
    assert_eq!(code, 1, "{log}");
    // 표지를 먼저 지우므로 덜 지운 target에는 표지가 없다. 다음 잡은 no-marker로 다시 지운다.
    assert_eq!(marker(root), None, "{log}");
    assert!(log.contains("The day marker was removed"), "{log}");
}

#[test]
fn a_malformed_threshold_is_a_usage_error() {
    let r = repo();
    let (code, log) = run(&r.root, "150G");
    assert_eq!(code, 2, "{log}");
}

/// target이 링크면 작업 트리 밖을 지울 수 있으므로 손대지 않고 멈춘다.
#[test]
fn a_symlinked_target_is_refused() {
    let r = repo();
    let root = &r.root;
    let outside = r.dir.path().join_local("outside");
    put(&outside, "debug/deps/libfoo.rlib");
    fs::write(outside.join_local(".ci-cache-day"), "2000-01-01\n").expect("표지");
    std::os::unix::fs::symlink(&outside, root.join_local("target")).expect("링크");
    let (code, log) = run(root, "0");
    assert_eq!(code, 2, "{log}");
    assert!(
        outside.join_local("debug/deps/libfoo.rlib").exists(),
        "{log}"
    );
    assert_eq!(
        fs::read_to_string(outside.join_local(".ci-cache-day")).expect("표지"),
        "2000-01-01\n",
        "{log}"
    );
}

/// 남긴 target 안의 프로필 폴더(깊이 1)나 교차 타깃 프로필(깊이 2)이 링크면 링크만 지운다.
/// 링크 대상의 파일은 그대로 두고, 뒤의 스테이징이 그 경로로 링크 대상을 쓰지 않게 링크는 남기지 않는다.
#[test]
fn a_cached_run_removes_symlinked_profile_dirs_without_following_them() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, MARKER);
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    put(root, "target/x86_64-pc-windows-gnu/release/deps/keep");
    let outside = r.dir.path().join_local("outside-profile");
    put(&outside, "builtin-plugins/id/x");
    put(&outside, "builtin-plugins.lock");
    put(&outside, "nested/builtin-plugins/id/x");
    let outside2 = r.dir.path().join_local("outside-cross-profile");
    put(&outside2, "builtin-plugins/id/x");
    std::os::unix::fs::symlink(&outside, root.join_local("target/debug")).expect("링크");
    std::os::unix::fs::symlink(
        &outside2,
        root.join_local("target/x86_64-pc-windows-gnu/debug"),
    )
    .expect("링크");
    let (code, log) = run(root, "0");
    if today() != day {
        return a_cached_run_removes_symlinked_profile_dirs_without_following_them();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=keep reason=cached"), "{log}");
    for p in [
        "builtin-plugins/id/x",
        "builtin-plugins.lock",
        "nested/builtin-plugins/id/x",
    ] {
        assert!(
            outside.join_local(p).exists(),
            "링크 대상의 {p}를 지웠다\n{log}"
        );
    }
    assert!(
        outside2.join_local("builtin-plugins/id/x").exists(),
        "{log}"
    );
    for link in ["target/debug", "target/x86_64-pc-windows-gnu/debug"] {
        assert!(
            fs::symlink_metadata(root.join_local(link)).is_err(),
            "링크 {link}가 남았다\n{log}"
        );
    }
    assert!(
        root.join_local("target/x86_64-pc-windows-gnu/release/deps/keep")
            .exists(),
        "{log}"
    );
}

/// df 데이터 행의 파일시스템·마운트 이름에 공백이 있어도 여유 칸을 읽는다.
/// 칸 번호로 읽으면 사용량(1)을 여유로 읽어 임계 1GB 아래로 판정한다.
#[test]
fn free_space_is_read_from_the_available_column_even_with_spaces_in_names() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    let (code, log) = run_with(
        root,
        "1",
        Some("my fs 999999999999 1 999999999999 1% /mnt/a b"),
    );
    if today() != day {
        return free_space_is_read_from_the_available_column_even_with_spaces_in_names();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=keep reason=cached"), "{log}");
    assert!(log.contains("free_before_gb=1023999"), "{log}");
}

/// 여유가 음수로 보고되면(예약 블록을 넘겨 쓴 볼륨) 여유 없음으로 보고 지운다.
#[test]
fn a_negative_available_value_wipes_target() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    let (code, log) = run_with(root, "0", Some("/dev/x 1000 1008 -8 100% /"));
    if today() != day {
        return a_negative_available_value_wipes_target();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=wipe reason=low-disk"), "{log}");
    assert!(log.contains("free_before_gb=0"), "{log}");
    assert!(!root.join_local("target/debug").exists(), "{log}");
}

/// 링크인 표지는 오늘 날짜를 담고 있어도 표지로 인정하지 않는다. 링크 대상은 건드리지 않는다.
#[test]
fn a_symlinked_marker_is_not_trusted() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    let outside = r.dir.path().join_local("outside-marker");
    fs::write(&outside, format!("{day}\n")).expect("바깥 표지");
    std::os::unix::fs::symlink(&outside, root.join_local(MARKER)).expect("링크");
    let (code, log) = run(root, "0");
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=wipe reason=no-marker"), "{log}");
    assert_eq!(
        fs::read_to_string(&outside).expect("바깥 표지"),
        format!("{day}\n"),
        "{log}"
    );
    assert_eq!(marker(root), Some(today()), "{log}");
}

/// 임계값은 바이트로 비교한다. 1GB(10^9 바이트)에 여유 976563KiB(1000000512바이트)는 임계보다 커서 남기고,
/// 976562KiB(999999488바이트)는 이하라 지운다. GB를 KiB로 올림해 비교하면 앞의 경우도 지운다.
#[test]
fn the_threshold_compares_bytes_at_an_odd_gigabyte() {
    for (avail, want) in [
        ("976563", "action=keep reason=cached"),
        ("976562", "action=wipe reason=low-disk"),
    ] {
        let r = repo();
        let root = &r.root;
        let day = today();
        put(root, "target/debug/deps/libfoo.rlib");
        fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
        let line = format!("/dev/x 9999999 1 {avail} 1% /");
        let (code, log) = run_with(root, "1", Some(&line));
        if today() != day {
            return the_threshold_compares_bytes_at_an_odd_gigabyte();
        }
        assert_eq!(code, 0, "{log}");
        assert!(log.contains(want), "여유 {avail}KiB, 임계 1GB\n{log}");
    }
}

/// 지울 target이 마운트 경계에 걸린 상태를 만들고, 준비가 표지와 파일을 건드리지 않고 멈추는지 본다.
fn assert_mount_boundary_is_refused(stubs: &[(&str, String)]) {
    assert_mount_boundary_is_refused_at("r", stubs);
}

fn assert_mount_boundary_is_refused_at(rel: &str, stubs: &[(&str, String)]) {
    let r = repo_at(rel);
    let root = &r.root;
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), "2000-01-01\n").expect("표지");
    let (code, log) = run_stubbed(root, "0", stubs, &[]);
    assert_eq!(code, 2, "{log}");
    assert!(
        log.contains("a mounted build cache is not supported"),
        "{log}"
    );
    assert!(
        root.join_local("target/debug/deps/libfoo.rlib").exists(),
        "{log}"
    );
    assert_eq!(marker(root).as_deref(), Some("2000-01-01"), "{log}");
}

/// target의 장치 번호가 작업 트리와 다르면(target 자체가 마운트 지점) 거부한다. 장치 판정은 stat 스텁으로 준다.
#[test]
fn a_target_on_another_device_is_refused() {
    let stat = format!(
        "#!/bin/sh\nfor last; do :; done\ncase \"$last\" in */target) echo 2 ;; *) exec {} \"$@\" ;; esac\n",
        real_command("stat")
    );
    assert_mount_boundary_is_refused(&[("stat", stat)]);
}

/// target 아래에 다른 볼륨이 마운트돼 있으면 거부한다. 마운트 목록은 mount 스텁으로 준다.
#[test]
fn a_mount_point_inside_target_is_refused() {
    // 스텁은 준비 스크립트와 같은 작업 폴더에서 돌므로 target의 실제 경로를 실행 중에 읽는다.
    let mount = "#!/bin/sh\nprintf '%s\\n' '/dev/root on / type ext4 (rw)' \"tmpfs on $(cd target && pwd -P)/debug type tmpfs (rw)\"\n".to_string();
    assert_mount_boundary_is_refused(&[("mount", mount)]);
}

/// 작업 트리 경로의 마지막 요소가 링크여도 장치 비교는 실제 경로로 한다. 링크 자체는 다른 장치에 있는 것으로
/// stat 스텁이 답하고, 같은 장치의 일반 target은 그대로 남아야 한다.
#[test]
fn a_symlinked_work_tree_keeps_a_target_on_the_same_device() {
    let r = repo();
    let root = &r.root;
    let link = r.dir.path().join_local("link");
    std::os::unix::fs::symlink(root, &link).expect("작업 트리 링크");
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    let stat = format!(
        "#!/bin/sh\nfor last; do :; done\ncase \"$last\" in */link) echo 2 ;; *) exec {} \"$@\" ;; esac\n",
        real_command("stat")
    );
    // bash는 PWD가 작업 폴더와 같은 곳을 가리키면 논리 경로(링크 이름)를 유지한다.
    let link_s = link.display().to_string();
    let (code, log) = run_stubbed_in(
        &link,
        root,
        "0",
        &[("stat", stat)],
        &[("PWD", link_s.as_str())],
    );
    if today() != day {
        return a_symlinked_work_tree_keeps_a_target_on_the_same_device();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=keep reason=cached"), "{log}");
    assert!(
        root.join_local("target/debug/deps/libfoo.rlib").exists(),
        "{log}"
    );
}

/// macOS(Darwin)로 보이게 하는 uname 스텁.
fn darwin_uname() -> (&'static str, String) {
    ("uname", "#!/bin/sh\necho Darwin\n".to_string())
}

/// macOS의 mount 출력은 type 필드가 없다. 작업 트리 안 `target type logs`라는 폴더에 걸린 마운트를
/// target 자체의 마운트로 잘못 읽으면 안 된다.
#[test]
fn a_macos_mount_whose_path_contains_type_is_not_read_as_target() {
    let r = repo();
    let root = &r.root;
    let day = today();
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), format!("{day}\n")).expect("표지");
    let mount = "#!/bin/sh\nprintf '%s\\n' '/dev/disk1s1 on / (apfs, local, journaled)' \"/dev/disk3s1 on $(pwd -P)/target type logs (apfs, local)\"\n".to_string();
    let (code, log) = run_stubbed(root, "0", &[darwin_uname(), ("mount", mount)], &[]);
    if today() != day {
        return a_macos_mount_whose_path_contains_type_is_not_read_as_target();
    }
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("action=keep reason=cached"), "{log}");
    assert!(
        root.join_local("target/debug/deps/libfoo.rlib").exists(),
        "{log}"
    );
}

/// 작업 트리 경로에 ` type `이 있어도 macOS 형식의 target 아래 마운트를 찾아 거부한다.
#[test]
fn a_macos_mount_inside_target_is_refused_when_the_work_tree_path_contains_type() {
    let mount = "#!/bin/sh\nprintf '%s\\n' '/dev/disk1s1 on / (apfs, local, journaled)' \"/dev/disk3s1 on $(cd target && pwd -P)/debug (apfs, local)\"\n".to_string();
    assert_mount_boundary_is_refused_at("ci type arm/r", &[darwin_uname(), ("mount", mount)]);
}

/// `rm -rf target`만 실패시키는 rm 스텁. 다른 호출은 진짜 rm으로 넘긴다.
const RM_STUB: &str = r##"#!/bin/sh
if [ "$1" = "-rf" ] && [ "$2" = "target" ] && [ "$#" -eq 2 ]; then
    echo "rm stub: refused $*" >&2
    exit 1
fi
exec "$REAL_RM" "$@"
"##;

/// target 본체 삭제가 실패하면 표지는 이미 지워져 있고 스텝은 1로 끝난다. 실패는 명령 스텁으로 주입하므로
/// 권한을 무시하는 root 에서도 잰다.
#[test]
fn a_stubbed_rm_failure_removes_the_marker_and_fails() {
    let r = repo();
    let root = &r.root;
    put(root, "target/debug/deps/libfoo.rlib");
    fs::write(root.join_local(MARKER), "2000-01-01\n").expect("표지");
    let real_rm = real_command("rm");
    let (code, log) = run_stubbed(
        root,
        "0",
        &[("rm", RM_STUB.to_string())],
        &[("REAL_RM", real_rm.as_str())],
    );
    assert_eq!(code, 1, "{log}");
    assert!(log.contains("rm stub: refused -rf target"), "{log}");
    assert!(log.contains("The day marker was removed"), "{log}");
    assert_eq!(marker(root), None, "{log}");
    assert!(
        root.join_local("target/debug/deps/libfoo.rlib").exists(),
        "{log}"
    );
}
