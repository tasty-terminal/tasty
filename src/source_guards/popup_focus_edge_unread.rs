//! 팝업 포커스는 셸 테두리 쌍(`popup-border-focused`·`popup-border-unfocused`)으로 보인다(디자인 정본 RULES
//! "Popup focus"). 옛 위쪽 막대 토큰 `popup-focus-edge-focused`·`popup-focus-edge-width`는 정본에 남아 생성물에
//! 정의되지만 앱·위젯·갤러리는 읽지 않는다.
//!
//! 검사 범위는 `src/`, `crates/`, 루트 `tests/`의 Rust 원본이다. 주석·문자열은 지운 뒤 본다. 예외는 두지 않는다.
//! 생성물 두 파일의 정의 세 개는 위반 검색에서 빼고 따로 정확히 있는지 본다.
//!
//! - 접근자 `popup_focus_edge_focused`·`popup_focus_edge_width`가 단어로 나오면 위반이다(메서드·경로 호출, 함수
//!   참조 모두).
//! - 상수 `FOCUS_EDGE_WIDTH`는 surface 모듈에도 같은 이름이 있어 popup 모듈을 거친 것만 위반이다:
//!   `popup::FOCUS_EDGE_WIDTH`, `popup::{.., FOCUS_EDGE_WIDTH ..}` 가져오기(별칭 포함), popup 모듈에 붙인 별칭
//!   `p::FOCUS_EDGE_WIDTH`.

use super::{mask_non_code, rust_sources_with_integration_tests};
use regex::Regex;

const TOKENS_FILE: &str = "crates/tasty-design-tokens/src/generated/component.rs";
const ACCESSORS_FILE: &str = "crates/tasty-type-appearance/src/generated_component.rs";

/// 마스킹한 원본에서 막대 토큰을 읽는 줄(1부터).
fn violations(masked: &str) -> Vec<usize> {
    let line_of = |at: usize| masked[..at].matches('\n').count() + 1;
    let mut lines = Vec::new();
    let accessor = Regex::new(r"\bpopup_focus_edge_(?:focused|width)\b").unwrap();
    lines.extend(accessor.find_iter(masked).map(|m| line_of(m.start())));

    // popup 모듈 경로와, 파일 안에서 popup 모듈에 붙인 별칭.
    let alias = Regex::new(r"\bpopup\s+as\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap();
    let mut modules = vec!["popup".to_string()];
    modules.extend(alias.captures_iter(masked).map(|c| c[1].to_string()));
    let name = Regex::new(r"\bFOCUS_EDGE_WIDTH\b").unwrap();
    for module in modules {
        let path = Regex::new(&format!(r"\b{module}\s*::\s*FOCUS_EDGE_WIDTH\b")).unwrap();
        lines.extend(path.find_iter(masked).map(|m| line_of(m.start())));
        let group = Regex::new(&format!(r"\b{module}\s*::\s*\{{([^}}]*)\}}")).unwrap();
        for c in group.captures_iter(masked) {
            let inner = c.get(1).unwrap();
            lines.extend(
                name.find_iter(inner.as_str())
                    .map(|m| line_of(inner.start() + m.start())),
            );
        }
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

#[test]
fn nothing_reads_the_popup_focus_edge_tokens() {
    let sources = rust_sources_with_integration_tests();
    let mut found = Vec::new();
    for (rel, text) in &sources {
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel == TOKENS_FILE || rel == ACCESSORS_FILE {
            continue;
        }
        let masked = mask_non_code(text);
        found.extend(violations(&masked).into_iter().map(|line| {
            let text = text.lines().nth(line - 1).unwrap_or_default().trim();
            format!("{rel}:{line}: {text}")
        }));
    }
    assert!(
        found.is_empty(),
        "popup focus is the shell border pair; these read the bar tokens:\n{}",
        found.join("\n")
    );
}

/// 위반 검색에서 뺀 생성물에는 막대 토큰 정의 세 개가 정확히 있다. 정본이 토큰을 지우면 이 시험과 위 guard를
/// 함께 고친다.
#[test]
fn the_generated_files_define_the_bar_tokens_once() {
    let sources = rust_sources_with_integration_tests();
    let text_of = |path: &str| {
        let (_, text) = sources
            .iter()
            .find(|(rel, _)| rel.to_string_lossy().replace('\\', "/") == path)
            .unwrap_or_else(|| panic!("{path} is scanned"));
        mask_non_code(text)
    };
    let tokens = text_of(TOKENS_FILE);
    let start = tokens.find("pub mod popup {").expect("popup module");
    let end = start + tokens[start..].find("\n}").expect("popup module end");
    let popup = &tokens[start..end];
    assert_eq!(popup.matches("pub const FOCUS_EDGE_WIDTH:").count(), 1);
    assert_eq!(
        tokens.matches("pub const FOCUS_EDGE_WIDTH:").count(),
        2,
        "popup and surface each define the name"
    );
    let accessors = text_of(ACCESSORS_FILE);
    assert_eq!(
        accessors
            .matches("pub fn popup_focus_edge_focused(")
            .count(),
        1
    );
    assert_eq!(
        accessors.matches("pub fn popup_focus_edge_width(").count(),
        1
    );
}

#[test]
fn the_check_catches_every_way_to_reach_the_bar_tokens_and_skips_text_and_the_surface_name() {
    let caught = [
        "let c = theme.popup_focus_edge_focused ();",
        "let w = Theme::popup_focus_edge_width(&th);",
        "use x::popup::{A, FOCUS_EDGE_WIDTH};",
        "use x::popup as p;\nlet w = p::FOCUS_EDGE_WIDTH;",
        "use x::popup::{FOCUS_EDGE_WIDTH as W};",
        "let w = popup :: FOCUS_EDGE_WIDTH;",
    ];
    for src in caught {
        assert!(!violations(&mask_non_code(src)).is_empty(), "caught: {src}");
    }
    let skipped = [
        "// popup_focus_edge_focused",
        "let name = \"popup-focus-edge-width\";",
        "let s = \"popup_focus_edge_focused\";",
        "let w = surface::FOCUS_EDGE_WIDTH;",
        "use x::surface as s;\nlet w = s::FOCUS_EDGE_WIDTH;",
        "use x::surface::{FOCUS_EDGE_WIDTH};",
    ];
    for src in skipped {
        assert!(violations(&mask_non_code(src)).is_empty(), "skipped: {src}");
    }
    assert_eq!(
        violations(&mask_non_code(
            "fn a() {}\nuse x::popup as p;\nlet w = p::FOCUS_EDGE_WIDTH;"
        )),
        vec![3],
        "reports the line that reads it"
    );
}
