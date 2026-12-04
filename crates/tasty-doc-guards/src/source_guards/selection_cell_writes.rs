//! 트리 노드의 선택 칸(`tasty_model::IdCell`·`SelectionCell`·`HintCell`)에 쓰는 곳은 칸 타입 자신
//! (`crates/tasty-model/src/layout/selection.rs`), View의 선택 연산(`src/state/layout/navigation.rs`), 작업판 불러오기·저장이
//! 도는 트리 순회(`crates/tasty-core/src/tree/`)뿐이다. 칸은 공유 참조로 쓰이므로 트리를 빌리기만 하는 다른 코드도
//! 컴파일상 쓸 수 있어, 쓰기 권한을 이 가드가 지킨다. 작업판(`SelectionScratch`)은 노드 칸이 아니라 지역 값이라
//! mirror 짓기가 그것에 쓰는 것은 대상이 아니다.
//!
//! 시험 밖 코드에서 `.write_selection(` 호출 자리를 센다. 시험 전용 파일과 `cfg(test)` 항목은 뺀다.
//! 잡지 못하는 것: 쓰기 메서드를 다른 이름의 함수로 감싸 허용 파일 밖에 연 것(감싼 함수도 허용 파일 안에 있어야
//! 하므로 그 정의가 이 가드에 걸리지는 않는다), 매크로로 만든 호출.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::{enclosing_fn, fn_spans, line_of, mask_non_code, repo_root, rust_sources};
use crate::cfg_predicate::cfg_gated_lines;
use crate::shipping_scope::test_only_files;

/// 선택 칸에 쓸 수 있는 파일과 폴더(`/`로 끝남).
const ALLOWED: &[&str] = &[
    "crates/tasty-model/src/layout/selection.rs",
    "src/state/layout/navigation.rs",
    "crates/tasty-core/src/tree/",
];

const WRITE: &str = ".write_selection(";

/// 시험 밖 호출 자리 하나.
pub(super) struct Site {
    pub(super) rel: String,
    pub(super) line: usize,
    /// 호출을 감싼 가장 안쪽 함수 이름.
    pub(super) caller: Option<String>,
    /// 감싼 함수의 본문 시작부터 호출 앞까지(가린 소스).
    pub(super) before: String,
}

fn product_sources() -> Vec<(PathBuf, String)> {
    let sources = rust_sources();
    let test_only: BTreeSet<PathBuf> = test_only_files(&repo_root(), &sources);
    sources
        .into_iter()
        .filter(|(rel, _)| !test_only.contains(rel))
        .collect()
}

/// `needle`이 시험 밖 코드에 나오는 자리. 공백·줄바꿈은 보지 않는다(rustfmt가 메서드 사슬을 나눠도 찾는다).
/// 가드 소스 자신은 뺀다.
pub(super) fn product_sites(needle: &str) -> Vec<Site> {
    let mut out = Vec::new();
    for (rel, src) in product_sources() {
        let rel = rel.to_string_lossy().replace('\\', "/");
        let first = needle
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .find(|word| !word.is_empty())
            .unwrap_or(needle);
        if super::is_guard_source(&rel) || !src.contains(first) {
            continue;
        }
        out.extend(sites_in(&rel, &src, needle));
    }
    out
}

fn sites_in(rel: &str, src: &str, needle: &str) -> Vec<Site> {
    let masked = mask_non_code(src);
    let lines: Vec<&str> = masked.lines().collect();
    let gated = cfg_gated_lines(&lines, "test");
    let spans = fn_spans(&masked);
    // 공백을 뺀 사본과 그 바이트마다의 원래 위치.
    let mut squashed = String::new();
    let mut origin = Vec::new();
    for (at, c) in masked.char_indices() {
        if !c.is_whitespace() {
            squashed.push(c);
            origin.extend(std::iter::repeat_n(at, c.len_utf8()));
        }
    }
    let needle: String = needle.chars().filter(|c| !c.is_whitespace()).collect();
    squashed
        .match_indices(needle.as_str())
        .map(|(at, _)| origin[at])
        .filter_map(|at| {
            let line = line_of(&masked, at);
            if gated.get(line - 1).copied().unwrap_or(false) {
                return None;
            }
            let enclosing = enclosing_fn(&spans, at);
            Some(Site {
                rel: rel.to_string(),
                line,
                caller: enclosing.map(|(name, ..)| name.clone()),
                before: enclosing
                    .map(|(_, open, ..)| masked[*open..at].to_string())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

fn allowed(rel: &str) -> bool {
    ALLOWED.iter().any(|place| {
        if place.ends_with('/') {
            rel.starts_with(place)
        } else {
            rel == *place
        }
    })
}

fn outside(sites: &[Site]) -> Vec<String> {
    sites
        .iter()
        .filter(|site| !allowed(&site.rel))
        .map(|site| format!("{}:{} ({:?})", site.rel, site.line, site.caller))
        .collect()
}

#[test]
fn selection_cells_are_written_only_by_navigation_and_the_tree_walk() {
    let sites = product_sites(WRITE);
    let outside = outside(&sites);
    assert!(
        outside.is_empty(),
        "선택 칸 쓰기가 허용 파일 밖에 있다. 노드 선택은 `NavigationState`의 연산과 작업판 저장으로만 쓴다:\n{}",
        outside.join("\n")
    );
    // 대조: 선택 연산 파일에 쓰기 자리가 있다(0건 판정이 빈 수집이 아님을 보인다). 칸 타입 파일은 쓰기 메서드를
    // 정의할 뿐 부르지 않고, 트리 순회(`tree/selection.rs`)는 지금 노드를 내기만 해 시험 밖 쓰기가 없다.
    let navigation = sites.iter().filter(|site| site.rel == ALLOWED[1]).count();
    assert!(
        navigation > 0,
        "{}에서 쓰기 자리를 찾지 못했다. 수집이나 허용 목록을 확인한다",
        ALLOWED[1]
    );
}

/// 허용 밖의 쓰기는 찾고, 시험 항목 안의 쓰기와 주석·문자열은 세지 않는다.
#[test]
fn the_write_scan_sees_product_writes_and_skips_tests() {
    let src = "fn product(node: &Tab) {\n    node.surface_selection().write_selection(Some(1));\n}\n\
               // node.hint().write_selection(None);\n\
               fn text() -> &'static str { \".write_selection(\" }\n\
               #[cfg(test)]\nmod tests {\n    fn t(n: &Tab) { n.surface_selection().write_selection(None); }\n}\n";
    let sites = sites_in("src/other.rs", src, WRITE);
    assert_eq!(
        sites
            .iter()
            .map(|site| (site.line, site.caller.clone()))
            .collect::<Vec<_>>(),
        [(2, Some("product".to_string()))]
    );
    assert_eq!(outside(&sites).len(), 1);
    assert!(outside(&sites_in("src/state/layout/navigation.rs", src, WRITE)).is_empty());
}
