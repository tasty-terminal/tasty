//! surface 실행 객체는 트리 잎 칸(`tasty_model::SurfaceLeaf`)에만 든다. 본체 `src`의 제품 코드가 id 키 객체
//! 맵(`HashMap<u32, Box<dyn …Surface>>`)을 필드·인수·지역으로 두지 않는지, `tasty-core`의 잎 칸 접근자가 색인의
//! 잎 주소로 찾고 workspace 전체를 돌지 않는지 확인한다.
//!
//! 잡지 못하는 것: 타입 별칭이나 다른 키·컬렉션 타입(`BTreeMap` 등)으로 만든 맵. 시험 파일과 파일 안
//! `#[cfg(test)]`·`#[cfg(all(test, …))]` 모듈 뒤의 줄은 보지 않는다. 접근자가 부르는 다른 함수 속의 반복(본문만
//! 본다). 전체 목록 함수(`leaf_objects` 등)는 모든 잎을 도는 것이 목적이라 대상 밖이다.

use super::{fn_body, repo_root, rust_sources, strip_comments};
use crate::local_path::LocalPathExt as _;

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// id 키 객체 맵 꼴을 찾는다.
fn object_maps_in(code: &str) -> Vec<String> {
    const MAP: &str = "HashMap<u32,Box<dyn";
    let code = squeeze(code);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = code[at..].find(MAP) {
        let start = at + offset + MAP.len();
        if let Some(end) = code[start..].find(">>") {
            let object = &code[start..start + end];
            if object.ends_with("Surface") {
                found.push(format!("{MAP}{object}>>"));
            }
        }
        at = start;
    }
    found
}

fn is_test_file(rel: &str) -> bool {
    rel.split('/').any(|part| part == "tests")
        || rel.ends_with("/tests.rs")
        || rel.ends_with("_tests.rs")
}

/// 파일 안 시험 모듈(`#[cfg(test)]`·`#[cfg(all(test, …))]` 다음 줄이 `mod … {`) 앞까지의 제품 줄.
fn product_part(src: &str) -> &str {
    let mut offset = 0;
    let mut lines = src.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let attribute = line.trim();
        let gates_tests =
            attribute.starts_with("#[cfg(test)]") || attribute.starts_with("#[cfg(all(test,");
        if gates_tests
            && let Some(next) = lines.peek()
            && next.trim_start().starts_with("mod ")
            && next.trim_end().ends_with('{')
        {
            return &src[..offset];
        }
        offset += line.len();
    }
    src
}

#[test]
fn product_code_keeps_no_surface_object_map() {
    let mut found = Vec::new();
    let mut scanned = 0;
    for (path, src) in rust_sources() {
        let rel = path.to_string_lossy().replace('\\', "/");
        if !rel.starts_with("src/") || is_test_file(&rel) {
            continue;
        }
        scanned += 1;
        let code = strip_comments(&src);
        for map in object_maps_in(product_part(&code)) {
            found.push(format!("{rel}: {map}"));
        }
    }
    assert!(scanned > 100, "본체 제품 파일을 {scanned}개만 읽었다");
    assert!(
        found.is_empty(),
        "surface 객체를 id 키 맵으로 든다: {found:?}. 객체는 트리 잎 칸에 둔다(engine 입구 `surface_object` 등)"
    );
}

/// 잎 칸 접근자가 workspace 전체를 도는 꼴.
const SCANS: &[&str] = &[
    "local_workspaces",
    "mirror_workspaces",
    "workspaces()",
    "workspaces_mut(",
    "all_pane_ids(",
];

fn scans_in(code: &str) -> Vec<&'static str> {
    let code = squeeze(code);
    SCANS
        .iter()
        .copied()
        .filter(|scan| code.contains(scan))
        .collect()
}

#[test]
fn leaf_object_access_reads_the_index() {
    let rel = "crates/tasty-core/src/tree/objects.rs";
    let src = strip_comments(
        &std::fs::read_to_string(repo_root().join_local(rel))
            .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
            .replace("\r\n", "\n"),
    );
    let addresses = fn_body(&src, "fn leaf_addresses(")
        .unwrap_or_else(|| panic!("{rel}: `leaf_addresses` 정의가 없다"));
    assert!(
        squeeze(&addresses).contains("self.index()"),
        "{rel}: 잎 주소는 트리 색인에서 읽는다"
    );
    for signature in [
        "fn leaf_addresses(",
        "fn object_address(",
        "pub fn has_surface_leaf(",
        "pub fn leaf_object(",
        "pub fn leaf_object_mut(",
        "pub fn has_leaf_object(",
        "pub fn put_leaf_object(",
        "pub fn take_leaf_object(",
    ] {
        let body =
            fn_body(&src, signature).unwrap_or_else(|| panic!("{rel}: `{signature}` 정의가 없다"));
        let found = scans_in(&body);
        assert!(
            found.is_empty(),
            "{signature} 에 workspace 전체를 도는 꼴이 있다: {found:?}. 색인의 잎 주소로 찾는다"
        );
    }
}

#[test]
fn a_planted_map_and_scan_are_caught() {
    assert_eq!(
        object_maps_in("surfaces: HashMap<u32, Box<dyn crate::model::Surface>>,"),
        vec!["HashMap<u32,Box<dyncrate::model::Surface>>".to_string()]
    );
    assert!(object_maps_in("x: HashMap<u32, Box<dyn Fn()>>").is_empty());
    let src = "fn a() {}\n#[cfg(test)]\nmod tests {\n    m: HashMap<u32, Box<dyn Surface>>,\n}\n";
    assert!(object_maps_in(product_part(src)).is_empty());
    assert_eq!(object_maps_in(src).len(), 1);
    assert_eq!(
        scans_in("for w in self.mirror_workspaces.iter() {}"),
        vec!["mirror_workspaces"]
    );
    assert!(scans_in("self.index().surface_leaves.get(&id)").is_empty());
}
