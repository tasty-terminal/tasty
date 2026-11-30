//! 번들 플러그인과 접두사를 공유하는 호스트 메서드의 처리 명부를 대조한다.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::ipc_source::CLAIMED_BY_A_BUNDLED_PLUGIN;

const DISPATCH_ROOT: &str = "src/adapters/ipc/handler.rs";

/// 2026-09-05 dispatch의 메서드 리터럴 213개를 측정한 뒤 빈 수집을 찾도록 둔 하한이다.
const MIN_DISPATCH_METHOD_LITERALS: usize = 150;

/// 번들 namespace와 겹치는 호스트 처리 이름이다. 외부 호출은 대부분 먼저 플러그인으로 전달되므로
/// 플러그인이 host.call로 다시 넘겨야 호스트 구현에 도달한다. GUI 호스트가 직접 변환하는 이름은
/// 플러그인을 거치지 않는다. 비활성화는 namespace 소유를 해제하지 않는다.
/// 이 검사는 겹치는 이름의 명부를 대조하며 실제 중계 동작은 검증하지 않는다.
const SHARED_WITH_A_BUNDLED_PLUGIN: &[(&str, &str)] = &[
    (
        "image.list",
        "플러그인이 요청을 받아 host.call로 호스트의 surface 목록 조회에 전달한다",
    ),
    (
        "image.open",
        "GUI 호스트는 직접 변환하고, 헤드리스에서는 플러그인이 받아 host.call로 호스트에 전달한다",
    ),
    (
        "markdown.navigate",
        "플러그인이 markdown.navigate를 수신해 host.call로 호스트에 전달한다",
    ),
];

/// 주석을 제거한 dispatch 소스에서 메서드 형태의 리터럴을 수집한다.
fn dispatch_method_literals(src: &str) -> BTreeSet<String> {
    let body = super::strip_comments(src);
    let mut out = BTreeSet::new();
    let mut rest = body.as_str();
    while let Some(at) = rest.find('"') {
        let after = &rest[at + 1..];
        match after.find('"') {
            Some(end) => {
                let lit = &after[..end];
                let ok = lit.split_once('.').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && !b.is_empty()
                        && a.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                        && b.chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                });
                if ok {
                    out.insert(lit.to_string());
                }
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    out
}

fn dispatch_root() -> PathBuf {
    super::repo_root().join(DISPATCH_ROOT)
}

#[test]
fn the_methods_a_bundled_plugin_can_shadow_are_pinned() {
    let src = std::fs::read_to_string(dispatch_root())
        .unwrap_or_else(|e| panic!("{DISPATCH_ROOT} 읽기 실패: {e}"));
    let literals = dispatch_method_literals(&src);
    assert!(
        literals.len() >= MIN_DISPATCH_METHOD_LITERALS,
        "dispatch 리터럴을 {}개만 읽었다(하한 {MIN_DISPATCH_METHOD_LITERALS}, 2026-09-05 측정 213개). 추출 범위를 확인한다.",
        literals.len()
    );

    let claimed: BTreeSet<&str> = CLAIMED_BY_A_BUNDLED_PLUGIN
        .iter()
        .map(|(p, _)| *p)
        .collect();
    let found: BTreeSet<&str> = literals
        .iter()
        .filter(|m| m.split_once('.').is_some_and(|(p, _)| claimed.contains(p)))
        .map(|m| m.as_str())
        .collect();
    let pinned: BTreeSet<&str> = SHARED_WITH_A_BUNDLED_PLUGIN
        .iter()
        .map(|(m, _)| *m)
        .collect();

    assert_eq!(
        found, pinned,
        "번들 namespace와 겹치는 호스트 처리 이름이 달라졌다. 새 이름을 플러그인이 호스트로 중계하는지 확인해 명부에 근거를 적고, 없어진 이름은 제거한다."
    );
}

/// 검사 파일의 동결 목록을 실제 dispatch로 다시 읽지 않도록 대상 파일을 제한한다.
#[test]
fn the_dispatch_scan_root_is_a_single_file_that_is_not_this_one() {
    assert!(
        !DISPATCH_ROOT.contains("source_guards"),
        "스캔 루트({DISPATCH_ROOT})가 이 가드가 사는 곳을 포함한다"
    );
    assert!(
        dispatch_root().is_file(),
        "{DISPATCH_ROOT} 가 파일이 아니다 — 디렉터리로 넓어지면 이 가드도 삼켜진다"
    );
}
