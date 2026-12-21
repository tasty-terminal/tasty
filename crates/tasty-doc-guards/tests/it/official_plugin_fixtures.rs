//! 공식 플러그인 호스트 시험 픽스처(`crates/tasty-test-support/fixtures/official-plugins/<id>/`)가
//! 잠금 파일(`official-plugins.lock.toml`)과 맞는지 네트워크 없이 본다.
//!
//! 1. 픽스처 폴더 집합이 잠금 파일 id 집합과 같다.
//! 2. 픽스처 매니페스트의 `id`·`version`·`bundle`(없으면 true)이 잠금 항목과 같다.
//! 3. 픽스처마다 `tasty-plugin.toml`과 `lang/en.toml`이 있다(모든 플랫폼).
//! 4. 픽스처 파일에 CR 바이트가 없다. Git이 줄끝을 바꾸면 산출물과 바이트가 달라진다.
//!
//! 2번은 `scripts/sync-official-plugin-fixtures.sh --update`가 교체 전에 후보에 적용하는 판독과 같은
//! 스캐너(`scripts/lib/toml-scan.awk`)로 매니페스트를 읽는다. 두 검사가 같은 원문을 다르게 읽지 않게 한다.
//! 스캐너는 awk로 돌므로 2번은 Unix에서만 실행한다. 픽스처 원문은 OS마다 같아 Linux 실행으로 덮인다.
//!
//! 한계: 같은 version의 내용 변이(잠금 해시만 바뀐 재발행)는 보지 못한다. 그 대조는 CI의
//! `scripts/sync-official-plugin-fixtures.sh --check`가 받은 산출물과 바이트로 한다.

#[cfg(unix)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tasty_doc_guards::local_path::LocalPathExt as _;

use tasty_doc_guards::floored_walk::{
    CountedOn, Descend, Floor, Pick, walk_dirs_with_floor, walk_with_floor,
};

use tasty_doc_guards::official_plugins::{LOCK_FILE, Lock, parse_lock};
use tasty_doc_guards::plugin_manifest_scan::{TopLevel, top_level};
#[cfg(unix)]
use tasty_doc_guards::plugin_manifest_scan::{scan_file, scan_text};
use tasty_doc_guards::{OFFICIAL_PLUGIN_FIXTURES_DIR, repo_root};

fn lock() -> Lock {
    let path = repo_root().join_local(LOCK_FILE);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}를 읽지 못했다: {e}", path.display()));
    parse_lock(&text)
        .unwrap_or_else(|errors| panic!("{LOCK_FILE}를 읽지 못했다:\n  {}", errors.join("\n  ")))
}

fn fixtures_root() -> PathBuf {
    repo_root().join_local(OFFICIAL_PLUGIN_FIXTURES_DIR)
}

/// 픽스처 루트 바로 아래 폴더 순회의 하한.
const FIXTURE_DIRS_FLOOR: Floor = Floor {
    min: 1,
    measured: 8,
    measured_on: "2026-11-21",
    counted_on: CountedOn::Tree(
        "50c1597c7d — 픽스처 폴더는 잠금 id마다 하나이고, 이 커밋의 잠금 파일 [[plugin]]이 8개다.",
    ),
    why_this_gap: "폴더 수는 잠금 파일의 플러그인 수를 따르고, 잠금 id 집합과의 같음은 fixtures_are_the_locked_plugins가 따로 본다. 하한은 루트를 잘못 잡았거나 read_dir이 실패해 하나도 못 읽은 경우만 잡는다. sync --update가 들이는 후보는 잠금 항목마다 폴더가 있어 이 하한을 늘 넘으므로 두 검사의 통과 조건이 갈리지 않는다.",
};

/// 픽스처 파일 순회의 하한.
const FIXTURE_FILES_FLOOR: Floor = Floor {
    min: 2,
    measured: 40,
    measured_on: "2026-11-21",
    counted_on: CountedOn::Tree(
        "50c1597c7d — 이 커밋의 잠금 파일이 가리키는 산출물 8개에서 매니페스트 하나와 lang 4개씩을 받아 40개다.",
    ),
    why_this_gap: "플러그인마다 매니페스트와 lang 파일이 있고, 잠금 항목별 매니페스트·lang/en.toml 존재는 다른 시험이 본다. 하한은 순회가 아무것도 못 읽은 경우만 잡는다. sync --update가 들이는 후보는 잠금 항목마다 매니페스트와 en.toml 두 파일 이상이라 이 하한을 늘 넘는다.",
};

fn fixture_ids(root: &Path) -> BTreeSet<String> {
    walk_dirs_with_floor(root, root, &FIXTURE_DIRS_FLOOR, &|_| Pick::TakeAndStop)
        .unwrap_or_else(|why| panic!("{why}"))
        .into_iter()
        .map(|w| w.rel)
        .collect()
}

#[test]
fn fixtures_are_the_locked_plugins() {
    let lock = lock();
    let want: BTreeSet<String> = lock.plugins.iter().map(|p| p.id.clone()).collect();
    assert_eq!(
        fixture_ids(&fixtures_root()),
        want,
        "{OFFICIAL_PLUGIN_FIXTURES_DIR}의 폴더 집합이 잠금 파일 id 집합과 다르다. \
         잠금 파일을 갱신했으면 scripts/sync-official-plugin-fixtures.sh --update 를 실행한다"
    );
}

#[cfg(unix)]
#[test]
fn fixture_manifests_match_their_lock_entries() {
    let lock = lock();
    let root = fixtures_root();
    let mut problems = BTreeMap::new();
    for plugin in &lock.plugins {
        let path = root.join_local(&plugin.id).join_local("tasty-plugin.toml");
        let mut wrong = Vec::new();
        match scan_file(&path).and_then(|scan| top_level(&scan)) {
            Err(why) => wrong.push(format!("tasty-plugin.toml: {why}")),
            Ok(top) => {
                if top.id.as_deref() != Some(plugin.id.as_str()) {
                    wrong.push(format!("id {:?}", top.id));
                }
                if top.version.as_deref() != Some(plugin.version.as_str()) {
                    wrong.push(format!(
                        "version {:?} (잠금 {})",
                        top.version, plugin.version
                    ));
                }
                if top.bundle != plugin.bundle {
                    wrong.push(format!("bundle {} (잠금 {})", top.bundle, plugin.bundle));
                }
            }
        }
        if !wrong.is_empty() {
            problems.insert(plugin.id.clone(), wrong.join(", "));
        }
    }
    assert!(
        problems.is_empty(),
        "픽스처가 잠금 파일과 다르다. scripts/sync-official-plugin-fixtures.sh --update 로 다시 쓴다:\n  {}",
        problems
            .iter()
            .map(|(id, why)| format!("{id}: {why}"))
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

/// 스캐너와 무관한 파일 존재 검사라 모든 플랫폼에서 돈다.
#[test]
fn every_fixture_has_its_manifest_and_english_catalog() {
    // 두 필수 파일의 존재는 모든 플랫폼에서 본다. 필드 판독만 스캐너가 있는 Unix 에서 돈다.
    let lock = lock();
    let root = fixtures_root();
    let missing: Vec<String> = lock
        .plugins
        .iter()
        .flat_map(|p| ["tasty-plugin.toml", "lang/en.toml"].map(|f| (p, f)))
        .filter(|(p, f)| !root.join_local(&p.id).join_local(f).is_file())
        .map(|(p, f)| format!("{}/{f}", p.id))
        .collect();
    assert!(
        missing.is_empty(),
        "픽스처에 필수 파일이 없다. scripts/sync-official-plugin-fixtures.sh --update 로 다시 쓴다: {missing:?}"
    );
}

#[test]
fn fixtures_carry_no_carriage_returns() {
    let root = fixtures_root();
    let files = walk_with_floor(
        &root,
        &root,
        &FIXTURE_FILES_FLOOR,
        Descend::Everything,
        &|_| true,
    )
    .unwrap_or_else(|why| panic!("{why}"));
    let with_cr: Vec<String> = files
        .iter()
        .filter(|w| {
            std::fs::read(&w.path)
                .unwrap_or_else(|e| panic!("{} 를 읽지 못했다 — {e}", w.path.display()))
                .contains(&b'\r')
        })
        .map(|w| w.rel.clone())
        .collect();
    assert!(
        with_cr.is_empty(),
        "픽스처에 CR 바이트가 있다. 산출물 원문과 바이트가 달라진다:\n  {}",
        with_cr.join("\n  ")
    );
}

#[test]
fn the_top_level_reader_follows_the_scanner_records() {
    assert_eq!(
        top_level(
            "K\tbare\tid\tbasic\tcom.tasty.x\tknown\tid\nH\t[entry]\tbare\tknown\tentry\nK\tbare\tbundle\tbool\tfalse\tknown\tbundle\n"
        ),
        Ok(TopLevel {
            id: Some("com.tasty.x".to_string()),
            version: None,
            bundle: true,
        }),
        "표 머리 뒤 bundle 을 최상위로 읽었거나 빠진 bundle 을 true 로 보지 않았다"
    );
    assert_eq!(
        top_level("K\tquoted\tbundle\tbool\tfalse\n").map(|t| t.bundle),
        Ok(false)
    );
    assert!(top_level("K\tbare\tbundle\tother\t\n").is_err());
    assert!(top_level("K\tunknown\t\tbasic\tx\n").is_err());
    assert!(
        top_level("K\tbare\tbundle\tbool\tfalse\nK\tunknown\t\tbasic\tx\n").is_err(),
        "bundle 뒤의 읽지 못한 키를 놓쳤다"
    );
    assert!(
        top_level("K\tbare\tversion\tbasic\t0.2.9\nK\tbare\tversion\tbasic\t0.2.2\n").is_err(),
        "중복 version 을 마지막 값으로 덮었다"
    );
    for (what, scan) in [
        (
            "점 구분 키",
            "K\tdotted\tbundle.enabled\tbool\tfalse\tknown\tbundle\n",
        ),
        (
            "표 머리",
            "K\tbare\tid\tbasic\tx\tknown\tid\nH\t[entry]\tbare\tknown\tentry\nH\t[bundle]\tbare\tknown\tbundle\n",
        ),
        (
            "점이 든 따옴표 조각의 표",
            "H\t[]\tunknown\tknown\tbundle\n",
        ),
        ("첫 조각을 확신할 수 없는 표", "H\t[]\tunknown\tunknown\t\n"),
    ] {
        assert!(
            top_level(scan).is_err(),
            "{what}: 표가 된 bundle 을 기본값 true 로 읽었다"
        );
    }
    assert!(top_level("E\t3: 표 머리를 읽지 못했다\n").is_err());
}

/// 오프라인 가드와 sync 스크립트가 다르게 읽던 원문 두 가지. 인용 키 `"bundle"`과 여러 줄 문자열 안의
/// 가짜 `bundle = true`는 TOML로 둘 다 `bundle = false`다.
#[cfg(unix)]
#[test]
fn quoted_and_string_hidden_bundle_keys_read_like_toml() {
    for (what, body) in [
        ("인용 키", "id = \"com.tasty.x\"\n\"bundle\" = false\n"),
        (
            "여러 줄 문자열",
            "id = \"com.tasty.x\"\ndescription = \"\"\"\nbundle = true\n\"\"\"\nbundle = false\n",
        ),
    ] {
        let top = scan_text(body).and_then(|scan| top_level(&scan));
        assert_eq!(top.map(|t| t.bundle), Ok(false), "{what}");
    }
}

/// sync 시험(`tests/it/official_plugin_fixture_sync.rs`)과 같은 원문으로 표가 된 `bundle`을 거부 이유와 함께 본다.
/// 빈 인용 키 표 `[""]`와 따옴표 조각 `"bundle.other"`는 `bundle`이 아니라 기본값 true로 읽는다.
#[cfg(unix)]
#[test]
fn bundle_tables_in_raw_manifests_are_rejected_with_the_reason() {
    let head = "id = \"com.tasty.x\"\nversion = \"1.0.0\"\n";
    for (what, tail, why) in [
        ("점 구분 키", "bundle.enabled = false\n", "점 구분 키"),
        (
            "뒤쪽 표",
            "[entry]\ntype = \"process\"\n[bundle]\nenabled = false\n",
            "bundle 이 표다",
        ),
        (
            "점이 든 따옴표 조각의 표",
            "[bundle.\"x.y\"]\nenabled = false\n",
            "bundle 이 표다",
        ),
        (
            "이스케이프로 쓴 표 이름",
            "[\"bu\\u006edle\"]\nenabled = false\n",
            "확신할 수 없다",
        ),
    ] {
        let top = scan_text(&format!("{head}{tail}")).and_then(|scan| top_level(&scan));
        match top {
            Err(e) => assert!(e.contains(why), "{what}: 거부 이유가 다르다: {e}"),
            Ok(t) => panic!("{what}: 표가 된 bundle 을 {} 로 읽었다", t.bundle),
        }
    }
    for (what, tail) in [
        (
            "따옴표 조각 bundle.other",
            "\"bundle.other\".enabled = false\n",
        ),
        ("빈 인용 키 표", "[\"\"]\nenabled = false\n"),
    ] {
        let top = scan_text(&format!("{head}{tail}")).and_then(|scan| top_level(&scan));
        assert_eq!(top.map(|t| t.bundle), Ok(true), "{what}");
    }
}

/// 재귀 가드가 빼는 교체용 폴더 이름(`OFFICIAL_PLUGIN_FIXTURES_SYNC_PREFIX`)이 sync 스크립트가 만드는 이름과 같다.
#[test]
fn the_swap_folder_prefix_is_the_one_the_sync_script_creates() {
    let script =
        std::fs::read_to_string(repo_root().join_local("scripts/sync-official-plugin-fixtures.sh"))
            .expect("sync 스크립트를 읽지 못했다");
    let want = format!(
        "mktemp -d \"$parent/{}XXXXXX\"",
        tasty_doc_guards::OFFICIAL_PLUGIN_FIXTURES_SYNC_PREFIX
    );
    assert!(
        script.contains(&want),
        "sync 스크립트가 `{want}` 로 교체용 폴더를 만들지 않는다. 이름을 바꿨으면 상수도 함께 바꾼다"
    );
}
