//! `scripts/lib/rpm-requires.sh`의 판정을 합성 입력으로 확인한다.
//! - rpm Requires는 payload ELF의 직접 의존(RPM 4.18.2 elfdeps 규칙)과 정확히 같아야 한다.
//!   전이 의존이 더해지거나, 무버전·버전 요구·`rtld(GNU_HASH)`가 빠지거나 바뀌면 실패한다.
//! - 기대 집합 파싱은 가짜 `readelf`의 고정 출력으로 확인한다. 이 시험은 CI(`ubuntu-latest`)의
//!   rpm 버전에 기대지 않는다. 실제 rpm 4.18.2 find-requires와의 일치는 릴리스 러너의
//!   `scripts/build-linux.sh` 실행이 판정한다.
//! - 도구 사전 검사는 PATH를 임시 폴더 하나로 제한해 실제 rpm 도구가 보이지 않게 한다.
//! - `build-linux.sh`가 Requires 방식을 인자로 고정하는지는 소스에서 본다. 지금 두 러너는
//!   인자가 빠져도 같은 생성기를 골라 실제 빌드로는 누락이 드러나지 않는다.

#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tasty_doc_guards::local_path::LocalPathExt as _;
use tasty_doc_guards::temp_scratch::Scratch;

fn script() -> PathBuf {
    tasty_doc_guards::repo_root().join_local("scripts/lib/rpm-requires.sh")
}

/// 함수가 쓰는 실물 명령. 가짜로 바꿀 명령은 넣지 않는다.
const REAL_TOOLS: &[&str] = &[
    "awk", "sed", "grep", "sort", "find", "stat", "head", "od", "tr", "mktemp", "readlink", "rm",
    "cat", "dirname",
];

fn find_real(name: &str) -> PathBuf {
    for dir in ["/usr/bin", "/bin"] {
        let p = Path::new(dir).join_local(name);
        if p.exists() {
            return p;
        }
    }
    panic!("시험에 필요한 명령 {name}이 /usr/bin·/bin에 없다");
}

fn bash() -> PathBuf {
    find_real("bash")
}

/// `path`에 `body`를 쓰고 권한을 `mode`로 둔다. 쓰기는 자식 셸이 한다. 이 프로세스가 파일을 쓰기로 열면
/// 그동안 다른 시험 스레드가 fork 한 자식이 쓰기 fd를 물려받아, 그 자식이 exec 하기 전까지 가짜 도구 실행이
/// `ETXTBSY`로 거부된다(`docs/dev-guide/unit-test-isolation.md` 형태 E). 이 크레이트는 의존성을 두지 않아
/// `tasty_test_support::write_executable`과 같은 방식을 여기에 둔다.
fn write_exec(path: &Path, body: &str, mode: u32) {
    let mut writer = Command::new(find_real("sh"))
        .args(["-c", "cat > \"$1\" && chmod \"$2\" \"$1\"", "sh"])
        .arg(path)
        .arg(format!("{mode:o}"))
        .stdin(Stdio::piped())
        .spawn()
        .expect("쓰기 셸");
    // 다 쓰면 파이프를 닫아 cat에 EOF를 준다.
    writer
        .stdin
        .take()
        .expect("쓰기 셸 stdin")
        .write_all(body.as_bytes())
        .expect("파일 쓰기");
    let status = writer.wait().expect("쓰기 셸 대기");
    assert!(status.success(), "{} 쓰기: {status}", path.display());
}

/// 실물 기본 명령 링크와 가짜 명령을 담은 PATH 폴더를 만든다.
fn tool_dir(root: &Path, fakes: &[(&str, &str)]) -> PathBuf {
    let dir = root.join_local("bin");
    std::fs::create_dir_all(&dir).expect("bin");
    // 가짜로 바꿀 명령은 실물 링크를 만들지 않는다. 링크 위에 쓰면 링크를 따라가 실물을 덮어쓴다.
    for name in REAL_TOOLS
        .iter()
        .filter(|n| !fakes.iter().any(|(f, _)| f == *n))
    {
        std::os::unix::fs::symlink(find_real(name), dir.join_local(name)).expect("symlink");
    }
    for (name, body) in fakes {
        write_exec(&dir.join_local(name), body, 0o755);
    }
    dir
}

/// 가짜 readelf: 마지막 인자 파일 옆의 `<파일>.h|.d|.v`를 옵션에 따라 출력한다. `<파일>.fail`이 있으면 실패한다.
const FAKE_READELF: &str = "#!/bin/sh\n\
for f; do :; done\n\
[ -e \"$f.fail\" ] && exit 1\n\
case \"$1\" in -hlW) cat \"$f.h\" ;; -dW) cat \"$f.d\" ;; -VW) cat \"$f.v\" ;; *) exit 2 ;; esac\n";

/// bash를 절대 경로로 시작하고 PATH를 `path` 하나로 제한해 rpm-requires.sh를 source한 뒤 `body`를 실행한다.
fn run(cwd: &Path, path: &Path, body: &str) -> (i32, String, String) {
    let out = Command::new(bash())
        .env_clear()
        .env("PATH", path)
        .env("LC_ALL", "C")
        .arg("-c")
        .arg(format!(". \"$1\"\n{body}"))
        .arg("rpm-requires-test")
        .arg(script())
        .current_dir(cwd)
        .output()
        .expect("bash 실행");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 가짜 ELF 하나: magic만 맞는 파일과 readelf 고정 출력.
fn fake_elf(path: &Path, mode: u32, header: &str, dynamic: &str, versions: &str) {
    write_exec(path, "\x7fELF fixture", mode);
    let p = path.display();
    std::fs::write(format!("{p}.h"), header).expect("h");
    std::fs::write(format!("{p}.d"), dynamic).expect("d");
    std::fs::write(format!("{p}.v"), versions).expect("v");
}

const HEADER_PIE: &str = "ELF Header:\n  Class:                             ELF64\n  \
Type:                              DYN (Position-Independent Executable file)\n\
Program Headers:\n  Type           Offset   VirtAddr\n  INTERP         0x000318 0x0000000000000318\n";
const HEADER_SO: &str = "ELF Header:\n  Class:                             ELF64\n  \
Type:                              DYN (Shared object file)\n";
const DYNAMIC_MAIN: &str = "Dynamic section at offset 0x1 contains 6 entries:\n  Tag        Type                         Name/Value\n \
0x0000000000000001 (NEEDED)             Shared library: [libfoo.so.1]\n \
0x0000000000000001 (NEEDED)             Shared library: [ld-linux-aarch64.so.1]\n \
0x0000000000000001 (NEEDED)             Shared library: [ld6-test.so]\n \
0x0000000000000001 (NEEDED)             Shared library: [foo.so]\n \
0x0000000000000001 (NEEDED)             Shared library: [libnoso]\n \
0x000000006ffffef5 (GNU_HASH)           0x3a0\n";
const VERSIONS_MAIN: &str = "Version symbols section '.gnu.version' contains 3 entries:\n \
Addr: 0x0  Offset: 0x0  Link: 6 (.dynsym)\n  000:   0 (*local*)       2 (FOO_1)\n\n\
Version needs section '.gnu.version_r' contains 2 entries:\n \
Addr: 0x0  Offset: 0x0  Link: 7 (.dynstr)\n  \
000000: Version: 1  File: libfoo.so.1  Cnt: 2\n  \
0x0010:   Name: FOO_1  Flags: none  Version: 2\n  \
0x0020:   Name: FOO_2  Flags: none  Version: 3\n  \
0x0030: Version: 1  File: foo.so  Cnt: 1\n  \
0x0040:   Name: BAR_1  Flags: none  Version: 4\n";
const DYNAMIC_SO: &str = "Dynamic section at offset 0x1 contains 3 entries:\n \
0x0000000000000001 (NEEDED)             Shared library: [libbar.so.2]\n \
0x0000000000000004 (HASH)               0x1f0\n \
0x000000006ffffef5 (GNU_HASH)           0x3a0\n";
const VERSIONS_SO: &str = "Version definition section '.gnu.version_d' contains 1 entry:\n  \
000000: Rev: 1  Flags: BASE  Index: 1  Cnt: 1  Name: libself.so.1\n";

const EXPECTED_MAIN: &[&str] = &[
    "ld-linux-aarch64.so.1()(64bit)",
    "ld6-test.so()(64bit)",
    "libfoo.so.1()(64bit)",
    "libfoo.so.1(FOO_1)(64bit)",
    "libfoo.so.1(FOO_2)(64bit)",
    "rtld(GNU_HASH)",
];

fn lines(s: &str) -> Vec<&str> {
    s.lines().filter(|l| !l.is_empty()).collect()
}

#[test]
fn expected_requires_follow_the_elfdeps_rules() {
    let dir = Scratch::new("rpm-expected");
    let bin = tool_dir(dir.path(), &[("readelf", FAKE_READELF)]);
    let payload = dir.path().join_local("payload");
    std::fs::create_dir_all(payload.join_local("usr/lib")).expect("payload");
    fake_elf(
        &payload.join_local("main"),
        0o755,
        HEADER_PIE,
        DYNAMIC_MAIN,
        VERSIONS_MAIN,
    );
    let (rc, out, err) = run(dir.path(), &bin, "rpm_expected_requires_file payload/main");
    assert_eq!(rc, 0, "{err}");
    let mut got = lines(&out);
    got.sort();
    assert_eq!(
        got, EXPECTED_MAIN,
        "foo.so·libnoso는 걸러지고 ld6-test.so는 남는다"
    );

    // DT_HASH가 함께 있으면 rtld(GNU_HASH)를 내지 않고, verdef의 Name은 버전 요구가 아니다.
    fake_elf(
        &payload.join_local("usr/lib/libself.so.1"),
        0o755,
        HEADER_SO,
        DYNAMIC_SO,
        VERSIONS_SO,
    );
    let (rc, out, err) = run(
        dir.path(),
        &bin,
        "rpm_expected_requires_file payload/usr/lib/libself.so.1",
    );
    assert_eq!(rc, 0, "{err}");
    assert_eq!(lines(&out), ["libbar.so.2()(64bit)"]);

    // 디렉터리 전체는 두 파일의 합집합을 정렬해 낸다.
    std::fs::write(payload.join_local("data.txt"), "data\n").expect("data");
    let (rc, out, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 0, "{err}");
    let mut want: Vec<&str> = EXPECTED_MAIN.to_vec();
    want.push("libbar.so.2()(64bit)");
    want.sort();
    assert_eq!(lines(&out), want);
}

#[test]
fn an_interpreted_elf_without_an_execute_bit_has_no_requires() {
    let dir = Scratch::new("rpm-noexec");
    let bin = tool_dir(dir.path(), &[("readelf", FAKE_READELF)]);
    fake_elf(
        &dir.path().join_local("main"),
        0o644,
        HEADER_PIE,
        DYNAMIC_MAIN,
        VERSIONS_MAIN,
    );
    let (rc, out, err) = run(dir.path(), &bin, "rpm_expected_requires_file main");
    assert_eq!(rc, 0, "{err}");
    assert_eq!(out, "");
    // payload 계약은 이런 ELF를 거부한다.
    std::fs::create_dir(dir.path().join_local("payload")).expect("payload");
    std::fs::rename(
        dir.path().join_local("main"),
        dir.path().join_local("payload/main"),
    )
    .expect("mv");
    for ext in ["h", "d", "v"] {
        std::fs::rename(
            dir.path().join_local(format!("main.{ext}")),
            dir.path().join_local(format!("payload/main.{ext}")),
        )
        .expect("mv");
    }
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1);
    assert!(
        err.contains("ELF without an execute bit in the payload: /main"),
        "{err}"
    );
}

#[test]
fn a_readelf_failure_names_the_file() {
    let dir = Scratch::new("rpm-readelf-fail");
    let bin = tool_dir(dir.path(), &[("readelf", FAKE_READELF)]);
    let payload = dir.path().join_local("payload");
    std::fs::create_dir(&payload).expect("payload");
    fake_elf(&payload.join_local("broken"), 0o755, HEADER_PIE, "", "");
    std::fs::write(payload.join_local("broken.fail"), "").expect("fail");
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1);
    assert!(
        err.contains("readelf -hl failed on payload/broken"),
        "{err}"
    );
}

#[test]
fn an_executable_script_or_an_elf_free_payload_is_rejected() {
    // 실행 비트만 있는 데이터 파일은 Requires를 만들지 않아 허용한다(공식 플러그인 고지 파일 사례).
    let dir = Scratch::new("rpm-contract");
    let bin = tool_dir(dir.path(), &[("readelf", FAKE_READELF)]);
    let payload = dir.path().join_local("payload");
    std::fs::create_dir(&payload).expect("payload");
    std::fs::write(payload.join_local("icon.png"), "png").expect("png");
    write_exec(&payload.join_local("notice.txt"), "text\n", 0o755);
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1);
    assert!(err.contains("no ELF files in the payload"), "{err}");

    fake_elf(
        &payload.join_local("main"),
        0o755,
        HEADER_PIE,
        DYNAMIC_MAIN,
        VERSIONS_MAIN,
    );
    write_exec(&payload.join_local("helper"), "#!/bin/sh\nexit 0\n", 0o755);
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1);
    assert!(
        err.contains("executable script in the payload: /helper"),
        "{err}"
    );
}

/// compare_rpm_requires 결과(rc, stdout). `actual`은 rpm -qpR 줄 목록이다.
fn compare(actual: &[&str]) -> (i32, String) {
    let dir = Scratch::new("rpm-compare");
    let bin = tool_dir(dir.path(), &[]);
    std::fs::write(
        dir.path().join_local("expected"),
        EXPECTED_MAIN.join("\n") + "\n",
    )
    .expect("e");
    std::fs::write(dir.path().join_local("manual"), "freetype\nfontconfig\n").expect("m");
    std::fs::write(dir.path().join_local("actual"), actual.join("\n") + "\n").expect("a");
    let (rc, out, err) = run(
        dir.path(),
        &bin,
        "compare_rpm_requires actual expected manual",
    );
    assert!(err.is_empty(), "{err}");
    (rc, out)
}

fn matching() -> Vec<&'static str> {
    let mut v = vec![
        "/bin/sh",
        "fontconfig",
        "freetype",
        "rpmlib(CompressedFileNames) <= 3.0.4-1",
        "rpmlib(PayloadIsZstd) <= 5.4.18-1",
    ];
    v.extend_from_slice(EXPECTED_MAIN);
    v
}

#[test]
fn matching_requires_pass() {
    assert_eq!(compare(&matching()), (0, String::new()));
}

#[test]
fn a_transitive_dependency_is_rejected() {
    let mut a = matching();
    a.push("libicuuc.so.74()(64bit)");
    assert_eq!(
        compare(&a),
        (1, "unexpected: libicuuc.so.74()(64bit)\n".into())
    );
}

#[test]
fn a_missing_or_changed_entry_is_rejected() {
    for gone in [
        "libfoo.so.1()(64bit)",
        "libfoo.so.1(FOO_2)(64bit)",
        "rtld(GNU_HASH)",
        "freetype",
        "/bin/sh",
    ] {
        let a: Vec<&str> = matching().into_iter().filter(|l| *l != gone).collect();
        assert_eq!(compare(&a), (1, format!("missing: {gone}\n")), "{gone}");
    }
    let a: Vec<&str> = matching()
        .into_iter()
        .map(|l| {
            if l == "libfoo.so.1(FOO_2)(64bit)" {
                "libfoo.so.1(FOO_9)(64bit)"
            } else {
                l
            }
        })
        .collect();
    assert_eq!(
        compare(&a),
        (
            1,
            "missing: libfoo.so.1(FOO_2)(64bit)\nunexpected: libfoo.so.1(FOO_9)(64bit)\n".into()
        )
    );
}

#[test]
fn an_unknown_entry_is_rejected() {
    let mut a = matching();
    a.push("/bin/bash");
    assert_eq!(compare(&a), (1, "unexpected: /bin/bash\n".into()));
}

#[test]
fn an_empty_requires_list_is_rejected() {
    let dir = Scratch::new("rpm-empty");
    let bin = tool_dir(dir.path(), &[]);
    std::fs::write(dir.path().join_local("reqs"), "").expect("reqs");
    let (rc, _, err) = run(
        dir.path(),
        &bin,
        "verify_rpm_requires_from reqs payload Cargo.toml /nonexistent",
    );
    assert_eq!(rc, 1);
    assert!(err.contains("the rpm has no requires at all"), "{err}");
}

/// 가짜 readelf로 읽히는 ELF 하나(`main`)와 수동 Requires 두 개를 가진 Cargo.toml을 둔 폴더.
fn verify_fixture(what: &str, fakes: &[(&str, &str)]) -> (Scratch, PathBuf) {
    let dir = Scratch::new(what);
    let mut all: Vec<(&str, &str)> = vec![("readelf", FAKE_READELF)];
    all.extend_from_slice(fakes);
    let bin = tool_dir(dir.path(), &all);
    let payload = dir.path().join_local("payload");
    std::fs::create_dir(&payload).expect("payload");
    fake_elf(
        &payload.join_local("main"),
        0o755,
        HEADER_PIE,
        DYNAMIC_MAIN,
        VERSIONS_MAIN,
    );
    std::fs::write(
        dir.path().join_local("m.toml"),
        "[package.metadata.generate-rpm.requires]\nfreetype = \"*\"\nfontconfig = \"*\"\n",
    )
    .expect("m.toml");
    (dir, bin)
}

const VERIFY: &str = "verify_rpm_requires_from reqs payload m.toml /nonexistent";

#[test]
fn the_verify_path_passes_a_matching_rpm() {
    let (dir, bin) = verify_fixture("rpm-verify-ok", &[]);
    std::fs::write(dir.path().join_local("reqs"), matching().join("\n") + "\n").expect("reqs");
    let (rc, out, err) = run(dir.path(), &bin, VERIFY);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("entries match 6 expected"), "{out}");
}

#[test]
fn the_verify_path_rejects_an_rpm_with_only_manual_requires() {
    // --auto-req disabled 로 만든 rpm처럼 자동 Requires가 통째로 빠진 경우.
    let (dir, bin) = verify_fixture("rpm-verify-manual-only", &[]);
    std::fs::write(
        dir.path().join_local("reqs"),
        "freetype\nfontconfig\n/bin/sh\n",
    )
    .expect("reqs");
    let (rc, _, err) = run(dir.path(), &bin, VERIFY);
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("missing: libfoo.so.1()(64bit)"), "{err}");
    assert!(err.contains("missing: rtld(GNU_HASH)"), "{err}");
}

#[test]
fn a_find_failure_fails_the_verify_path() {
    // 목록을 모두 낸 뒤 실패하는 find. 상태를 잃으면 이 payload는 통과한다.
    let body = format!(
        "#!/bin/sh\n{} \"$@\"\nexit 1\n",
        find_real("find").display()
    );
    let (dir, bin) = verify_fixture("rpm-verify-find", &[("find", body.as_str())]);
    std::fs::write(dir.path().join_local("reqs"), matching().join("\n") + "\n").expect("reqs");
    let (rc, _, err) = run(dir.path(), &bin, VERIFY);
    assert_eq!(rc, 1, "{err}");
    assert!(
        err.contains("find failed while listing the payload"),
        "{err}"
    );
}

#[test]
fn an_extraction_failure_names_the_file() {
    let (dir, bin) = verify_fixture("rpm-verify-sed", &[("sed", "#!/bin/sh\nexit 4\n")]);
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires_file payload/main");
    assert_eq!(rc, 1, "{err}");
    assert!(
        err.contains("extracting NEEDED and version requires failed on payload/main"),
        "{err}"
    );
}

#[test]
fn a_sort_failure_fails_the_expected_set_and_the_comparison() {
    // 정렬은 끝내고 비정상 종료한다. 출력이 비면 빈 집합 검사가 대신 잡아 정렬 실패 전달을 재지 못한다.
    let fake_sort = format!(
        "#!/bin/sh\n'{}' \"$@\"\nexit 2\n",
        find_real("sort").display()
    );
    let (dir, bin) = verify_fixture("rpm-verify-sort", &[("sort", &fake_sort)]);
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1, "{err}");
    assert!(
        err.contains("sorting the expected requires failed"),
        "{err}"
    );
    std::fs::write(
        dir.path().join_local("expected"),
        EXPECTED_MAIN.join("\n") + "\n",
    )
    .expect("e");
    std::fs::write(dir.path().join_local("manual"), "freetype\nfontconfig\n").expect("m");
    std::fs::write(
        dir.path().join_local("actual"),
        matching().join("\n") + "\n",
    )
    .expect("a");
    let (rc, _, err) = run(
        dir.path(),
        &bin,
        "compare_rpm_requires actual expected manual",
    );
    assert_eq!(rc, 2, "{err}");
    assert!(
        err.contains("comparing rpm requires failed (awk 0, sort 2)"),
        "{err}"
    );
}

#[test]
fn a_payload_with_no_expected_requires_is_rejected() {
    // NEEDED·버전 요구·GNU_HASH가 하나도 없는 ELF만 있으면 기대 집합이 비어 수동 항목만으로 통과하게 된다.
    let dir = Scratch::new("rpm-verify-empty-set");
    let bin = tool_dir(dir.path(), &[("readelf", FAKE_READELF)]);
    let payload = dir.path().join_local("payload");
    std::fs::create_dir(&payload).expect("payload");
    fake_elf(&payload.join_local("static"), 0o755, HEADER_SO, "", "");
    let (rc, _, err) = run(dir.path(), &bin, "rpm_expected_requires payload");
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("yield no expected requires"), "{err}");
}

#[test]
fn manual_requires_come_from_cargo_toml_and_accept_only_any_version() {
    let dir = Scratch::new("rpm-manual");
    let bin = tool_dir(dir.path(), &[]);
    let manifest = tasty_doc_guards::repo_root().join_local("Cargo.toml");
    let (rc, out, err) = run(
        dir.path(),
        &bin,
        &format!("rpm_manual_requires '{}'", manifest.display()),
    );
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        lines(&out),
        ["freetype", "fontconfig", "libxkbcommon-x11.so.0()(64bit)"]
    );

    let versioned =
        "[package.metadata.generate-rpm.requires]\nfreetype = \"*\"\nfontconfig = \">= 2.14\"\n";
    std::fs::write(dir.path().join_local("v.toml"), versioned).expect("v");
    let (rc, _, err) = run(dir.path(), &bin, "rpm_manual_requires v.toml");
    assert_eq!(rc, 1);
    assert!(err.contains("only name = \"*\""), "{err}");

    // 다음 표(recommends)의 따옴표 키는 수동 Requires로 읽지 않는다. Recommends는 rpm -qpR에도 나오지 않는다.
    let with_recommends = "[package.metadata.generate-rpm.requires]\nfreetype = \"*\"\n\n\
                           [package.metadata.generate-rpm.recommends]\n\
                           \"libayatana-appindicator3.so.1()(64bit)\" = \"*\"\n";
    std::fs::write(dir.path().join_local("r.toml"), with_recommends).expect("r");
    let (rc, out, err) = run(dir.path(), &bin, "rpm_manual_requires r.toml");
    assert_eq!(rc, 0, "{err}");
    assert_eq!(lines(&out), ["freetype"]);

    let empty = "[package.metadata.generate-rpm.requires]\n\n[other]\nx = \"*\"\n";
    std::fs::write(dir.path().join_local("e.toml"), empty).expect("e");
    let (rc, _, err) = run(dir.path(), &bin, "rpm_manual_requires e.toml");
    assert_eq!(rc, 1);
    assert!(
        err.contains("no [package.metadata.generate-rpm.requires] entries"),
        "{err}"
    );
}

const FAKE_TOOL: &str = "#!/bin/sh\nexit 0\n";

/// check_rpm_tools를 가짜 도구 PATH에서 돌린다. `drop`은 PATH에서 뺄 도구, `generator`는 find-requires 본문.
fn tools_check(what: &str, drop: Option<&str>, generator: Option<&str>) -> (i32, String) {
    let dir = Scratch::new(what);
    let fakes: Vec<(&str, &str)> = ["rpm", "rpm2cpio", "cpio", "readelf"]
        .into_iter()
        .filter(|t| Some(*t) != drop)
        .map(|t| (t, FAKE_TOOL))
        .collect();
    let bin = tool_dir(dir.path(), &fakes);
    let gen_path = dir.path().join_local("find-requires");
    if let Some(body) = generator {
        write_exec(&gen_path, body, 0o755);
    }
    let (rc, _, err) = run(
        dir.path(),
        &bin,
        &format!("check_rpm_tools '{}'", gen_path.display()),
    );
    (rc, err)
}

const GOOD_GENERATOR: &str = "#!/bin/sh\ncat >/dev/null\necho 'libc.so.6()(64bit)'\n";

#[test]
fn the_tool_check_passes_with_every_tool_and_a_working_generator() {
    let (rc, err) = tools_check("rpm-tools-ok", None, Some(GOOD_GENERATOR));
    assert_eq!((rc, err.as_str()), (0, ""));
}

#[test]
fn the_tool_check_names_each_missing_tool() {
    let (rc, err) = tools_check("rpm-tools-nogen", None, None);
    assert_eq!(rc, 1);
    assert!(
        err.contains("rpm packaging tools missing:") && err.contains("find-requires"),
        "{err}"
    );
    for tool in ["rpm", "rpm2cpio", "cpio", "readelf"] {
        let (rc, err) = tools_check("rpm-tools-drop", Some(tool), Some(GOOD_GENERATOR));
        assert_eq!(rc, 1, "{tool}");
        assert!(
            err.contains(&format!("rpm packaging tools missing: {tool}")),
            "{tool}: {err}"
        );
    }
}

#[test]
fn the_tool_check_rejects_a_broken_generator() {
    let failing = "#!/bin/sh\ncat >/dev/null\necho 'libc.so.6()(64bit)'\nexit 3\n";
    let (rc, err) = tools_check("rpm-tools-fail", None, Some(failing));
    assert_eq!(rc, 1);
    assert!(err.contains("find-requires failed on"), "{err}");
    let empty = "#!/bin/sh\ncat >/dev/null\n";
    let (rc, err) = tools_check("rpm-tools-empty", None, Some(empty));
    assert_eq!(rc, 1);
    assert!(err.contains("printed no libc.so.6()(64bit)"), "{err}");
}

#[test]
fn a_real_elf_yields_libc_requires() {
    let dir = Scratch::new("rpm-real-elf");
    let exe = std::env::current_exe().expect("current_exe");
    let path = std::env::var_os("PATH").expect("PATH");
    let out = Command::new(bash())
        .env("LC_ALL", "C")
        .env("PATH", path)
        .arg("-c")
        .arg(". \"$1\"\nrpm_expected_requires_file \"$2\"")
        .arg("rpm-requires-test")
        .arg(script())
        .arg(&exe)
        .current_dir(dir.path())
        .output()
        .expect("bash 실행");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "readelf(binutils)가 필요하다: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.lines().any(|l| l == "libc.so.6()(64bit)"),
        "{stdout}"
    );
    assert!(
        stdout.lines().any(|l| l.starts_with("libc.so.6(GLIBC_")),
        "{stdout}"
    );
}

/// 프로세스를 계속 띄우는 스레드들. 시험이 중간에 panic 해도 Drop이 멈추고 회수해, 같은 바이너리의 다른
/// 시험과 프로세스 생성 자원을 계속 다투지 않게 한다.
struct Spawners {
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Spawners {
    fn start(count: usize) -> Self {
        let mut spawners = Self {
            stop: Arc::new(AtomicBool::new(false)),
            threads: Vec::new(),
        };
        let true_bin = find_real("true");
        for _ in 0..count {
            let stop = spawners.stop.clone();
            let true_bin = true_bin.clone();
            // 하나씩 넣어, 중간 스레드 생성이 panic 해도 이미 띄운 것은 Drop이 회수한다.
            spawners.threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Err(e) = Command::new(&true_bin).status() {
                        panic!("spawner: {e}");
                    }
                }
            }));
        }
        spawners
    }
}

impl Drop for Spawners {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let mut failed = 0;
        for thread in self.threads.drain(..) {
            if thread.join().is_err() {
                failed += 1;
            }
        }
        // 이미 panic 중이면 원래 실패를 가리지 않도록 다시 panic 하지 않는다.
        if failed > 0 && !std::thread::panicking() {
            panic!("spawner 스레드 {failed}개가 panic 했다");
        }
    }
}

/// 다른 시험 스레드가 프로세스를 계속 띄우는 동안 가짜 도구를 쓰고 곧바로 실행해도 거부되지 않는다.
/// 이 프로세스가 직접 쓰면 그 사이 fork 된 자식이 쓰기 fd를 물려받아 실행이 `ETXTBSY`로 거부된다.
#[test]
fn a_fake_tool_written_beside_spawning_threads_runs() {
    let spawners = Spawners::start(12);
    let dir = Scratch::new("rpm-fake-tool-busy");
    let mut busy = 0;
    for i in 0..200 {
        let tool = dir.path().join_local(format!("tool{}", i % 4));
        write_exec(&tool, "#!/bin/sh\nexit 0\n", 0o755);
        match Command::new(&tool).status() {
            Ok(status) => assert!(status.success(), "{status}"),
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => busy += 1,
            Err(e) => panic!("가짜 도구 실행: {e}"),
        }
    }
    drop(spawners);
    assert_eq!(busy, 0, "200번 중 {busy}번 ETXTBSY로 거부됐다");
}

#[test]
fn build_linux_pins_the_requires_generator_before_building() {
    let src =
        std::fs::read_to_string(tasty_doc_guards::repo_root().join_local("scripts/build-linux.sh"))
            .expect("build-linux.sh");
    assert!(src.contains("RPM_FIND_REQUIRES=/usr/lib/rpm/find-requires\n"));
    assert!(
        src.contains(
            "cargo generate-rpm --profile \"$PROFILE\" --auto-req find-requires --metadata-overwrite \"$RPM_ASSETS_TOML\"\n"
        ),
        "rpm Requires 방식은 저장소가 정한다"
    );
    let check = "    check_rpm_tools \"$RPM_FIND_REQUIRES\" || exit 1\n";
    let guarded = format!("if [[ \"$PROFILE\" != \"debug\" ]]; then\n{check}fi\n");
    assert!(
        src.contains(&guarded),
        "--debug는 rpm을 만들지 않아 검사를 건너뛴다"
    );
    let check_at = src.find(check).expect("check_rpm_tools 호출");
    let build_at = src.find("cargo build $CARGO_FLAGS").expect("cargo build");
    assert!(check_at < build_at, "도구 검사는 본체 빌드 전에 돈다");
    assert!(src.contains("verify_rpm_requires \"$RPM_FILE\""));
    assert!(
        !src.contains("command -v rpm &>/dev/null"),
        "rpm 검사는 도구 유무로 건너뛰지 않는다"
    );
}
