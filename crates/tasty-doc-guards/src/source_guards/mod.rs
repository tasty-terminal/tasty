//! 빌드에서 제외되는 플랫폼·feature 코드도 소스로 읽어 검사한다.
//! 이 모듈은 tasty-doc-guards의 lib 단위 시험이다. 전용 문서 가드와 workspace 단위 시험에서 실행한다.
//! 검사 명령·트리거·실행 결과는 docs/dev-guide/ci-gates.md에서 확인한다. CI 명령이 있다는 사실만으로
//! 최근 실행이 성공했다고 판단하지 않는다.
//!
//! 주석·리터럴을 가리는 mask_non_code와 리터럴을 남기는 strip_comments 중 검사에 맞는 것을 사용한다.
//! 공용 수집에는 검사 파일 자체도 포함되며, 개별 검사는 필요한 범위를 따로 정한다.
//! 순수 판정 함수를 분리해 실제 저장소와 합성 입력에서 같은 조건을 검증한다.
//! 예외를 추가할 때는 예외 안의 실제 위반도 검출되는지 시험해야 한다.
//!
//! 함수 본문 분석만으로는 호출자의 루프·분기·호출 횟수를 알 수 없다.
//! callers_of는 호출자 한 단계의 이름·함수·루프 위치를 제공하고 arg_at은 그 호출의 인자를 읽는다.
//! 이 도구들도 타입 해석이나 실행 경로 전체를 검증하지는 않는다.

use crate::local_path::LocalPathExt as _;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::match_arms::{fn_bodies_of, fn_body, fn_definitions_of};
use crate::repo_root;
use crate::source_text::strip_comment_lines as strip_comments;

/// 약 1100개를 수집하던 시점에 일부 정상 감소를 허용해 하한 900을 정했다. 일부 파일 누락을 놓칠 수 있다.
const MIN_SCANNED_FILES: usize = 900;

/// 본체와 크레이트 소스를 수집한다. 내부 시험 코드도 포함되며 test 전용 여부는 소비자가 별도로 분류한다. 루트 tests·build.rs는 범위 밖이다.
const SCAN_ROOTS: &[&str] = &["src", "crates"];

const PRODUCT_GUARD_DIR: &str = "src/source_guards";
const SOURCE_GUARD_DIR: &str = "crates/tasty-doc-guards/src/source_guards";

fn is_guard_source(rel: &str) -> bool {
    let path = Path::new(rel);
    path.starts_with(PRODUCT_GUARD_DIR) || path.starts_with(SOURCE_GUARD_DIR)
}

fn source_guard_file(name: &str) -> PathBuf {
    Path::new(SOURCE_GUARD_DIR).join_local(Path::new(name).file_name().expect("source file name"))
}

/// 테스트 코드를 검사할 때 쓰는 범위. 루트 tests도 포함하며 제품 코드를 묻는 검사와 구분한다.
const SCAN_ROOTS_WITH_INTEGRATION_TESTS: &[&str] = &["src", "crates", "tests"];

/// 소스를 저장소 상대 경로와 LF 내용으로 수집한다. 빌드 캐시는 공용 순회 정책으로 제외한다.
fn rust_sources() -> Vec<(PathBuf, String)> {
    let out = crate::source_text::rust_sources(&repo_root(), SCAN_ROOTS);
    assert!(
        out.len() >= MIN_SCANNED_FILES,
        "소스를 {}개만 수집했다(하한 {MIN_SCANNED_FILES}). 루트와 순회 결과를 확인한다.",
        out.len()
    );
    out
}

/// 루트 tests를 더했을 때 실제 수집 수가 늘어나는지 독립 순회로 비교한다.
/// 고정 하한은 시험의 크레이트 이동 때마다 낡을 수 있어 두 범위를 비교한다.
/// tests 파일이 1개 이상인지 확인하는 것만으로는 좁은 범위에 tests가 잘못 들어간 경우를 찾지 못한다.
fn rust_sources_with_integration_tests() -> Vec<(PathBuf, String)> {
    let out = crate::source_text::rust_sources(&repo_root(), SCAN_ROOTS_WITH_INTEGRATION_TESTS);
    // 넓은 결과에서 빼서 계산하지 않아야 두 루트 목록이 같아진 실수를 검출할 수 있다.
    let narrow = rust_sources().len();
    assert!(
        out.len() > narrow,
        "tests를 포함한 수집 {}개가 기본 수집 {narrow}개보다 많지 않다. 두 루트 목록과 tests의 실제 파일을 확인한다. 파일 이동에 따라 낡는 고정 하한으로 대신하지 않는다.",
        out.len()
    );
    out
}

/// 전체 파일 수 하한을 통과해도 크레이트 하나가 빠질 수 있어 src와 각 crates 디렉터리의 집합도 비교한다.
fn scanned_units(files: &[(PathBuf, String)]) -> BTreeSet<String> {
    files.iter().filter_map(|(rel, _)| unit_of(rel)).collect()
}

/// 경로가 속한 수집 단위. 범위 밖은 None.
fn unit_of(rel: &Path) -> Option<String> {
    let mut parts = rel.components();
    let first = parts.next()?.as_os_str().to_string_lossy().into_owned();
    match first.as_str() {
        "src" => Some("src".to_owned()),
        "crates" => {
            let name = parts.next()?.as_os_str().to_string_lossy().into_owned();
            Some(format!("crates/{name}"))
        }
        _ => None,
    }
}

/// 같은 순회의 누락이 양쪽에 반복되지 않도록 매니페스트로 크레이트를 별도 수집한다.
fn expected_units() -> BTreeSet<String> {
    let root = repo_root();
    assert!(root.join_local("src").is_dir(), "`src` 스캔 루트가 없다");
    let mut out = BTreeSet::from(["src".to_owned()]);
    let entries = std::fs::read_dir(root.join_local("crates")).expect("`crates` 를 읽을 수 없다");
    for entry in entries {
        let entry = entry.expect("디렉터리 항목을 읽을 수 없다");
        let is_dir = entry.file_type().expect("파일 종류를 알 수 없다").is_dir();
        if is_dir && entry.path().join_local("Cargo.toml").is_file() {
            out.insert(format!("crates/{}", entry.file_name().to_string_lossy()));
        }
    }
    out
}

/// 수집에서 빠진 단위와 추가된 단위. 두 변화의 수가 상쇄될 수 있어 양쪽을 비교한다.
fn unit_diff(
    scanned: &BTreeSet<String>,
    expected: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    (
        expected.difference(scanned).cloned().collect(),
        scanned.difference(expected).cloned().collect(),
    )
}

/// feature로 제외될 수 있는 gfx와 macOS 전용 webview를 수집 표본으로 삼는다.
/// 소스 순회는 빌드 cfg와 무관하게 두 파일을 읽어야 한다.
/// 표본에 실제 어떤 상위 cfg가 걸렸는지는 이 검사에서 증명하지 않는다.
/// GUI 전용 계측 파일을 표본으로 쓴다. GPU의 X11 실행 시험은 운영체제 축도 쓴다.
const FEATURE_AXIS_SAMPLE: &str = "src/gfx/perf.rs";

const CFG_EXCLUDED_SAMPLES: &[&str] = &[FEATURE_AXIS_SAMPLE, "src/host_api/webview/macos.rs"];

#[test]
fn the_feature_axis_sample_is_not_also_target_gated() {
    let (_, text) = rust_sources()
        .into_iter()
        .find(|(path, _)| path == std::path::Path::new(FEATURE_AXIS_SAMPLE))
        .expect("GUI feature sample must be in the source scan");
    assert!(
        !mask_non_code(&text).contains("target_os"),
        "{FEATURE_AXIS_SAMPLE}에 운영체제 분기가 생겼다. GUI feature만 보는 표본을 고른다."
    );
}

/// 총량 하한이 놓칠 수 있는 cfg별 대표 파일의 누락을 이름으로 확인한다.
#[test]
fn the_scan_reads_files_this_build_never_compiles() {
    let scanned: BTreeSet<String> = rust_sources()
        .iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect();
    let missing: Vec<&str> = CFG_EXCLUDED_SAMPLES
        .iter()
        .copied()
        .filter(|path| !scanned.contains(*path))
        .collect();
    assert!(
        missing.is_empty(),
        "cfg별 대표 파일이 수집에 없다: {missing:?}. 파일 이동 여부와 검사 목록을 확인한다."
    );
}

#[test]
fn every_scan_unit_contributes_at_least_one_file() {
    let files = rust_sources();
    let (missing, extra) = unit_diff(&scanned_units(&files), &expected_units());
    assert!(
        missing.is_empty() && extra.is_empty(),
        "스캔 단위 집합이 어긋난다 — 빠진 단위 {missing:?} / 여분 {extra:?}. \
         개수 하한은 단위 하나가 통째로 빠져도 통과하므로 이 대조가 따로 필요하다"
    );
}

mod system_dialogs;

/// SLOC 검사에서 파일 이름으로 제외한 범위와 실제 test 전용 선언의 차이를 확인한다.
mod sloc_gate_skip_proxy;

/// 주석·문자열·문자 리터럴 마스킹은 루트 통합 시험에서도 쓰는 공용 구현을 사용한다.
pub(crate) use crate::source_text::mask_non_code;

/// 바이트 위치 pos의 줄 번호(1부터 시작).
fn line_of(masked: &str, pos: usize) -> usize {
    masked[..pos].bytes().filter(|b| *b == b'\n').count() + 1
}

fn is_word_boundary(masked: &str, pos: usize, word: &str) -> bool {
    let before = masked[..pos].chars().next_back();
    let after = masked[pos + word.len()..].chars().next();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    !before.is_some_and(ident) && !after.is_some_and(ident)
}

fn word_positions(masked: &str, word: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = masked[from..].find(word) {
        let pos = from + rel;
        if is_word_boundary(masked, pos, word) {
            out.push(pos);
        }
        from = pos + word.len();
    }
    out
}

/// 매크로가 쓰는 (), {}, [] 구분자 짝의 바이트 위치를 찾는다.
fn matching_delim(masked: &str, open: usize) -> Option<usize> {
    let opener = masked[open..].chars().next()?;
    let closer = match opener {
        '(' => ')',
        '{' => '}',
        '[' => ']',
        _ => return None,
    };
    let mut depth = 0usize;
    for (offset, c) in masked[open..].char_indices() {
        if c == opener {
            depth += 1;
        } else if c == closer {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}

/// 같은 괄호 깊이의 첫 블록 범위. 헤더의 ()·[]는 건너뛰고 ;를 먼저 만나면 본문이 없는 것으로 본다.
fn block_after(masked: &str, from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i < masked.len() {
        let c = masked[i..].chars().next()?;
        match c {
            '{' => return matching_delim(masked, i).map(|end| (i, end)),
            '(' | '[' => i = matching_delim(masked, i)? + 1,
            ';' => return None,
            _ => i += c.len_utf8(),
        }
    }
    None
}

/// fn의 이름·본문 시작/끝·키워드 위치. 본문 없는 선언은 제외한다.
fn fn_spans(masked: &str) -> Vec<(String, usize, usize, usize)> {
    let mut out = Vec::new();
    for kw in word_positions(masked, "fn") {
        let after = kw + "fn".len();
        let name: String = masked[after..]
            .chars()
            .skip_while(|c| c.is_whitespace())
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue; // `fn(u32) -> u32` 같은 타입 자리.
        }
        let Some((open, close)) = block_after(masked, after) else {
            continue;
        };
        out.push((name, open, close, kw));
    }
    out
}

/// 위치를 포함하는 가장 안쪽 fn.
fn enclosing_fn(
    spans: &[(String, usize, usize, usize)],
    pos: usize,
) -> Option<&(String, usize, usize, usize)> {
    spans
        .iter()
        .filter(|(_, open, close, _)| *open < pos && pos < *close)
        .min_by_key(|(_, open, close, _)| close - open)
}

fn next_opening_delim(masked: &str, from: usize) -> Option<usize> {
    masked[from..]
        .char_indices()
        .find(|(_, c)| matches!(c, '(' | '{' | '['))
        .map(|(offset, _)| from + offset)
}

/// 검사 디렉터리의 모든 Rust 파일이 공용 수집에 포함되는지 대조한다.
#[test]
fn the_guard_file_scans_itself() {
    let root = repo_root();
    let scanned: BTreeSet<PathBuf> = rust_sources().into_iter().map(|(path, _)| path).collect();
    for dir in [PRODUCT_GUARD_DIR, SOURCE_GUARD_DIR] {
        let mut files = 0;
        for entry in std::fs::read_dir(root.join_local(dir))
            .unwrap_or_else(|e| panic!("{dir} 가드 디렉터리를 읽지 못했다: {e}"))
        {
            let entry = entry.expect("가드 파일의 디렉터리 항목을 읽지 못했다");
            let name = entry.file_name();
            if Path::new(&name).extension().is_some_and(|ext| ext == "rs") {
                files += 1;
                let rel = Path::new(dir).join_local(name);
                assert!(
                    scanned.contains(&rel),
                    "스캔에서 가드 파일이 빠졌다: {rel:?}"
                );
            }
        }
        assert!(files > 0, "{dir}에서 Rust 파일을 찾지 못했다");
    }
}

mod define_class_return;

mod read_only_handle_mtime;

// 시험 실행에는 --no-fail-fast가 있어야 앞 바이너리의 실패 뒤에도 나머지 타깃을 실행할 수 있다.

mod debug_handler_isolation;

mod derived_plugin_tables_are_not_bypassed;

mod builtin_plugin_roster;

/// OS 휴지통 호출은 시험 빌드의 대역을 지나는 한 곳에서만 한다.
#[cfg(test)]
mod trash_has_one_door;

/// 호스트의 클립보드 텍스트 쓰기는 공통 복사 함수 하나와 문서에 적은 예외에서만 한다.
#[cfg(test)]
mod clipboard_write_has_one_door;

/// 스트림 수신 깨움은 StreamWakeGate를 거쳐서만 보낸다.
#[cfg(test)]
mod stream_wakes_go_through_the_gate;

/// 제품 코드에서 memory.db 저장소를 memory writer만 소유하는지 확인한다.
mod memory_store_has_one_owner;

mod platform_gated_dispatch_complement;

mod plugin_kind_identity;
mod plugin_only_dispatch_parity;

mod plugin_locale_specific_literals;

mod params_chokepoint;

mod reserved_ipc_prefixes;

/// 입력 처리기 모듈은 처리기 문맥 밖의 전역·공유 핸들·금지 타입·포트 생성·우회 경로에 닿지 않는다(U2a).
#[cfg(test)]
mod handler_context_reach;
/// 저장 모양과 화면 트리를 함께 바꾸는 함수는 변환 모듈 안에만 있다.
#[cfg(test)]
mod journal_and_tree_edits_meet_in_transform;
/// 메인 루프 스레드에서 도는 폴더에 끝나는 시간을 정할 수 없는 호출이 늘지 않는다.
#[cfg(test)]
mod loop_thread_waits;
/// 노드 키를 바꾸는 공개 입구는 mirror 교체 한 곳이고, tasty-model 밖은 분할 키 칸을 이름으로 묶지 않는다.
#[cfg(test)]
mod node_key_handover_has_one_door;
/// host 팝업 소유 목록은 입구 모듈 하나로만 붙이고·옮기고·떼며, 통째 교체와 별도 소속 칸을 두지 않는다.
#[cfg(test)]
mod popup_lists_have_one_door;
/// 트리 노드의 선택 칸은 View의 선택 연산과 작업판 저장의 트리 순회만 쓴다.
#[cfg(test)]
mod selection_cell_writes;
#[cfg(test)]
mod surface_objects_live_in_leaves;
#[cfg(test)]
mod tree_scan_confined;

/// 경계를 더블 클릭하면 접히는 egui 패널 입구를 쓰지 않는다.
#[cfg(test)]
mod panel_edge_toggle_is_unused;

#[cfg(test)]
mod popover_frame_call_sites;
#[cfg(test)]
mod popup_focus_edge_unread;

#[cfg(test)]
mod text_edit_hint_color;

#[cfg(test)]
mod fn_body_definitions {
    use super::{fn_bodies_of, fn_body, fn_definitions_of};

    const TWO: &str = "\
// fn f() { in_comment }
#[cfg(unix)]
fn f(m: &str) { first }
#[cfg(any())]
fn f(m: &str) { second }
fn ff() { longer_name }
";

    #[test]
    fn fn_bodies_of_reads_every_definition() {
        assert_eq!(fn_bodies_of(TWO, "fn f("), ["{ first }", "{ second }"]);
        assert_eq!(fn_bodies_of(TWO, "pub(crate) fn ff"), ["{ longer_name }"]);
    }

    #[test]
    #[should_panic(expected = "정의가 2개다")]
    fn fn_body_refuses_a_second_definition() {
        fn_body(TWO, "fn f(");
    }

    #[test]
    fn each_definition_carries_its_own_attributes() {
        let attrs: Vec<String> = fn_definitions_of(TWO, "fn f(")
            .into_iter()
            .map(|d| d.attrs)
            .collect();
        assert_eq!(attrs, ["#[cfg(unix)]", "#[cfg(any())]"]);
    }

    #[test]
    fn fn_body_reads_a_single_definition_by_its_exact_name() {
        assert_eq!(fn_body(TWO, "fn ff").as_deref(), Some("{ longer_name }"));
        assert_eq!(fn_body(TWO, "fn missing("), None);
    }
}
