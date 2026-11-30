//! 호스트 IPC prefix가 예약돼 있거나 번들 플러그인의 namespace로 분류돼 있는지 확인한다.
//! 플러그인이 호스트용 이름을 점유하면 같은 prefix의 호출이 플러그인으로 전달될 수 있다.
//! 규칙은 [플러그인 namespace 가이드](../../docs/dev-guide/plugin-development.md#cli--ipc-namespace)를 따른다.
//! 예약 목록·메서드 표는 연결된 상수로 비교하고, 번들 namespace와 겹치는 호스트 처리 이름은 소스에서 수집한다.

use std::collections::BTreeSet;

use tasty_doc_guards::ipc_source::CLAIMED_BY_A_BUNDLED_PLUGIN;
use tasty_ipc::method_meta::{DEBUG_METHODS, METHOD_TABLE, PREFIX_RULES};
use tasty_plugin_manifest::validators::RESERVED_IPC_PREFIXES;

/// 2026-09-05 호스트 메서드 276개를 측정한 뒤 빈 표를 찾도록 둔 하한이다.
const MIN_HOST_METHODS: usize = 200;

/// 2026-09-05 prefix 45개를 측정했다. 메서드 수가 그대로여도 prefix 추출이 실패할 수 있어 별도 하한을 둔다.
const MIN_HOST_PREFIXES: usize = 35;

/// 현재 호스트 메서드는 없지만 선점하지 못하도록 예약한 이름과 그 사유.
const RESERVED_AHEAD_OF_ANY_METHOD: &[(&str, &str)] = &[
    (
        "ime",
        "`surface.ime_*`(debug 전용 prefix 규칙)의 이름 공간. 최상위 `ime.*` 는 아직 없다",
    ),
    (
        "fs",
        "최상위 fs.*를 플러그인이 호스트 파일시스템 기능처럼 사용하지 못하도록 예약한다. 현재 이 prefix의 호스트 메서드는 없다.",
    ),
    (
        "ipc",
        "IPC 자체를 가리키는 이름 — plugin 이 가질 자리가 아니다",
    ),
    (
        "tool",
        "매니페스트 `[[contributes.tool]]` 이 쓰는 이름 공간",
    ),
];

/// 현재 빌드의 메서드·debug 표에서 prefix를 모은다. debug_assertions에 따라 집합이 달라지고 점 없는 이름은 전체를 prefix로 센다.
fn host_prefixes() -> BTreeSet<&'static str> {
    let methods = METHOD_TABLE
        .iter()
        .chain(DEBUG_METHODS.iter())
        .map(|(name, _)| *name);
    let rules = PREFIX_RULES.iter().map(|(name, _)| *name);
    methods
        .chain(rules)
        .filter_map(|name| name.split('.').next())
        .filter(|p| !p.is_empty())
        .collect()
}

#[test]
fn every_host_method_prefix_is_reserved_or_carries_a_reason() {
    assert!(
        METHOD_TABLE.len() >= MIN_HOST_METHODS,
        "호스트 메서드가 {}개로 하한 {MIN_HOST_METHODS} 미만이다(2026-09-05 측정 276개). 표 수집을 확인한다.",
        METHOD_TABLE.len()
    );
    let host = host_prefixes();
    assert!(
        host.len() >= MIN_HOST_PREFIXES,
        "호스트 prefix 가 {} 개뿐이다(하한 {MIN_HOST_PREFIXES})",
        host.len()
    );
    let reserved: BTreeSet<&str> = RESERVED_IPC_PREFIXES.iter().copied().collect();
    let excused: BTreeSet<&str> = CLAIMED_BY_A_BUNDLED_PLUGIN
        .iter()
        .map(|(p, _)| *p)
        .collect();

    let both: Vec<&str> = excused
        .iter()
        .copied()
        .filter(|p| reserved.contains(p))
        .collect();
    assert!(
        both.is_empty(),
        "예약과 예외에 동시에 있는 prefix다. 실제 정책을 확인해 한쪽 목록에서 제거한다: {both:?}"
    );

    let unaccounted: Vec<&str> = host
        .iter()
        .copied()
        .filter(|p| !reserved.contains(p) && !excused.contains(p))
        .collect();
    let stale: Vec<&str> = excused
        .iter()
        .copied()
        .filter(|p| !host.contains(p))
        .collect();

    assert!(
        unaccounted.is_empty() && stale.is_empty(),
        "호스트 prefix 분류가 다르다.\n  예약·예외에 없는 이름: {unaccounted:?}\n  예외에만 있는 이름: {stale:?}\n새 호스트 이름은 RESERVED_IPC_PREFIXES에 예약하거나 번들 namespace로 유지해야 하는 사유를 등록한다."
    );
}

#[test]
fn every_reserved_prefix_without_a_host_method_says_why() {
    let host = host_prefixes();
    let explained: BTreeSet<&str> = RESERVED_AHEAD_OF_ANY_METHOD
        .iter()
        .map(|(p, _)| *p)
        .collect();

    let unexplained: Vec<&str> = RESERVED_IPC_PREFIXES
        .iter()
        .copied()
        .filter(|p| !host.contains(p) && !explained.contains(p))
        .collect();
    let stale: Vec<&str> = explained
        .iter()
        .copied()
        .filter(|p| host.contains(p) || !RESERVED_IPC_PREFIXES.contains(p))
        .collect();

    assert!(
        unexplained.is_empty() && stale.is_empty(),
        "메서드 없는 예약: {unexplained:?} / 사유가 낡은 항목: {stale:?}. \
         뒤의 것은 그 prefix 에 호스트 메서드가 생겼거나 예약이 풀렸다는 뜻이라, \
         RESERVED_AHEAD_OF_ANY_METHOD 에서 빼야 한다"
    );
}

/// 집합 비교만으로는 중복을 찾지 못하므로 원래 목록의 정렬·중복도 확인한다.
#[test]
fn the_reserved_list_is_sorted_and_free_of_duplicates() {
    let mut sorted = RESERVED_IPC_PREFIXES.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.as_slice(),
        RESERVED_IPC_PREFIXES,
        "RESERVED_IPC_PREFIXES 는 사전순 · 중복 없이 유지한다"
    );
}
