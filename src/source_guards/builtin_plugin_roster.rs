//! 번들 플러그인 목록을 BUILTINS, 디스크 매니페스트, 패키징 문서와 카탈로그에서 대조한다.
//! BUILTINS·카탈로그는 ID 집합으로, 패키징 표는 (ID, 크레이트) 짝을 디스크에서 얻은 짝과 비교한다.
//! 개수뿐 아니라 집합을 비교해 다른 플러그인으로 바뀐 경우도 찾는다.

use std::collections::BTreeSet;
use tasty_utils::local_path::LocalPathExt as _;

use super::repo_root;
use tasty_doc_guards::builtin_source::{
    CATALOG_DOC, ID_PREFIX, PACKAGING_DOC, builtin_ids, catalog_ids, packaging_specs,
};
use tasty_doc_guards::official_plugins::{LOCK_FILE, parse_lock};

const PLUGIN_CRATE_PREFIX: &str = "tasty-plugin-";
/// 매니페스트 폴더의 최상위 `id`. 매니페스트가 없으면 None이다(번들 대상이 아닌 라이브러리 크레이트).
/// 호스트와 같은 해석기(`Manifest::read`)로 읽어 공백·인용 표기에 따라 id를 놓치지 않는다.
fn manifest_id(dir: &std::path::Path) -> Option<String> {
    if !dir.join_local("tasty-plugin.toml").is_file() {
        return None;
    }
    let manifest = tasty_plugin_manifest::Manifest::read(dir)
        .unwrap_or_else(|e| panic!("{} 매니페스트를 해석하지 못했다: {e}", dir.display()));
    Some(manifest.id)
}

/// BUILTINS와 별개로 디스크의 플러그인 매니페스트에서 ID를 읽는다. workspace 크레이트
/// (`crates/tasty-plugin-*/`)와 공식 플러그인 픽스처의 합집합이고 두 원천에 같은 id가 있으면 픽스처를 쓴다.
/// 같은 원천 안에서 id가 겹치면 두 폴더를 밝히고 멈춘다. `BUILTINS` 밖인 픽스처는 [`roster_specs`]가 뺀다.
/// 픽스처의 크레이트 이름은 공식 플러그인 레포의 이름 규칙(`tasty-plugin-<id 접미>`)으로 정한다.
fn manifest_specs() -> BTreeSet<(String, String)> {
    fn insert_once(
        by_id: &mut std::collections::BTreeMap<String, (String, std::path::PathBuf)>,
        id: String,
        crate_dir: String,
        path: std::path::PathBuf,
    ) {
        if let Some((_, prev)) = by_id.get(&id) {
            panic!(
                "같은 원천에서 id {id} 가 두 번 나온다: {} 와 {}",
                prev.display(),
                path.display()
            );
        }
        by_id.insert(id, (crate_dir, path));
    }
    let mut by_id = std::collections::BTreeMap::new();
    let crates = repo_root().join_local("crates");
    let entries = std::fs::read_dir(&crates).expect("crates/ 를 읽지 못했다");
    for e in entries.flatten() {
        let dir = e.file_name().to_string_lossy().to_string();
        if !dir.starts_with(PLUGIN_CRATE_PREFIX) {
            continue;
        }
        // 매니페스트가 없는 라이브러리 크레이트는 번들 대상이 아니다
        if let Some(id) = manifest_id(&e.path()) {
            insert_once(&mut by_id, id, dir, e.path());
        }
    }
    let mut fixture_ids = std::collections::BTreeMap::new();
    let fixtures = tasty_test_support::official_plugin_fixtures_root();
    let entries = std::fs::read_dir(&fixtures).expect("공식 플러그인 픽스처 폴더를 읽지 못했다");
    for e in entries.flatten() {
        let Some(id) = manifest_id(&e.path()) else {
            continue;
        };
        let suffix = id.strip_prefix(ID_PREFIX).unwrap_or(&id).to_string();
        insert_once(
            &mut fixture_ids,
            id,
            format!("{PLUGIN_CRATE_PREFIX}{suffix}"),
            e.path(),
        );
    }
    let fixture_only: BTreeSet<String> = fixture_ids.keys().cloned().collect();
    by_id.extend(fixture_ids);
    let disk = by_id
        .into_iter()
        .map(|(id, (crate_dir, _))| (id, crate_dir))
        .collect();
    roster_specs(disk, &fixture_only, &builtin_ids(), &unbundled_locked_ids())
        .unwrap_or_else(|why| panic!("{why}"))
}

/// 잠금 파일의 `bundle = false` id. 이 가운데 `BUILTINS` 밖인 것은 따로 받아 설치하는 공식 플러그인이다.
fn unbundled_locked_ids() -> BTreeSet<String> {
    let path = repo_root().join_local(LOCK_FILE);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} 를 읽지 못했다: {e}", path.display()));
    let lock = parse_lock(&text)
        .unwrap_or_else(|errors| panic!("{LOCK_FILE} 를 읽지 못했다:\n  {}", errors.join("\n  ")));
    lock.plugins
        .into_iter()
        .filter(|p| !p.bundle)
        .map(|p| p.id)
        .collect()
}

/// 디스크 매니페스트 가운데 대조할 것만 남긴다. `BUILTINS` 밖인 공식 플러그인 픽스처는 빼되, 그 id는 잠금
/// 파일에서 `bundle = false`여야 한다(아니면 배포 패키지에 실리는데 호스트가 번들로 모르는 플러그인이다).
/// workspace 크레이트의 매니페스트는 빼지 않는다.
fn roster_specs(
    disk: BTreeSet<(String, String)>,
    fixture_ids: &BTreeSet<String>,
    builtins: &BTreeSet<String>,
    unbundled_locked: &BTreeSet<String>,
) -> Result<BTreeSet<(String, String)>, String> {
    let outside: BTreeSet<String> = disk
        .iter()
        .map(|(id, _)| id)
        .filter(|id| fixture_ids.contains(*id) && !builtins.contains(*id))
        .cloned()
        .collect();
    let shipped: Vec<_> = outside.difference(unbundled_locked).collect();
    if !shipped.is_empty() {
        return Err(format!(
            "BUILTINS 밖인 공식 플러그인 픽스처가 잠금 파일에서 bundle = false가 아니다: {shipped:?}"
        ));
    }
    Ok(disk
        .into_iter()
        .filter(|(id, _)| !outside.contains(id))
        .collect())
}

fn ids(specs: &BTreeSet<(String, String)>) -> BTreeSet<String> {
    specs.iter().map(|(i, _)| i.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 코드 목록을 별도로 수집한 매니페스트와 대조한다.
    #[test]
    fn the_manifests_on_disk_and_the_builtin_table_name_the_same_plugins() {
        let code = builtin_ids();
        let disk = ids(&manifest_specs());
        assert!(
            disk.len() >= 5,
            "매니페스트를 {} 개밖에 못 찾았다 — 측정 실패다",
            disk.len()
        );
        assert_eq!(
            code,
            disk,
            "BUILTINS 와 디스크의 tasty-plugin.toml 이 어긋난다.\n  코드에만: {:?}\n  디스크에만: {:?}",
            code.difference(&disk).collect::<Vec<_>>(),
            disk.difference(&code).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn both_docs_that_copy_the_builtin_table_still_match_it() {
        let disk = manifest_specs();
        let packaging = packaging_specs();
        assert_eq!(
            disk,
            packaging,
            "{PACKAGING_DOC} 의 번들 목록 표(크레이트, ID)가 디스크 매니페스트와 어긋난다.\n  디스크에만: {:?}\n  문서에만: {:?}",
            disk.difference(&packaging).collect::<Vec<_>>(),
            packaging.difference(&disk).collect::<Vec<_>>(),
        );
        let code = builtin_ids();
        let catalog = catalog_ids();
        assert_eq!(
            code,
            catalog,
            "{CATALOG_DOC} 의 카탈로그가 BUILTINS 와 어긋난다.\n  코드에만: {:?}\n  문서에만: {:?}",
            code.difference(&catalog).collect::<Vec<_>>(),
            catalog.difference(&code).collect::<Vec<_>>(),
        );
    }

    /// BUILTINS 밖 픽스처는 잠금에서 bundle = false일 때만 대조에서 빠지고, workspace 크레이트는 빠지지 않는다.
    #[test]
    fn a_fixture_outside_builtins_must_be_unbundled_in_the_lock() {
        let set =
            |ids: &[&str]| -> BTreeSet<String> { ids.iter().map(|s| s.to_string()).collect() };
        let spec = |id: &str| (id.to_string(), format!("{PLUGIN_CRATE_PREFIX}{id}"));
        let disk: BTreeSet<(String, String)> = [
            spec("com.tasty.a"),
            spec("com.tasty.p"),
            spec("com.tasty.w"),
        ]
        .into();
        let fixtures = set(&["com.tasty.a", "com.tasty.p"]);
        let builtins = set(&["com.tasty.a"]);

        let kept = roster_specs(disk.clone(), &fixtures, &builtins, &set(&["com.tasty.p"]))
            .expect("bundle = false 픽스처를 빼지 못했다");
        assert_eq!(kept, [spec("com.tasty.a"), spec("com.tasty.w")].into());

        let err = roster_specs(disk, &fixtures, &builtins, &set(&[]))
            .expect_err("bundle = true인데 BUILTINS 밖인 픽스처를 놓쳤다");
        assert!(err.contains("com.tasty.p"), "{err}");
    }

    /// 같은 개수의 다른 플러그인으로 바꿔 집합 비교가 실패하는지 확인한다.
    #[test]
    fn swapping_one_entry_is_caught_although_the_count_is_unchanged() {
        let code = builtin_ids();
        let mut mutated = code.clone();
        let victim = code.iter().next().expect("빈 집합").clone();
        mutated.remove(&victim);
        mutated.insert(format!("{ID_PREFIX}not-a-real-plugin"));

        assert_eq!(
            mutated.len(),
            code.len(),
            "같은 개수를 유지하는 치환 입력이 아니다"
        );
        assert_ne!(
            mutated,
            ids(&manifest_specs()),
            "다른 플러그인으로 바꾼 목록을 같은 집합으로 판단했다"
        );
    }
}
