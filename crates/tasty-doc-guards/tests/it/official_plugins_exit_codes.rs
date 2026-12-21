//! `official-plugins`의 `verify`·`unpack`·`presigned`가 공식 플러그인 해석의 종료 코드 계약을 지키는지 본다.
//! 1은 후보 결함, 3은 환경 오류, 4는 `verify`에서 아직 받지 않은 파일만 있음이다
//! (docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절). 해석기는 1만 다음 후보로 넘기고
//! 3은 해석 전체를 멈추므로, 두 종류가 섞이면 네트워크 장애가 후보 탈락으로 보이거나 그 반대가 된다.
//! 합성 아카이브는 시스템 `tar`로 만들고 잠금 파일은 라이브러리의 `generate`로 만든다.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::official_plugins::{
    PLATFORMS, TSV_HEADER, artifact_file, executable_name, generate, render,
};
use tasty_doc_guards::sha256::sha256_hex;
use tasty_doc_guards::temp_scratch::Scratch;

const BIN: &str = env!("CARGO_BIN_EXE_official-plugins");
const ID: &str = "com.tasty.alpha";
const VERSION: &str = "0.2.0";

fn text(out: &Output) -> String {
    format!(
        "status={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

/// 아카이브 하나의 내용. `manifest_extra`는 매니페스트 끝에 붙는 줄, `exec`은 실행 비트다.
struct Spec<'a> {
    platform: &'a str,
    manifest_extra: &'a str,
    #[cfg_attr(not(unix), allow(dead_code))] // 이유: 실행 비트는 Unix에서만 아카이브에 쓴다.
    exec: bool,
}

fn meta(bundle: bool) -> String {
    format!(
        "schema = 1\n\n[release]\nrepository = \"owner/plugins\"\ntag = \"v9.9.9\"\n\
         commit = \"ba234e6e4bc3a7789517ce38cc22a7341f8719e9\"\n\
         tasty_rev = \"e277fce41d9a2db8bf3c14fda8f56dd6415bfcbc\"\n\
         host_api_version = \"1\"\nprotocol_version = \"0.2.16\"\nmanifest_version = 1\n\
         epaint_version = \"0.31.1\"\n\
         epaint_patch_tree = \"37251c43b1d13d12fb6d4c81f3589ace67a0ac12\"\n\
         \n[[plugin]]\nid = \"{ID}\"\nversion = \"{VERSION}\"\nbundle = {bundle}\n"
    )
}

/// `<work>/dl/`에 아카이브를 만들고 그 플랫폼의 해시만 실제 값인 잠금 파일을 `<work>/lock.toml`에 쓴다.
fn fixture(work: &Path, spec: &Spec, bundle: bool) -> (PathBuf, PathBuf) {
    let stage = work.join_local("stage");
    let root = stage.join_local(ID);
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::write(
        root.join_local("tasty-plugin.toml"),
        format!(
            "manifest_version = 1\nid = \"{ID}\"\nversion = \"{VERSION}\"\n{}",
            spec.manifest_extra
        ),
    )
    .expect("write manifest");
    let exe = root.join_local(executable_name(ID, spec.platform).expect("official id"));
    std::fs::write(&exe, "#!/bin/sh\n").expect("write exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if spec.exec { 0o755 } else { 0o644 };
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }
    let dl = work.join_local("dl");
    std::fs::create_dir_all(&dl).expect("mkdir dl");
    let file = artifact_file(ID, VERSION, spec.platform);
    let status = Command::new("tar")
        .current_dir(work)
        .args(["-czf", &format!("dl/{file}"), "-C", "stage", ID])
        .status()
        .expect("run tar");
    assert!(status.success(), "tar -czf {file}");
    let sha = sha256_hex(&std::fs::read(dl.join_local(&file)).expect("read archive"));
    let tsvs: Vec<(String, String)> = PLATFORMS
        .iter()
        .map(|p| {
            let row_sha = if *p == spec.platform {
                sha.clone()
            } else {
                "0".repeat(64)
            };
            (
                format!("plugins-{p}.tsv"),
                format!(
                    "{TSV_HEADER}\n{ID}\t{VERSION}\t{p}\t{}\t{row_sha}\n",
                    artifact_file(ID, VERSION, p)
                ),
            )
        })
        .collect();
    let lock = generate(&meta(bundle), &tsvs).expect("generate");
    let lock_path = work.join_local("lock.toml");
    std::fs::write(&lock_path, render(&lock)).expect("write lock");
    (lock_path, dl)
}

fn run_with_path(path: Option<&Path>, args: &[&str]) -> Output {
    let mut cmd = Command::new(BIN);
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    cmd.args(args).output().expect("run bin")
}

fn verify(lock: &Path, dl: &Path, platform: &str) -> Output {
    run_with_path(
        None,
        &[
            "verify",
            "--lock",
            s(lock),
            "--dir",
            s(dl),
            "--platform",
            platform,
        ],
    )
}

fn unpack(lock: &Path, dl: &Path, out: &Path, platform: &str, extra: &[&str]) -> Output {
    unpack_with_path(None, lock, dl, out, platform, extra)
}

fn unpack_with_path(
    path: Option<&Path>,
    lock: &Path,
    dl: &Path,
    out: &Path,
    platform: &str,
    extra: &[&str],
) -> Output {
    let mut args = vec![
        "unpack",
        "--lock",
        s(lock),
        "--dir",
        s(dl),
        "--out",
        s(out),
        "--platform",
        platform,
    ];
    args.extend_from_slice(extra);
    run_with_path(path, &args)
}

const LINUX: Spec = Spec {
    platform: "linux-x64",
    manifest_extra: "",
    exec: true,
};

#[test]
fn verify_tells_a_mismatch_a_missing_file_and_a_read_error_apart() {
    let scratch = Scratch::new("official-plugins-verify-codes");
    let (lock, dl) = fixture(scratch.path(), &LINUX, true);
    let out = verify(&lock, &dl, "linux-x64");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    let file = dl.join_local(artifact_file(ID, VERSION, "linux-x64"));
    let good = std::fs::read(&file).expect("read");
    std::fs::write(&file, b"changed").expect("write");
    let out = verify(&lock, &dl, "linux-x64");
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("sha256 mismatch: "), "{}", text(&out));

    std::fs::remove_file(&file).expect("rm");
    let out = verify(&lock, &dl, "linux-x64");
    assert_eq!(out.status.code(), Some(4), "{}", text(&out));
    assert!(text(&out).contains("missing: "), "{}", text(&out));

    // 파일 자리에 폴더가 있으면 없음이 아닌 읽기 오류다.
    std::fs::create_dir(&file).expect("mkdir in place");
    let out = verify(&lock, &dl, "linux-x64");
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("unreadable: "), "{}", text(&out));
    std::fs::remove_dir(&file).expect("rmdir");
    std::fs::write(&file, good).expect("restore");
    let out = verify(&lock, &dl, "linux-x64");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
}

#[test]
fn unpack_names_a_listing_failure_a_defect() {
    let scratch = Scratch::new("official-plugins-unpack-listing");
    let (lock, dl) = fixture(scratch.path(), &LINUX, true);
    // 해시를 맞춘 바이트가 아카이브가 아니면 공개된 아카이브 자체의 결함이다.
    let file = dl.join_local(artifact_file(ID, VERSION, "linux-x64"));
    let old = sha256_hex(&std::fs::read(&file).expect("read"));
    std::fs::write(&file, b"not a gzip stream").expect("write");
    let new = sha256_hex(b"not a gzip stream");
    let t = std::fs::read_to_string(&lock).expect("read lock");
    std::fs::write(&lock, t.replace(&old, &new)).expect("write lock");
    let out_dir = scratch.path().join_local("out");
    let out = unpack(&lock, &dl, &out_dir, "linux-x64", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("tar -tzf 실패"), "{}", text(&out));
}

/// `tar`를 실행하지 못하는 것과 풀기(쓰기) 단계의 실패는 환경 오류다.
#[cfg(unix)]
#[test]
fn unpack_names_a_missing_tar_and_a_failing_extraction_environment_errors() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("official-plugins-unpack-env");
    let (lock, dl) = fixture(scratch.path(), &LINUX, true);
    let empty = scratch.path().join_local("empty-path");
    std::fs::create_dir_all(&empty).expect("mkdir");
    let out_dir = scratch.path().join_local("out");
    let out = unpack_with_path(Some(&empty), &lock, &dl, &out_dir, "linux-x64", &[]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(
        text(&out).contains("tar 를 실행하지 못했다"),
        "{}",
        text(&out)
    );

    // 목록은 실제 tar로 읽고 풀기만 실패하는 tar.
    let real = Command::new("sh")
        .args(["-c", "command -v tar"])
        .output()
        .expect("which tar");
    let real = String::from_utf8_lossy(&real.stdout).trim().to_string();
    let stub_dir = scratch.path().join_local("stub");
    std::fs::create_dir_all(&stub_dir).expect("mkdir");
    let stub = stub_dir.join_local("tar");
    std::fs::write(
        &stub,
        format!("#!/bin/sh\ncase \"$1\" in -x*) echo 'disk full' >&2; exit 2 ;; esac\nexec '{real}' \"$@\"\n"),
    )
    .expect("write stub");
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    // gzip 등 tar가 부르는 도구는 원래 PATH에서 찾는다.
    let mut dirs = vec![stub_dir.clone()];
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let joined = PathBuf::from(std::env::join_paths(dirs).expect("join PATH"));
    let out = unpack_with_path(Some(&joined), &lock, &dl, &out_dir, "linux-x64", &[]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(text(&out).contains("disk full"), "{}", text(&out));
    assert!(!out_dir.join_local(".official-plugins-unpack").exists());
}

/// 실행 비트는 대상 플랫폼이 `linux-*`·`macos-*`일 때만 본다. Windows 실행 파일에는 모드가 없다.
#[cfg(unix)]
#[test]
fn the_exec_bit_is_checked_only_for_unix_targets() {
    let scratch = Scratch::new("official-plugins-exec-bit");
    let windows = Spec {
        platform: "windows-x64",
        manifest_extra: "",
        exec: false,
    };
    let (lock, dl) = fixture(&scratch.path().join_local("w"), &windows, true);
    let out_dir = scratch.path().join_local("out-w");
    let out = unpack(&lock, &dl, &out_dir, "windows-x64", &["--bundle-check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        out_dir
            .join_local(ID)
            .join_local("tasty-plugin-alpha.exe")
            .is_file()
    );

    let linux = Spec {
        platform: "linux-x64",
        manifest_extra: "",
        exec: false,
    };
    let (lock, dl) = fixture(&scratch.path().join_local("l"), &linux, true);
    let out_dir = scratch.path().join_local("out-l");
    let out = unpack(&lock, &dl, &out_dir, "linux-x64", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("실행 권한이 없다"), "{}", text(&out));
}

/// `--bundle-check`: 매니페스트의 `bundle`(없으면 true)이 잠금 파일과 같아야 한다.
#[test]
fn the_bundle_check_compares_the_manifest_with_the_lock() {
    let scratch = Scratch::new("official-plugins-bundle-check");
    let off = Spec {
        platform: "linux-x64",
        manifest_extra: "bundle = false\n",
        exec: true,
    };
    let (lock, dl) = fixture(&scratch.path().join_local("off"), &off, true);
    let out = unpack(
        &lock,
        &dl,
        &scratch.path().join_local("o1"),
        "linux-x64",
        &["--bundle-check"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("매니페스트와 메타의 번들 판정 불일치"),
        "{}",
        text(&out)
    );
    // 켜지 않으면 지금과 같이 보지 않는다.
    let out = unpack(
        &lock,
        &dl,
        &scratch.path().join_local("o2"),
        "linux-x64",
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    // v0.1.5 실물 형태: 매니페스트에 키가 없고 메타는 true.
    let (lock, dl) = fixture(&scratch.path().join_local("absent"), &LINUX, true);
    let out = unpack(
        &lock,
        &dl,
        &scratch.path().join_local("o3"),
        "linux-x64",
        &["--bundle-check"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    let odd = Spec {
        platform: "linux-x64",
        manifest_extra: "bundle = \"yes\"\n",
        exec: true,
    };
    let (lock, dl) = fixture(&scratch.path().join_local("odd"), &odd, true);
    let out = unpack(
        &lock,
        &dl,
        &scratch.path().join_local("o4"),
        "linux-x64",
        &["--bundle-check"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
}

#[test]
fn presigned_finds_signatures_in_any_ascii_case() {
    let scratch = Scratch::new("official-plugins-presigned");
    for name in ["x.sig", "extra.SIG", "a.Sig"] {
        let dir = scratch.path().join_local(format!("case-{name}"));
        std::fs::create_dir_all(dir.join_local(ID).join_local("lang")).expect("mkdir");
        std::fs::write(
            dir.join_local(ID).join_local("lang").join_local(name),
            "sig",
        )
        .expect("write");
        let out = run_with_path(None, &["presigned", "--dir", s(&dir)]);
        assert_eq!(out.status.code(), Some(1), "{name}: {}", text(&out));
        assert!(text(&out).contains(name), "{}", text(&out));
    }
    let clean = scratch.path().join_local("clean");
    std::fs::create_dir_all(clean.join_local(ID)).expect("mkdir");
    std::fs::write(clean.join_local(ID).join_local("sig.txt"), "x").expect("write");
    std::fs::create_dir_all(clean.join_local(ID).join_local("dir.sig")).expect("mkdir dir.sig");
    let out = run_with_path(None, &["presigned", "--dir", s(&clean)]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    // 패키징이 서명을 쓸 자리(<id>/tasty-plugin.toml.sig)가 폴더면 서명을 쓸 수 없으므로 결함이다.
    let blocked = scratch.path().join_local("blocked");
    std::fs::create_dir_all(blocked.join_local(ID).join_local("tasty-plugin.toml.sig"))
        .expect("mkdir");
    let out = run_with_path(None, &["presigned", "--dir", s(&blocked)]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("tasty-plugin.toml.sig"),
        "{}",
        text(&out)
    );

    let missing = scratch.path().join_local("no-such-dir");
    let out = run_with_path(None, &["presigned", "--dir", s(&missing)]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    let out = run_with_path(None, &["presigned"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}
