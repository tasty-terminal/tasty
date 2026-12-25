use super::*;
use crate::repo_root;

fn read(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join_local(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// 실제 저장소의 lock → 행 → 포크 커밋의 epaint 트리. 공식 플러그인 잠금 값과의 대조는
/// 릴리스 검사(`official_plugins_lock`의 ignored 시험)가 한다.
#[test]
fn the_pinned_fork_matches_the_contract_row() {
    let cargo_lock = read("Cargo.lock");
    let row = select_row(&cargo_lock).unwrap_or_else(|e| panic!("{e}"));
    let problems = common_crate_problems(&cargo_lock);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let sha = fork_sha(row.source).unwrap_or_else(|e| panic!("{e}"));
    let fork = find_fork(&sha).unwrap_or_else(|e| panic!("{e}"));
    let tree = compare(&row, &fork).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(tree, row.vendor_tree);
}

/// 폴더 경로마다 바로 아래 항목을 적은 포크.
struct Memory(Vec<(&'static str, Entry)>);

impl ForkObjects for Memory {
    fn list(&self, path: &str) -> Result<Vec<Entry>, String> {
        Ok(self
            .0
            .iter()
            .filter(|(dir, _)| *dir == path)
            .map(|(_, entry)| entry.clone())
            .collect())
    }
}

/// 행과 같은 내용을 담은 포크에서 epaint 항목과 루트 매니페스트 항목만 바꾼 것.
fn fork(epaint: (&str, &str), root: (&str, &str)) -> Memory {
    let entry = |(mode, oid): (&str, &str), path: &str| Entry {
        mode: mode.into(),
        oid: oid.into(),
        path: path.into(),
    };
    Memory(vec![
        ("", entry(("040000", &"1".repeat(40)), "crates")),
        ("", entry(root, "Cargo.toml")),
        ("crates", entry(("040000", &"2".repeat(40)), "egui")),
        ("crates", entry(epaint, "epaint")),
    ])
}

const TREE: (&str, &str) = ("040000", ACTIVE.vendor_tree);
const ROOT: (&str, &str) = ("100644", ACTIVE.root_manifest);

#[test]
fn the_same_tree_and_root_manifest_pass() {
    assert_eq!(
        compare(&ACTIVE, &fork(TREE, ROOT)).unwrap(),
        ACTIVE.vendor_tree
    );
}

#[test]
fn a_changed_epaint_tree_is_found() {
    let other = "3".repeat(40);
    let e = compare(&ACTIVE, &fork(("040000", &other), ROOT)).unwrap_err();
    assert!(e.contains("crates/epaint") && e.contains(&other), "{e}");
}

#[test]
fn a_changed_root_manifest_is_found() {
    let e = compare(&ACTIVE, &fork(TREE, ("100644", &"3".repeat(40)))).unwrap_err();
    assert!(e.contains("루트 Cargo.toml"), "{e}");
}

#[test]
fn a_missing_epaint_folder_or_one_replaced_by_a_link_is_found() {
    let e = compare(&ACTIVE, &fork(("120000", ACTIVE.vendor_tree), ROOT)).unwrap_err();
    assert!(e.contains("epaint(040000)"), "{e}");
    let e = compare(&ACTIVE, &Memory(Vec::new())).unwrap_err();
    assert!(e.contains("epaint(040000)"), "{e}");
}

const LOCK: &str = "[[package]]\nname = \"epaint\"\nversion = \"0.37.0\"\nsource = \"SRC\"\n";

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
    let other = ACTIVE.source.replacen("544c8e3a", "5f4480c8", 1);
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
    let sha = "4d78a4857128b960236b1c777b8effd5b0bd4d66";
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
        (&*format!("git+{FORK_URL}?rev=4d78a485#4d78a485"), "40자리"),
    ] {
        let e = select_row(&lock_with(source)).unwrap_err();
        assert!(e.contains(want), "{source}: {e}");
    }
    let path_dep = "[[package]]\nname = \"epaint\"\nversion = \"0.37.0\"\n";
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
    let tree = "37251c43b1d13d12fb6d4c81f3589ace67a0ac12";
    assert!(release_link(tree, tree).is_ok());
    let e = release_link(&"0".repeat(40), tree).unwrap_err();
    assert!(e.contains("epaint_patch_tree"), "{e}");
}

/// 대체 ref 가 있는 clone 에서도 잠금 SHA 의 원본 커밋에서 트리를 읽는다. 대조값으로 대체를 따르는
/// git 이 같은 커밋에서 바꾼 트리를 읽는 것을 먼저 본다. 저장소 설정 `core.useReplaceRefs=true` 가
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
    let src = dir.join_local("crates/epaint/src");
    std::fs::create_dir_all(&src).unwrap();
    run(&["init", "-q"]);
    // 대조군이 사용자 전역 설정과 상관없이 대체 객체를 따르게 한다.
    run(&["config", "core.useReplaceRefs", "true"]);
    std::fs::write(src.join_local("lib.rs"), "original\n").unwrap();
    run(&["add", "-A"]);
    run(&["-c", "commit.gpgsign=false", "commit", "-qm", "pinned"]);
    let pinned = run(&["rev-parse", "HEAD"]);
    let tree = run(&["rev-parse", "HEAD:crates/epaint"]);
    std::fs::write(src.join_local("lib.rs"), "replaced\n").unwrap();
    run(&["-c", "commit.gpgsign=false", "commit", "-qam", "other"]);
    let other = run(&["rev-parse", "HEAD"]);
    let other_tree = run(&["rev-parse", "HEAD:crates/epaint"]);
    run(&["replace", &pinned, &other]);
    let seen = run(&["ls-tree", &format!("{pinned}:crates")]);
    assert!(seen.contains(&other_tree), "{seen}");

    let fork = GitFork {
        git_dir: dir.join_local(".git"),
        sha: pinned,
    };
    let listed = fork.list("crates").unwrap();
    assert_eq!(entry_id(&listed, "epaint", "040000").unwrap(), tree);
}
