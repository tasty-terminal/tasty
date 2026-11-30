//! plugin_only 표식과 플러그인 host-call 처리에서 비교하는 메서드 이름을 대조한다.
//! 외부 호출을 허용하지 않는 메서드를 명시해 존재하지 않는 이름과 구별하기 위한 검사다(docs/dev-guide/api-conventions.md).
//!
//! GUI·헤드리스 파일에서 call.method == 형태의 이름을 합쳐 비교한다. 두 조합에 각각 존재하는지나
//! 실제 응답은 검증하지 않는다. 표에 없는 비교 이름도 이 대조에서는 제외한다.
//! 프로토콜 상수로 비교한 이름은 정의에서 값을 읽고, 상수 해석을 별도 시험한다.

use std::collections::BTreeSet;

use tasty_doc_guards::ipc_source::dispatched_names;
use tasty_ipc::method_meta::METHOD_TABLE;

/// 2026-09-05 호스트 메서드 276개를 측정한 뒤 빈 표를 찾도록 둔 하한이다.
const MIN_HOST_METHODS: usize = 200;

/// 2026-09-05 플러그인 전용 메서드 4개를 실행 확인한 뒤 둔 하한이다.
const MIN_PLUGIN_ONLY: usize = 4;

fn marked_plugin_only() -> BTreeSet<String> {
    METHOD_TABLE
        .iter()
        .filter(|(_, m)| m.plugin_only)
        .map(|(n, _)| (*n).to_string())
        .collect()
}

#[test]
fn the_plugin_only_mark_and_the_intercepts_are_the_same_set() {
    assert!(
        METHOD_TABLE.len() >= MIN_HOST_METHODS,
        "호스트 메서드가 {}개로 하한 {MIN_HOST_METHODS} 미만이다. 표 수집을 확인한다.",
        METHOD_TABLE.len()
    );
    let marked = marked_plugin_only();
    assert!(
        marked.len() >= MIN_PLUGIN_ONLY,
        "plugin_only 메서드가 {}개로 하한 {MIN_PLUGIN_ONLY} 미만이다(2026-09-05 측정 4개). 실제 제공 범위와 표식을 확인한다.",
        marked.len()
    );
    let dispatched = dispatched_names();

    let unmarked: Vec<&String> = dispatched
        .iter()
        .filter(|n| !marked.contains(*n))
        .filter(|n| METHOD_TABLE.iter().any(|(m, _)| *m == n.as_str()))
        .collect();
    assert!(
        unmarked.is_empty(),
        "플러그인 처리에 있고 메서드 표에도 있으나 plugin_only 표식이 없다. 외부 호출 허용 여부를 확인하고 표식을 맞춘다: {unmarked:?}"
    );

    let undispatched: Vec<&String> = marked.iter().filter(|n| !dispatched.contains(*n)).collect();
    assert!(
        undispatched.is_empty(),
        "plugin_only 메서드의 처리 이름을 두 플러그인 진입 파일에서 찾지 못했다. 실제 처리 경로와 추출 형식을 확인한다: {undispatched:?}"
    );
}
