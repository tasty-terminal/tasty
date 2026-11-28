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
//!   `popup::FOCUS_EDGE_WIDTH`, `popup::{.., FOCUS_EDGE_WIDTH ..}` 가져오기(별칭·중첩 묶음 포함), popup 모듈에
//!   붙인 별칭(`popup as p`, `popup::{self as p}`)의 `p::FOCUS_EDGE_WIDTH`, popup 모듈(또는 별칭)을 `*`로 가져온
//!   파일에서 경로 없이 쓴 `FOCUS_EDGE_WIDTH`.

use super::{mask_non_code, rust_sources_with_integration_tests};
use regex::Regex;

const TOKENS_FILE: &str = "crates/tasty-design-tokens/src/generated/component.rs";
const ACCESSORS_FILE: &str = "crates/tasty-type-appearance/src/generated_component.rs";

const IDENT: &str = r"([A-Za-z_][A-Za-z0-9_]*)";

/// `{module}::{ … }` 묶음마다 바깥 중괄호 안(중첩 포함)의 바이트 범위.
fn groups(masked: &str, module: &str) -> Vec<std::ops::Range<usize>> {
    let open = Regex::new(&format!(r"\b{module}\s*::\s*\{{")).unwrap();
    open.find_iter(masked)
        .filter_map(|m| {
            let start = m.end();
            let mut depth = 1usize;
            for (i, ch) in masked[start..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(start..start + i);
                        }
                    }
                    _ => {}
                }
            }
            None
        })
        .collect()
}

/// popup 모듈을 가리키는 이름: `popup`과, 이 파일에서 붙인 별칭(`popup as p`, `popup::{self as p}`).
fn module_names(masked: &str) -> Vec<String> {
    let mut names = vec!["popup".to_string()];
    let alias = Regex::new(&format!(r"\bpopup\s+as\s+{IDENT}")).unwrap();
    names.extend(alias.captures_iter(masked).map(|c| c[1].to_string()));
    let self_alias = Regex::new(&format!(r"\bself\s+as\s+{IDENT}")).unwrap();
    for range in groups(masked, "popup") {
        names.extend(
            self_alias
                .captures_iter(&masked[range])
                .map(|c| c[1].to_string()),
        );
    }
    names
}

/// 경로 없이 쓴 상수 이름의 시작 위치. 앞이 `::`이면 다른 모듈을 거친 것이라 뺀다.
fn bare_names(masked: &str) -> Vec<usize> {
    let name = Regex::new(r"\bFOCUS_EDGE_WIDTH\b").unwrap();
    name.find_iter(masked)
        .map(|m| m.start())
        .filter(|&at| !masked[..at].trim_end().ends_with("::"))
        .collect()
}

/// 한 모듈 이름을 거쳐 상수를 읽는 위치: 경로, 가져오기 묶음, `*` 가져오기 뒤 경로 없는 이름.
fn module_reads(masked: &str, module: &str) -> Vec<usize> {
    let name = Regex::new(r"\bFOCUS_EDGE_WIDTH\b").unwrap();
    let path = Regex::new(&format!(r"\b{module}\s*::\s*FOCUS_EDGE_WIDTH\b")).unwrap();
    let mut at: Vec<usize> = path.find_iter(masked).map(|m| m.start()).collect();
    for range in groups(masked, module) {
        let base = range.start;
        at.extend(name.find_iter(&masked[range]).map(|m| base + m.start()));
    }
    let glob = Regex::new(&format!(r"\b{module}\s*::\s*\*")).unwrap();
    if glob.is_match(masked) {
        at.extend(bare_names(masked));
    }
    at
}

/// 마스킹한 원본에서 막대 토큰을 읽는 줄(1부터).
fn violations(masked: &str) -> Vec<usize> {
    let line_of = |at: usize| masked[..at].matches('\n').count() + 1;
    let accessor = Regex::new(r"\bpopup_focus_edge_(?:focused|width)\b").unwrap();
    let mut lines: Vec<usize> = accessor
        .find_iter(masked)
        .map(|m| line_of(m.start()))
        .collect();
    // 상수 이름이 없는 파일은 모듈 경로를 볼 필요가 없다(원본 대부분).
    if masked.contains("FOCUS_EDGE_WIDTH") {
        for module in module_names(masked) {
            lines.extend(module_reads(masked, &module).into_iter().map(line_of));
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

/// popup 모듈을 `{self as p}`로 별칭하거나 `*`로 가져온 뒤 읽는 경우도 잡는다. surface 모듈의 같은 이름 상수는
/// 같은 형태로 가져와도 위반이 아니다.
#[test]
fn the_check_catches_a_self_alias_and_a_glob_import_of_the_popup_module() {
    let caught = [
        (
            "use x::component::popup::{self as p};\nlet w = p::FOCUS_EDGE_WIDTH;",
            vec![2],
        ),
        (
            "use x::component::popup::*;\nlet w = FOCUS_EDGE_WIDTH;",
            vec![2],
        ),
        (
            "use x::component::popup::{self as p};\nuse p::*;\nlet w = FOCUS_EDGE_WIDTH;",
            vec![3],
        ),
        ("use x::popup::{a::{B}, FOCUS_EDGE_WIDTH};", vec![1]),
    ];
    for (src, lines) in caught {
        assert_eq!(violations(&mask_non_code(src)), lines, "caught: {src}");
    }
    let skipped = [
        "use x::component::surface::{self as s};\nlet w = s::FOCUS_EDGE_WIDTH;",
        "use x::component::surface::*;\nlet w = FOCUS_EDGE_WIDTH;",
        "use x::component::popup::*;\nlet w = surface::FOCUS_EDGE_WIDTH;",
        "use x::component::popup::{self as p};\nlet w = q::FOCUS_EDGE_WIDTH;",
    ];
    for src in skipped {
        assert!(violations(&mask_non_code(src)).is_empty(), "skipped: {src}");
    }
}
