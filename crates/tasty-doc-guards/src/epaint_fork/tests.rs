use super::*;
use crate::official_plugins::{LOCK_FILE, parse_lock};
use crate::repo_root;

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// 실제 저장소의 lock → 행 → 포크 커밋의 객체 → 재현한 사본 트리 → 공식 플러그인 잠금 값.
/// 통합 시험 `the_lock_matches_the_host_contract`는 macOS 단위 시험 명령에 들지 않으므로 여기서도 잇는다.
#[test]
fn the_pinned_fork_matches_the_release_tree() {
    let cargo_lock = read("Cargo.lock");
    let row = select_row(&cargo_lock).unwrap_or_else(|e| panic!("{e}"));
    let problems = common_crate_problems(&cargo_lock);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let sha = fork_sha(row.source).unwrap_or_else(|e| panic!("{e}"));
    let fork = find_fork(&sha).unwrap_or_else(|e| panic!("{e}"));
    let tree = compare(&row, &fork).unwrap_or_else(|e| panic!("{e}"));
    let lock = parse_lock(&read(LOCK_FILE)).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    release_link(&lock.release.epaint_patch_tree, &tree).unwrap_or_else(|e| panic!("{e}"));
}

/// 메모리 포크. 경로는 저장소 루트 기준이다.
#[derive(Clone)]
struct Memory {
    files: BTreeMap<String, (String, Vec<u8>)>,
}

impl Memory {
    fn oid(bytes: &[u8]) -> String {
        hash_object("blob", bytes).unwrap_or_else(|e| panic!("{e}"))
    }
}

impl ForkObjects for Memory {
    fn list(&self, path: &str, recursive: bool) -> Result<Vec<Entry>, String> {
        let base = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for (p, (mode, bytes)) in &self.files {
            let Some(rest) = p.strip_prefix(&base) else {
                continue;
            };
            match (recursive, rest.split_once('/')) {
                (false, Some((dir, _))) => {
                    if seen.insert(dir.to_string()) {
                        out.push(Entry {
                            mode: "040000".into(),
                            oid: "0".repeat(40),
                            path: dir.into(),
                        });
                    }
                }
                _ => out.push(Entry {
                    mode: mode.clone(),
                    oid: Self::oid(bytes),
                    path: rest.into(),
                }),
            }
        }
        Ok(out)
    }

    fn blob(&self, oid: &str) -> Result<Vec<u8>, String> {
        self.files
            .values()
            .find(|(_, b)| Self::oid(b) == oid)
            .map(|(_, b)| b.clone())
            .ok_or_else(|| format!("blob {oid} 없음"))
    }
}

/// 합성 사본 둘(표지 하나 있는 `a.rs`, 표지 없는 `b/c.rs`)과 같은 내용을 담은 포크.
struct Case {
    row: ForkRow,
    fork: Memory,
}

const A_OLD: &[u8] = b"fn a() {}\n    // tasty patch: keep the glyph\nfn b() {}\n";
const A_NEW: &[u8] =
    b"fn a() {}\n    // Tasty patch: not part of upstream.\n    // keep the glyph\nfn b() {}\n";
const C_SRC: &[u8] = b"pub fn c() {}\n";
const EPAINT_MANIFEST: &[u8] = b"[package]\nname = \"epaint\"\n";
const ROOT_MANIFEST: &[u8] = b"[workspace]\n";

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn listing(entries: &[(&str, &[u8])]) -> String {
    entries
        .iter()
        .map(|(p, b)| format!("100644 blob {}\t{p}\n", Memory::oid(b)))
        .collect()
}

fn case() -> Case {
    let text = listing(&[
        ("Cargo.toml", &b"x"[..]),
        ("src/a.rs", A_OLD),
        ("src/b/c.rs", C_SRC),
    ]);
    let tree = tree_id(&parse_listing(&text).unwrap()).unwrap();
    let mut files = BTreeMap::new();
    for (p, b) in [
        ("Cargo.toml", ROOT_MANIFEST),
        ("crates/epaint/Cargo.toml", EPAINT_MANIFEST),
        ("crates/epaint/src/a.rs", A_NEW),
        ("crates/epaint/src/b/c.rs", C_SRC),
    ] {
        files.insert(p.to_string(), ("100644".to_string(), b.to_vec()));
    }
    Case {
        row: ForkRow {
            vendor_tree: leak(tree),
            vendor_listing: leak(text),
            epaint_manifest: leak(Memory::oid(EPAINT_MANIFEST)),
            root_manifest: leak(Memory::oid(ROOT_MANIFEST)),
            markers: 1,
            ..ACTIVE
        },
        fork: Memory { files },
    }
}

fn err(c: &Case) -> String {
    compare(&c.row, &c.fork).expect_err("변이가 통과했다")
}

fn set(c: &mut Case, path: &str, bytes: &[u8]) {
    c.fork
        .files
        .insert(path.into(), ("100644".into(), bytes.to_vec()));
}

#[test]
fn the_synthetic_case_passes() {
    let c = case();
    assert_eq!(compare(&c.row, &c.fork).unwrap(), c.row.vendor_tree);
}

#[test]
fn the_tree_of_the_real_listing_is_its_id() {
    let entries = parse_listing(ACTIVE.vendor_listing).unwrap();
    assert_eq!(entries.len(), 39);
    assert_eq!(tree_id(&entries).unwrap(), ACTIVE.vendor_tree);
}

#[test]
fn a_changed_blob_id_in_the_listing_changes_the_tree() {
    let mut c = case();
    let bad = c
        .row
        .vendor_listing
        .replacen(&Memory::oid(C_SRC), &"1".repeat(40), 1);
    c.row.vendor_listing = leak(bad);
    assert!(err(&c).contains("트리 id"), "{}", err(&c));
}

#[test]
fn a_wrong_type_column_is_refused() {
    let mut c = case();
    c.row.vendor_listing = leak(c.row.vendor_listing.replacen(" blob ", " tree ", 1));
    assert!(err(&c).contains("일반 파일 blob 이 아니다"), "{}", err(&c));
}

#[test]
fn a_quoted_path_is_refused() {
    let mut c = case();
    c.row.vendor_listing = leak(
        c.row
            .vendor_listing
            .replacen("\tsrc/a.rs", "\t\"src/a.rs\"", 1),
    );
    assert!(err(&c).contains("인용된 경로"), "{}", err(&c));
}

#[test]
fn a_duplicate_or_escaping_path_is_refused() {
    let dup = "100644 blob 1111111111111111111111111111111111111111\ta\n".repeat(2);
    assert!(parse_listing(&dup).unwrap_err().contains("중복"));
    let up = "100644 blob 1111111111111111111111111111111111111111\t../a\n";
    assert!(parse_listing(up).unwrap_err().contains("범위 밖"));
    let clash = "100644 blob 1111111111111111111111111111111111111111\ta\n\
                 100644 blob 1111111111111111111111111111111111111111\ta/b\n";
    assert!(parse_listing(clash).unwrap_err().contains("파일과 폴더"));
}

#[test]
fn one_changed_code_byte_with_the_marker_kept_is_found() {
    let mut c = case();
    set(
        &mut c,
        "crates/epaint/src/a.rs",
        &A_NEW
            .to_vec()
            .into_iter()
            .map(|b| if b == b'b' { b'x' } else { b })
            .collect::<Vec<u8>>(),
    );
    assert!(err(&c).contains("사본과 다른 파일"), "{}", err(&c));
}

#[test]
fn an_added_or_missing_file_is_found() {
    let mut c = case();
    set(&mut c, "crates/epaint/src/extra.rs", C_SRC);
    assert!(err(&c).contains("extra.rs"), "{}", err(&c));
    let mut c = case();
    c.fork.files.remove("crates/epaint/src/b/c.rs");
    assert!(err(&c).contains("b/c.rs"), "{}", err(&c));
}

#[test]
fn a_marker_pair_with_another_prefix_is_refused() {
    let mut c = case();
    set(&mut c, "crates/epaint/src/a.rs", b"fn a() {}\n    // Tasty patch: not part of upstream.\n    /// keep the glyph\nfn b() {}\n");
    assert!(err(&c).contains("같은 주석 접두"), "{}", err(&c));
}

#[test]
fn a_removed_marker_changes_the_count() {
    let mut c = case();
    set(&mut c, "crates/epaint/src/a.rs", A_OLD);
    assert!(err(&c).contains("되돌린 표지가 0개"), "{}", err(&c));
}

#[test]
fn a_symlink_entry_is_refused() {
    let mut c = case();
    c.fork.files.insert(
        "crates/epaint/src/b/c.rs".into(),
        ("120000".into(), C_SRC.to_vec()),
    );
    assert!(err(&c).contains("일반 파일이 아니다"), "{}", err(&c));
}

#[test]
fn a_changed_epaint_manifest_is_found() {
    let mut c = case();
    set(
        &mut c,
        "crates/epaint/Cargo.toml",
        b"[package]\nname = \"epaint\"\n[lib]\npath = \"other.rs\"\n",
    );
    assert!(err(&c).contains("crates/epaint/Cargo.toml"), "{}", err(&c));
    let mut c = case();
    set(
        &mut c,
        "crates/epaint/Cargo.toml",
        b"[package]\nname = \"epaint\"\n[features]\nx = []\n",
    );
    assert!(err(&c).contains("crates/epaint/Cargo.toml"), "{}", err(&c));
}

#[test]
fn a_changed_root_manifest_is_found() {
    let mut c = case();
    set(&mut c, "Cargo.toml", b"[workspace]\nmembers = []\n");
    assert!(err(&c).contains("루트 Cargo.toml"), "{}", err(&c));
}

#[test]
fn an_added_build_script_is_found() {
    let mut c = case();
    set(&mut c, "crates/epaint/build.rs", b"fn main() {}\n");
    assert!(err(&c).contains("build.rs"), "{}", err(&c));
}

#[test]
fn reversing_keeps_every_other_byte() {
    let (out, n) = reverse_markers(A_NEW).unwrap();
    assert_eq!((out.as_slice(), n), (A_OLD, 1));
    let no_lf = b"a\n// Tasty patch: not part of upstream.\n// x";
    assert_eq!(reverse_markers(no_lf).unwrap().0, b"a\n// tasty patch: x");
}

const LOCK: &str = "[[package]]\nname = \"epaint\"\nversion = \"0.31.1\"\nsource = \"SRC\"\n";

fn lock_with(source: &str) -> String {
    let mut s = LOCK.replace("SRC", source);
    for (name, version, src, sum) in COMMON_CRATES {
        s.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{src}\"\nchecksum = \"{sum}\"\n"
        ));
    }
    s
}

#[test]
fn the_row_is_chosen_by_the_whole_source() {
    assert_eq!(select_row(&lock_with(ACTIVE.source)).unwrap(), ACTIVE);
    let other = ACTIVE.source.replacen("68b3f02d", "5f4480c8", 1);
    assert!(
        select_row(&lock_with(&other))
            .unwrap_err()
            .contains("rev 와 해석한 커밋")
    );
    let sha = "5f4480c8d453c12347274ebcf790ea4639f4d196";
    let unknown = format!("git+{FORK_URL}?rev={sha}#{sha}");
    assert!(
        select_row(&lock_with(&unknown))
            .unwrap_err()
            .contains("계약 행")
    );
}

#[test]
fn sources_other_than_the_fork_pin_are_refused() {
    let sha = "68b3f02d85de99ac7a87e605566370c7653c3f78";
    for (source, want) in [
        (
            "registry+https://github.com/rust-lang/crates.io-index",
            "git 이 아니다",
        ),
        (
            &*format!("git+https://github.com/emilk/egui.git?rev={sha}#{sha}"),
            "저장소",
        ),
        (&*format!("git+{FORK_URL}#{sha}"), "?rev="),
        (&*format!("git+{FORK_URL}?rev=68b3f02d#68b3f02d"), "40자리"),
    ] {
        let e = select_row(&lock_with(source)).unwrap_err();
        assert!(e.contains(want), "{source}: {e}");
    }
    let path_dep = "[[package]]\nname = \"epaint\"\nversion = \"0.31.1\"\n";
    assert!(select_row(path_dep).unwrap_err().contains("source 가 없다"));
    let two = format!(
        "{}{}",
        lock_with(ACTIVE.source),
        LOCK.replace("SRC", ACTIVE.source)
    );
    assert!(select_row(&two).unwrap_err().contains("2개"));
}

#[test]
fn common_crates_must_keep_the_compared_values() {
    assert!(common_crate_problems(&lock_with(ACTIVE.source)).is_empty());
    let changed = lock_with(ACTIVE.source).replacen(COMMON_CRATES[0].3, &"0".repeat(64), 1);
    assert!(common_crate_problems(&changed)[0].contains("emath"));
    let unused = format!(
        "{}\n[[patch.unused]]\nname = \"x\"\n",
        lock_with(ACTIVE.source)
    );
    assert!(common_crate_problems(&unused)[0].contains("patch.unused"));
}

#[test]
fn a_changed_release_tree_breaks_the_link() {
    let lock = parse_lock(&read(LOCK_FILE)).unwrap();
    assert!(release_link(&lock.release.epaint_patch_tree, ACTIVE.vendor_tree).is_ok());
    let e = release_link(&"0".repeat(40), ACTIVE.vendor_tree).unwrap_err();
    assert!(e.contains("epaint_patch_tree"), "{e}");
}

/// 대체 ref 가 있는 clone 에서도 잠금 SHA 의 원본 커밋과 blob 을 읽는다. 대조값으로 대체를 따르는
/// git 이 같은 blob id 에서 바꾼 내용을 읽는 것을 먼저 본다. 저장소 설정 `core.useReplaceRefs=true` 가
/// 전역 설정보다 앞서므로 대조군은 사용자 설정과 무관하다.
#[test]
fn replace_refs_do_not_change_what_the_pinned_sha_reads() {
    let scratch = crate::temp_scratch::Scratch::new("epaint-fork-replace");
    let dir = scratch.path();
    let run = |args: &[&str]| -> String {
        let out = crate::git_env::command("git")
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let src = dir.join("crates/epaint/src");
    std::fs::create_dir_all(&src).unwrap();
    run(&["init", "-q"]);
    // 대조군이 사용자 전역 설정과 상관없이 대체 객체를 따르게 한다.
    run(&["config", "core.useReplaceRefs", "true"]);
    std::fs::write(src.join("lib.rs"), "original\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "commit.gpgsign=false", "commit", "-qm", "pinned"]);
    let pinned = run(&["rev-parse", "HEAD"]);
    let blob = run(&["rev-parse", "HEAD:crates/epaint/src/lib.rs"]);
    std::fs::write(src.join("lib.rs"), "replaced\n").unwrap();
    run(&["-c", "commit.gpgsign=false", "commit", "-qam", "other"]);
    let other = run(&["rev-parse", "HEAD"]);
    let other_blob = run(&["rev-parse", "HEAD:crates/epaint/src/lib.rs"]);
    run(&["replace", &pinned, &other]);
    run(&["replace", &blob, &other_blob]);
    assert_eq!(run(&["cat-file", "blob", &blob]), "replaced");

    let fork = GitFork {
        git_dir: dir.join(".git"),
        sha: pinned,
    };
    let listed = fork.list("crates/epaint/src", true).unwrap();
    assert_eq!(
        listed.iter().map(|e| e.oid.as_str()).collect::<Vec<_>>(),
        [blob.as_str()]
    );
    assert_eq!(fork.blob(&blob).unwrap(), b"original\n");
}
