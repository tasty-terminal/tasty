//! `official-plugins` bin을 합성 릴리스로 실행해 종료 상태와 출력을 확인한다.
//! 합성 아카이브는 시스템 `tar`로 만들고, 잠금 파일은 라이브러리의 `generate`로 만든다.
//! linux-x64 산출물만 실제 파일이고 나머지 플랫폼의 해시는 형식만 맞춘 값이다.
//! 실제 릴리스 파일을 받는 확인은 `scripts/fetch-official-plugins.sh` 실행으로 따로 한다.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::official_plugins::{
    PLATFORMS, TSV_HEADER, artifact_file, executable_name, generate, render,
};
use tasty_doc_guards::sha256::sha256_hex;
use tasty_doc_guards::temp_scratch::Scratch;

const BIN: &str = env!("CARGO_BIN_EXE_official-plugins");

const PLUGINS: [(&str, &str, bool); 2] = [
    ("com.tasty.alpha", "0.2.0", true),
    ("com.tasty.beta", "0.3.0", false),
];

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run bin")
}

fn text(out: &Output) -> String {
    format!(
        "status={:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn meta() -> String {
    let mut m = String::from(
        "schema = 1\n\n[release]\nrepository = \"owner/plugins\"\ntag = \"v9.9.9\"\n\
         commit = \"ba234e6e4bc3a7789517ce38cc22a7341f8719e9\"\n\
         tasty_rev = \"e277fce41d9a2db8bf3c14fda8f56dd6415bfcbc\"\n\
         host_api_version = \"1\"\nprotocol_version = \"0.2.16\"\nmanifest_version = 1\n\
         epaint_version = \"0.31.1\"\n\
         epaint_patch_tree = \"37251c43b1d13d12fb6d4c81f3589ace67a0ac12\"\n",
    );
    for (id, version, bundle) in PLUGINS {
        m.push_str(&format!(
            "\n[[plugin]]\nid = \"{id}\"\nversion = \"{version}\"\nbundle = {bundle}\n"
        ));
    }
    m
}

/// `<work>/stage/<id>/`를 만들고 `<work>/dl/<file>`로 묶는다. `manifest_version`으로 매니페스트의
/// version을 바꿀 수 있다.
fn make_archive(work: &Path, id: &str, version: &str, manifest_version: &str) -> PathBuf {
    let stage = work.join_local("stage");
    let root = stage.join_local(id);
    std::fs::create_dir_all(root.join_local("lang")).expect("mkdir");
    std::fs::write(
        root.join_local("tasty-plugin.toml"),
        format!("manifest_version = 1\nid = \"{id}\"\nversion = \"{manifest_version}\"\n"),
    )
    .expect("write manifest");
    std::fs::write(root.join_local("lang/en.toml"), "x = \"y\"\n").expect("write lang");
    let exe = root.join_local(executable_name(id, "linux-x64").expect("official id"));
    std::fs::write(&exe, "#!/bin/sh\n").expect("write exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let dl = work.join_local("dl");
    std::fs::create_dir_all(&dl).expect("mkdir dl");
    let file = artifact_file(id, version, "linux-x64");
    // -f 에 상대 경로만 넘긴다. Windows의 GNU tar는 `C:` 를 원격 호스트로 읽는다.
    let status = Command::new("tar")
        .current_dir(work)
        .args(["-czf", &format!("dl/{file}"), "-C", "stage", id])
        .status()
        .expect("run tar");
    assert!(status.success(), "tar -czf {file}");
    std::fs::remove_dir_all(&root).expect("clean stage");
    dl.join_local(file)
}

/// 합성 릴리스 하나를 만들고 잠금 파일 경로와 받은 폴더를 돌려준다.
fn fixture(work: &Path) -> (PathBuf, PathBuf) {
    let mut real = std::collections::BTreeMap::new();
    for (id, version, _) in PLUGINS {
        let path = make_archive(work, id, version, version);
        let bytes = std::fs::read(&path).expect("read archive");
        real.insert(id, sha256_hex(&bytes));
    }
    let tsvs: Vec<(String, String)> = PLATFORMS
        .iter()
        .map(|p| {
            let mut t = format!("{TSV_HEADER}\n");
            for (id, version, _) in PLUGINS {
                let sha = if *p == "linux-x64" {
                    real[id].clone()
                } else {
                    "0".repeat(64)
                };
                t.push_str(&format!(
                    "{id}\t{version}\t{p}\t{}\t{sha}\n",
                    artifact_file(id, version, p)
                ));
            }
            (format!("plugins-{p}.tsv"), t)
        })
        .collect();
    let lock = generate(&meta(), &tsvs).expect("generate");
    let lock_path = work.join_local("official-plugins.lock.toml");
    std::fs::write(&lock_path, render(&lock)).expect("write lock");
    (lock_path, work.join_local("dl"))
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

#[test]
fn generate_writes_a_lock_that_check_accepts_and_rejects_a_mismatch() {
    let scratch = Scratch::new("official-plugins-generate");
    let work = scratch.path();
    let meta_path = work.join_local("release-meta.toml");
    std::fs::write(&meta_path, meta()).expect("write meta");
    let mut tsv_args = Vec::new();
    for p in PLATFORMS {
        let mut t = format!("{TSV_HEADER}\n");
        for (id, version, _) in PLUGINS {
            t.push_str(&format!(
                "{id}\t{version}\t{p}\t{}\t{}\n",
                artifact_file(id, version, p),
                "a".repeat(64)
            ));
        }
        let path = work.join_local(format!("plugins-{p}.tsv"));
        std::fs::write(&path, t).expect("write tsv");
        tsv_args.push(path);
    }
    let lock = work.join_local("lock.toml");
    let mut args = vec!["generate", "--meta", s(&meta_path), "--out", s(&lock)];
    for p in &tsv_args {
        args.extend(["--tsv", s(p)]);
    }
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let out = run(&["check", "--lock", s(&lock)]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    // TSV 하나의 version이 메타데이터와 다르면 쓰지 않고 실패한다.
    std::fs::remove_file(&lock).expect("rm lock");
    let first = &tsv_args[0];
    let t = std::fs::read_to_string(first).expect("read tsv");
    std::fs::write(first, t.replace("0.3.0", "0.3.1")).expect("write tsv");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(!lock.exists(), "실패한 generate 가 잠금 파일을 썼다");
}

#[test]
fn check_rejects_a_lock_without_one_platform() {
    let scratch = Scratch::new("official-plugins-check");
    let (lock, _) = fixture(scratch.path());
    let t = std::fs::read_to_string(&lock).expect("read lock");
    let start = t
        .find("  [[plugin.artifact]]\n  platform = \"macos-arm64\"")
        .expect("entry");
    let end = start + t[start..].find("sha256").expect("sha line");
    let end = end + t[end..].find('\n').expect("eol") + 1;
    std::fs::write(&lock, format!("{}{}", &t[..start], &t[end..])).expect("write lock");
    let out = run(&["check", "--lock", s(&lock)]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("macos-arm64 산출물이 없다"),
        "{}",
        text(&out)
    );
}

#[test]
fn plan_lists_bundled_plugins_and_all_on_request() {
    let scratch = Scratch::new("official-plugins-plan");
    let (lock, _) = fixture(scratch.path());
    let out = run(&["plan", "--lock", s(&lock), "--platform", "linux-x64"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    assert!(stdout.starts_with("com.tasty.alpha\t0.2.0\tcom.tasty.alpha-0.2.0-linux-x64.tar.gz\thttps://github.com/owner/plugins/releases/download/v9.9.9/"), "{stdout}");
    let out = run(&[
        "plan",
        "--lock",
        s(&lock),
        "--platform",
        "linux-x64",
        "--all",
    ]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 2);
    let out = run(&["plan", "--lock", s(&lock), "--platform", "plan9-x64"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}

#[test]
fn verify_names_the_file_whose_bytes_changed() {
    let scratch = Scratch::new("official-plugins-verify");
    let (lock, dl) = fixture(scratch.path());
    let args = [
        "verify",
        "--lock",
        s(&lock),
        "--dir",
        s(&dl),
        "--platform",
        "linux-x64",
        "--all",
    ];
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));

    let file = dl.join_local(artifact_file("com.tasty.beta", "0.3.0", "linux-x64"));
    let mut bytes = std::fs::read(&file).expect("read");
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    std::fs::write(&file, bytes).expect("write");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("sha256 mismatch: com.tasty.beta-0.3.0-linux-x64.tar.gz"),
        "{}",
        text(&out)
    );

    // 없음만 있으면 받기 예정(4)이다. 받기 스크립트는 이 줄의 이름을 받는다.
    std::fs::remove_file(&file).expect("rm");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out));
    assert!(
        text(&out).contains("missing: com.tasty.beta-0.3.0-linux-x64.tar.gz"),
        "{}",
        text(&out)
    );
}

#[test]
fn unpack_stages_each_plugin_and_rejects_a_manifest_that_disagrees() {
    let scratch = Scratch::new("official-plugins-unpack");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let args = [
        "unpack",
        "--lock",
        s(&lock),
        "--dir",
        s(&dl),
        "--out",
        s(&out_dir),
        "--platform",
        "linux-x64",
        "--all",
    ];
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    for (id, _, _) in PLUGINS {
        let root = out_dir.join_local(id);
        assert!(root.join_local("tasty-plugin.toml").is_file(), "{id}");
        assert!(root.join_local("lang/en.toml").is_file(), "{id}");
        let exe = executable_name(id, "linux-x64").expect("official id");
        assert!(root.join_local(exe).is_file(), "{id}");
    }
    assert!(!out_dir.join_local(".official-plugins-unpack").exists());

    // 매니페스트 version이 잠금 파일과 다른 아카이브. 해시는 맞춰 구조 검사까지 가게 한다.
    let work = scratch.path().join_local("bad");
    let archive = make_archive(&work, "com.tasty.alpha", "0.2.0", "0.2.1");
    let bad_sha = sha256_hex(&std::fs::read(&archive).expect("read"));
    let t = std::fs::read_to_string(&lock).expect("read lock");
    let good = &t[t
        .find("com.tasty.alpha-0.2.0-linux-x64.tar.gz")
        .expect("file")..];
    let good_sha = good[good.find("sha256 = \"").expect("sha") + 10..][..64].to_string();
    std::fs::write(&lock, t.replace(&good_sha, &bad_sha)).expect("write lock");
    std::fs::copy(&archive, dl.join_local(archive.file_name().expect("name"))).expect("copy");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("tasty-plugin.toml version = Some(\"0.2.1\")"),
        "{}",
        text(&out)
    );
}

#[test]
fn unknown_subcommand_and_missing_lock_are_usage_errors() {
    let out = run(&["frobnicate"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    let out = run(&["check", "--lock", "no/such/official-plugins.lock.toml"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run bin")
}

fn unpack_args<'a>(lock: &'a Path, dl: &'a Path, out: &'a Path) -> Vec<&'a str> {
    vec![
        "unpack",
        "--lock",
        s(lock),
        "--dir",
        s(dl),
        "--out",
        s(out),
        "--platform",
        "linux-x64",
    ]
}

/// alpha linux-x64 산출물을 `archive`로 바꾸고 잠금 파일의 해시도 맞춘다. 해시 대조를 지나
/// 아카이브 검사까지 가게 한다.
#[cfg(unix)]
fn replace_alpha(lock: &Path, dl: &Path, archive: &Path) {
    let file = artifact_file("com.tasty.alpha", "0.2.0", "linux-x64");
    let new_sha = sha256_hex(&std::fs::read(archive).expect("read archive"));
    let old_sha = sha256_hex(&std::fs::read(dl.join_local(&file)).expect("read old"));
    let t = std::fs::read_to_string(lock).expect("read lock");
    assert!(t.contains(&old_sha), "lock has the old sha");
    std::fs::write(lock, t.replace(&old_sha, &new_sha)).expect("write lock");
    std::fs::copy(archive, dl.join_local(file)).expect("copy archive");
}

/// `<work>/evil/` 아래에서 `entries`를 그대로(-P) 묶는다. `prepare`가 `<work>/evil/`을 채운다.
#[cfg(unix)]
fn evil_archive(work: &Path, entries: &[&str], prepare: impl FnOnce(&Path)) -> PathBuf {
    let evil = work.join_local("evil");
    let root = evil.join_local("com.tasty.alpha");
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::write(
        root.join_local("tasty-plugin.toml"),
        "manifest_version = 1\nid = \"com.tasty.alpha\"\nversion = \"0.2.0\"\n",
    )
    .expect("write manifest");
    prepare(&evil);
    let file = work.join_local("evil.tar.gz");
    let status = Command::new("tar")
        .current_dir(&evil)
        .arg("-czPf")
        .arg(&file)
        .args(entries)
        .status()
        .expect("run tar");
    assert!(status.success(), "tar -czPf evil");
    file
}

#[cfg(unix)]
fn write_exe(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, "#!/bin/sh\n").expect("write exe");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[cfg(unix)]
#[test]
fn unpack_rejects_an_archive_entry_with_a_dot_dot_component() {
    let scratch = Scratch::new("official-plugins-dotdot");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let archive = evil_archive(
        scratch.path(),
        &[
            "com.tasty.alpha/tasty-plugin.toml",
            "com.tasty.alpha/tasty-plugin-alpha",
            "com.tasty.alpha/../escape",
        ],
        |evil| {
            write_exe(&evil.join_local("com.tasty.alpha/tasty-plugin-alpha"));
            std::fs::write(evil.join_local("escape"), "x").expect("write escape");
        },
    );
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("아카이브 항목이 안전하지 않다: com.tasty.alpha/../escape"),
        "{}",
        text(&out)
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());
    assert!(!out_dir.join_local("escape").exists());
}

#[cfg(unix)]
#[test]
fn unpack_rejects_an_absolute_archive_entry() {
    let scratch = Scratch::new("official-plugins-absolute");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let outside = scratch.path().join_local("outside-target");
    std::fs::write(&outside, "x").expect("write outside");
    let outside_s = s(&outside).to_string();
    let archive = evil_archive(
        scratch.path(),
        &[
            "com.tasty.alpha/tasty-plugin.toml",
            "com.tasty.alpha/tasty-plugin-alpha",
            &outside_s,
        ],
        |evil| write_exe(&evil.join_local("com.tasty.alpha/tasty-plugin-alpha")),
    );
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains(&format!("아카이브 항목이 안전하지 않다: {outside_s}")),
        "{}",
        text(&out)
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());
}

#[cfg(unix)]
#[test]
fn unpack_rejects_links_in_the_archive() {
    let scratch = Scratch::new("official-plugins-links");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    // 실행 파일 자리에 밖을 가리키는 심볼릭 링크를 둔다. 링크를 따라가는 검사는 통과시킨다.
    let archive = evil_archive(scratch.path(), &["com.tasty.alpha"], |evil| {
        std::os::unix::fs::symlink(
            "/bin/sh",
            evil.join_local("com.tasty.alpha/tasty-plugin-alpha"),
        )
        .expect("symlink");
    });
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("일반 파일·디렉터리가 아닌 항목: com.tasty.alpha/tasty-plugin-alpha"),
        "{}",
        text(&out)
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());

    // 하드 링크도 거부한다.
    let work = scratch.path().join_local("hard");
    std::fs::create_dir_all(&work).expect("mkdir");
    let archive = evil_archive(&work, &["com.tasty.alpha"], |evil| {
        let root = evil.join_local("com.tasty.alpha");
        write_exe(&root.join_local("tasty-plugin-alpha"));
        std::fs::hard_link(
            root.join_local("tasty-plugin-alpha"),
            root.join_local("copy"),
        )
        .expect("link");
    });
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("일반 파일·디렉터리가 아닌 항목: com.tasty.alpha/"),
        "{}",
        text(&out)
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());
}

#[test]
fn unpack_accepts_relative_dir_and_out() {
    let scratch = Scratch::new("official-plugins-relative");
    let (_, _) = fixture(scratch.path());
    let out = run_in(
        scratch.path(),
        &[
            "unpack",
            "--lock",
            "official-plugins.lock.toml",
            "--dir",
            "dl",
            "--out",
            "out",
            "--platform",
            "linux-x64",
            "--all",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    for (id, _, _) in PLUGINS {
        assert!(
            scratch
                .path()
                .join_local("out")
                .join_local(id)
                .join_local("tasty-plugin.toml")
                .is_file(),
            "{id}"
        );
    }
}

#[test]
fn unpack_refuses_an_out_folder_with_unplanned_entries() {
    let scratch = Scratch::new("official-plugins-stale");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let stale = out_dir.join_local("com.tasty.removed");
    std::fs::create_dir_all(&stale).expect("mkdir stale");
    std::fs::write(stale.join_local("tasty-plugin.toml"), "id = \"x\"\n").expect("write");
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("이번 계획에 없는 항목: com.tasty.removed"),
        "{}",
        text(&out)
    );
    assert!(
        stale.join_local("tasty-plugin.toml").is_file(),
        "지우지 않는다"
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());

    // 계획에 있는 폴더만 있으면 다시 풀어도 된다.
    std::fs::remove_dir_all(&stale).expect("rm stale");
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
}

#[cfg(unix)]
#[test]
fn unpack_accepts_regular_files_whose_names_look_like_link_notation() {
    let scratch = Scratch::new("official-plugins-link-names");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let archive = evil_archive(scratch.path(), &["com.tasty.alpha"], |evil| {
        let root = evil.join_local("com.tasty.alpha");
        write_exe(&root.join_local("tasty-plugin-alpha"));
        std::fs::create_dir_all(root.join_local("lang")).expect("mkdir lang");
        std::fs::write(root.join_local("lang/a link to b.toml"), "x = \"y\"\n").expect("write");
        std::fs::write(root.join_local("a -> b"), "z").expect("write");
    });
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let root = out_dir.join_local("com.tasty.alpha");
    assert!(root.join_local("lang/a link to b.toml").is_file());
    assert!(root.join_local("a -> b").is_file());
}

#[cfg(unix)]
#[test]
fn unpack_rejects_a_fifo_entry() {
    let scratch = Scratch::new("official-plugins-fifo");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let archive = evil_archive(scratch.path(), &["com.tasty.alpha"], |evil| {
        let root = evil.join_local("com.tasty.alpha");
        write_exe(&root.join_local("tasty-plugin-alpha"));
        let status = Command::new("mkfifo")
            .arg(root.join_local("fifo"))
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo");
    });
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("일반 파일·디렉터리가 아닌 항목: com.tasty.alpha/fifo"),
        "{}",
        text(&out)
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());
}

/// ustar 헤더에서 하드 링크(typeflag `1`)의 mode 필드를 `0100644`(종류 비트 포함)로 바꾸고 checksum을
/// 다시 계산한다. libarchive(bsdtar)는 이 헤더를 `-tv`에서 `-`로 보인다.
#[cfg(unix)]
fn set_regular_mode_on_hard_links(tar: &mut [u8]) -> usize {
    let mut patched = 0;
    let mut at = 0;
    while at + 512 <= tar.len() {
        let header = &mut tar[at..at + 512];
        if header.iter().all(|b| *b == 0) {
            break;
        }
        let size_field = String::from_utf8_lossy(&header[124..136]).to_string();
        let size =
            usize::from_str_radix(size_field.trim_matches(|c: char| c == '\0' || c == ' '), 8)
                .expect("octal size");
        if header[156] == b'1' {
            header[100..108].copy_from_slice(b"0100644\0");
            header[148..156].copy_from_slice(b"        ");
            let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
            header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            patched += 1;
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    patched
}

#[cfg(unix)]
#[test]
fn unpack_rejects_a_hard_link_whose_mode_claims_a_regular_file() {
    let scratch = Scratch::new("official-plugins-hardlink-mode");
    let (lock, dl) = fixture(scratch.path());
    let out_dir = scratch.path().join_local("out");
    let evil = scratch.path().join_local("evil");
    let root = evil.join_local("com.tasty.alpha");
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::write(
        root.join_local("tasty-plugin.toml"),
        "manifest_version = 1\nid = \"com.tasty.alpha\"\nversion = \"0.2.0\"\n",
    )
    .expect("write manifest");
    write_exe(&root.join_local("tasty-plugin-alpha"));
    std::fs::hard_link(root.join_local("tasty-plugin-alpha"), root.join_local("hl")).expect("link");
    let plain = scratch.path().join_local("evil.tar");
    let status = Command::new("tar")
        .current_dir(&evil)
        .arg("--format=ustar")
        .arg("-cf")
        .arg(&plain)
        // 순서를 고정해 링크 헤더가 hl 쪽에 오게 한다. 디렉터리를 주면 읽는 순서에 따라 바뀐다.
        .args([
            "com.tasty.alpha/tasty-plugin.toml",
            "com.tasty.alpha/tasty-plugin-alpha",
            "com.tasty.alpha/hl",
        ])
        .status()
        .expect("run tar");
    assert!(status.success(), "tar -cf");
    let mut bytes = std::fs::read(&plain).expect("read tar");
    assert_eq!(
        set_regular_mode_on_hard_links(&mut bytes),
        1,
        "one hard link"
    );
    std::fs::write(&plain, &bytes).expect("write tar");
    let gz = Command::new("gzip")
        .arg("-n")
        .arg("-c")
        .arg(&plain)
        .output()
        .expect("run gzip");
    assert!(gz.status.success(), "gzip");
    let archive = scratch.path().join_local("evil.tar.gz");
    std::fs::write(&archive, &gz.stdout).expect("write gz");
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &out_dir));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    // GNU tar는 종류 문자 `h`로, bsdtar는 줄 끝의 링크 표기로 거부한다.
    let t = text(&out);
    assert!(
        t.contains("일반 파일·디렉터리가 아닌 항목: com.tasty.alpha/hl")
            || t.contains(
                "자세한 목록 줄이 항목 이름으로 끝나지 않는다(링크 표기): com.tasty.alpha/hl"
            ),
        "{t}"
    );
    assert!(!out_dir.join_local("com.tasty.alpha").exists());
}

#[cfg(unix)]
#[test]
fn unpack_rejects_repeated_members_even_if_the_archive_hash_is_locked() {
    let scratch = Scratch::new("official-plugins-duplicates");
    let (lock, dl) = fixture(scratch.path());
    let destination = scratch.path().join_local("out");
    let archive = evil_archive(
        scratch.path(),
        &["com.tasty.alpha", "com.tasty.alpha/tasty-plugin.toml"],
        |base| write_exe(&base.join_local("com.tasty.alpha/tasty-plugin-alpha")),
    );
    replace_alpha(&lock, &dl, &archive);
    let out = run(&unpack_args(&lock, &dl, &destination));
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("중복 아카이브 항목"), "{}", text(&out));
    assert!(!destination.join_local("com.tasty.alpha").exists());
}
