//! `official-plugins resolve`·`floor-sources`·`floor`를 합성 체크아웃과 후보 폴더로 실행한다.
//! 판정 규칙 하나하나는 라이브러리 시험(`official_plugins_resolve::tests`)이 보고, 여기서는 폴더 입력,
//! 결과 줄, 해석 잠금·누적 하한 파일, 종료 코드(0 통과 후보 있음, 1 없음, 2 입력 오류, 3 읽기 오류)를 본다.

use std::path::Path;
use std::process::{Command, Output};
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::epaint_fork::ACTIVE;
use tasty_doc_guards::official_plugins::{PLATFORMS, TSV_HEADER, artifact_file, parse_lock};
use tasty_doc_guards::official_plugins_resolve::DEFAULT_REPOSITORY;
use tasty_doc_guards::sha256::sha256_hex;
use tasty_doc_guards::temp_scratch::Scratch;

const BIN: &str = env!("CARGO_BIN_EXE_official-plugins");
const COMMIT: &str = "8c2180e0ac63e24756e1e498ad1bf8043bb6385e";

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

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, body).expect("write");
}

/// 계약 값·계약 행·BUILTINS(a, b, s)만 가진 합성 체크아웃.
fn fake_root(root: &Path) {
    write(
        &root.join_local("crates/tasty-plugin-manifest/src/types.rs"),
        "pub const HOST_API_VERSION: &str = \"1\";\npub const MANIFEST_VERSION: u32 = 1;\n",
    );
    write(
        &root.join_local("crates/tasty-plugin-protocol/Cargo.toml"),
        "[package]\nname = \"tasty-plugin-protocol\"\nversion = \"0.2.16\"\n",
    );
    write(
        &root.join_local("Cargo.lock"),
        &format!(
            "version = 4\n\n[[package]]\nname = \"epaint\"\nversion = \"{}\"\nsource = \"{}\"\n",
            ACTIVE.version, ACTIVE.source
        ),
    );
    let mut builtin = String::from("pub(crate) const BUILTINS: &[BuiltinSpec] = &[\n");
    for id in ["com.tasty.a", "com.tasty.b", "com.tasty.s"] {
        builtin.push_str(&format!(
            "    BuiltinSpec {{\n        id: \"{id}\",\n    }},\n"
        ));
    }
    builtin.push_str("];\n");
    write(
        &root.join_local("crates/tasty-host-plugin/src/builtin.rs"),
        &builtin,
    );
}

const ROWS: [(&str, &str, bool); 4] = [
    ("com.tasty.a", "0.2.0", true),
    ("com.tasty.b", "0.3.0", true),
    ("com.tasty.s", "0.1.0", false),
    ("com.tasty.x", "0.4.0", true),
];

/// 후보 폴더 하나. `tree`가 메타의 epaint 트리다.
fn candidate(dir: &Path, tag: &str, tree: &str) {
    let mut meta = format!(
        "schema = 1\n\n[release]\nrepository = \"{DEFAULT_REPOSITORY}\"\ntag = \"{tag}\"\n\
         commit = \"{COMMIT}\"\ntasty_rev = \"a7972f360c46a019afafcc1945e7a58cd527835a\"\n\
         host_api_version = \"1\"\nprotocol_version = \"0.2.16\"\nmanifest_version = 1\n\
         epaint_version = \"{}\"\nepaint_patch_tree = \"{tree}\"\n",
        ACTIVE.version
    );
    let mut assets = String::from("release-meta.toml\tsha256:00\n");
    for (id, v, bundle) in ROWS {
        meta.push_str(&format!(
            "\n[[plugin]]\nid = \"{id}\"\nversion = \"{v}\"\nbundle = {bundle}\n"
        ));
    }
    for p in PLATFORMS {
        let mut t = format!("{TSV_HEADER}\n");
        for (id, v, _) in ROWS {
            let file = artifact_file(id, v, p);
            let sha = sha256_hex(format!("{tag}{file}").as_bytes());
            t.push_str(&format!("{id}\t{v}\t{p}\t{file}\t{sha}\n"));
            assets.push_str(&format!("{file}\tsha256:{sha}\n"));
        }
        write(&dir.join_local(format!("plugins-{p}.tsv")), &t);
        assets.push_str(&format!("plugins-{p}.tsv\tsha256:00\n"));
    }
    write(&dir.join_local("release-meta.toml"), &meta);
    write(&dir.join_local("assets.tsv"), &assets);
    write(&dir.join_local("tag-commit"), &format!("{COMMIT}\n"));
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("run bin")
}

#[test]
fn resolve_writes_the_bundled_lock_for_each_passing_candidate() {
    let scratch = Scratch::new("official-plugins-resolve");
    let work = scratch.path();
    fake_root(&work.join_local("root"));
    let c = work.join_local("candidates");
    candidate(&c.join_local("v0.1.7"), "v0.1.7", &"0".repeat(40));
    candidate(&c.join_local("v0.1.6"), "v0.1.6", ACTIVE.vendor_tree);
    write(
        &work.join_local("releases.tsv"),
        "v0.1.6\tfalse\ttrue\nv0.1.7\tfalse\ttrue\nv0.1.8\ttrue\tfalse\nnightly\tfalse\ttrue\n",
    );
    write(
        &work.join_local("floor.tsv"),
        "com.tasty.a\t0.1.9\ncom.tasty.z\t1.0.0\n",
    );
    let out_dir = work.join_local("out");
    let releases = work.join_local("releases.tsv");
    let root = work.join_local("root");
    let floor_path = work.join_local("floor.tsv");
    let base = [
        "resolve",
        "--releases",
        s(&releases),
        "--candidates",
        s(&c),
        "--out",
        s(&out_dir),
        "--root",
        s(&root),
    ];
    let mut args = base.to_vec();
    args.extend(["--floor", s(&floor_path)]);
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|l| !l.starts_with("builtin\t"))
        .collect();
    assert!(
        stdout.starts_with("builtin\tcom.tasty.a\nbuiltin\tcom.tasty.b\nbuiltin\tcom.tasty.s\n"),
        "{stdout}"
    );
    assert!(
        lines[0].starts_with("candidate\tv0.1.7\tineligible\t8\t"),
        "{stdout}"
    );
    assert!(lines[1].starts_with("candidate\tv0.1.6\tok\t"), "{stdout}");
    assert!(
        lines[2].starts_with("candidate\tnightly\tineligible\t1\t"),
        "{stdout}"
    );
    assert_eq!(lines.len(), 3, "draft v0.1.8 is not a candidate: {stdout}");
    let lock = std::fs::read_to_string(out_dir.join_local("v0.1.6/official-plugins.lock.toml"))
        .expect("lock");
    let lock = parse_lock(&lock).expect("parse");
    let ids: Vec<&str> = lock.plugins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["com.tasty.a", "com.tasty.b"]);
    assert!(!out_dir.join_local("v0.1.7").exists());
    let floor = std::fs::read_to_string(out_dir.join_local("v0.1.6/floor.tsv")).expect("floor");
    assert_eq!(
        floor,
        "com.tasty.a\t0.2.0\ncom.tasty.b\t0.3.0\ncom.tasty.z\t1.0.0\n"
    );

    // 하한이 통과 후보를 떨어뜨리면 통과 후보가 없어 1이다.
    write(&work.join_local("floor.tsv"), "com.tasty.b\t0.3.1\n");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(
        text(&out).contains("candidate\tv0.1.6\tineligible\tfloor\t"),
        "{}",
        text(&out)
    );

    // 받은 파일을 읽지 못하면(파일 자리에 폴더) 바이트의 결함이 아니라 환경 오류다(3).
    std::fs::remove_file(c.join_local("v0.1.6/plugins-linux-x64.tsv")).expect("rm");
    std::fs::create_dir(c.join_local("v0.1.6/plugins-linux-x64.tsv")).expect("mkdir");
    let out = run(&base);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    std::fs::remove_dir(c.join_local("v0.1.6/plugins-linux-x64.tsv")).expect("rmdir");

    // 받은 파일이 빠진 후보 폴더는 입력 오류다(2).
    let out = run(&base);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}

#[test]
fn floor_sources_and_floor_read_the_previous_release() {
    let scratch = Scratch::new("official-plugins-floor");
    let work = scratch.path();
    let list = work.join_local("tasty-releases.tsv");
    write(
        &list,
        "v0.15.1\tfalse\tfalse\nv0.15.0\tfalse\tfalse\nv0.14.9\tfalse\ttrue\nv0.15.2\ttrue\tfalse\n",
    );
    let out = run(&[
        "floor-sources",
        "--tasty-releases",
        s(&list),
        "--target",
        "0.15.2",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "legacy\tv0.15.0\nlegacy\tv0.15.1\n"
    );

    // 전환 전 판: 잠금이 없는 태그는 건너뛰고 bundle = true 항목의 판을 모은다.
    let sources = work.join_local("sources");
    let lock = |v: &str| {
        let mut t = format!(
            "schema = 1\n\n[release]\nrepository = \"o/p\"\ntag = \"v0.1.3\"\ncommit = \"{COMMIT}\"\n\
             tasty_rev = \"{COMMIT}\"\nhost_api_version = \"1\"\nprotocol_version = \"0.2.16\"\n\
             manifest_version = 1\nepaint_version = \"0.31.1\"\nepaint_patch_tree = \"{COMMIT}\"\n\
             \n[[plugin]]\nid = \"com.tasty.a\"\nversion = \"{v}\"\nbundle = true\n"
        );
        t.push_str("\n[[plugin]]\nid = \"com.tasty.s\"\nversion = \"9.9.9\"\nbundle = false\n");
        t
    };
    write(&sources.join_local("v0.15.1.lock.toml"), &lock("0.2.5"));
    let floor_out = work.join_local("floor.tsv");
    let args = [
        "floor",
        "--tasty-releases",
        s(&list),
        "--target",
        "0.15.2",
        "--sources",
        s(&sources),
        "--out",
        s(&floor_out),
    ];
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).contains("floor_source\tlegacy\tv0.15.0\tno-lock"),
        "{}",
        text(&out)
    );
    assert_eq!(
        std::fs::read_to_string(&floor_out).expect("floor"),
        "com.tasty.a\t0.2.5\n"
    );
    // 읽히지 않는 옛 잠금은 본체 기록 결함이다.
    write(&sources.join_local("v0.15.0.lock.toml"), "schema = [\n");
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));

    // 직전 판이 0.15.2 이상이면 그 감사 묶음에서 읽고, 없으면 실패한다.
    write(&list, "v0.15.1\tfalse\tfalse\nv0.15.2\tfalse\tfalse\n");
    let args3 = [
        "floor",
        "--tasty-releases",
        s(&list),
        "--target",
        "0.15.3",
        "--sources",
        s(&sources),
        "--out",
        s(&floor_out),
    ];
    let out = run(&args3);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("하한 기록 결함"), "{}", text(&out));
    write(
        &sources.join_local("v0.15.2.resolution.txt"),
        "resolution\t1\nfloor\tcom.tasty.a\t0.3.0\n",
    );
    let out = run(&args3);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(&floor_out).expect("floor"),
        "com.tasty.a\t0.3.0\n"
    );

    // 위쪽 공개 정식 판이 있으면 역순 게시라 실패한다.
    let out = run(&[
        "floor-sources",
        "--tasty-releases",
        s(&list),
        "--target",
        "0.15.1",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(text(&out).contains("역순 게시 미지원"), "{}", text(&out));
    let out = run(&[
        "floor-sources",
        "--tasty-releases",
        s(&list),
        "--target",
        "x",
    ]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}
