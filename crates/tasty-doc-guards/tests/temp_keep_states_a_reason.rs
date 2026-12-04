//! 임시 폴더·파일의 자동 삭제를 끄는 호출(`keep()`·`into_path()`·`disable_cleanup(..)`)에 남기는 이유를
//! 적었는지 확인한다(docs/dev-guide/unit-test-isolation.md의 임시 폴더 절).
//!
//! 이 호출은 drop 때의 삭제를 끄므로, 이유 없이 쓰면 시험과 제품이 임시 폴더에 항목을 쌓는다. 호출이 있는 줄이나
//! 그 문장의 바로 위 주석에 `이유:`·`사유:`·`reason:`을 적어야 통과한다. 주석의 타당성은 사람이 검토한다.
//!
//! 타입을 모르는 텍스트 검사다. 코드에 `tempfile`·`TempDir`·`NamedTempFile`·`TempPath`가 나오는 파일만 보고,
//! 그 파일의 인자 없는 `.keep()`·`.into_path()`와 `.disable_cleanup(`을 호출로 본다. 다른 타입의 같은 이름
//! 메서드도 잡을 수 있고, 그 파일에 위 이름이 하나도 없는 곳에서 임시 폴더 값을 받아 끄는 호출은 놓친다.

use tasty_doc_guards::repo_root;
use tasty_doc_guards::source_text::{mask_literals, mask_non_code, rust_sources};

const SCAN_ROOTS: &[&str] = &["src", "crates", "tests"];

/// 훑은 Rust 파일 수의 하한. 2026-12-04 측정은 3638개였다. 루트 누락·빈 순회를 잡는 용도라 여유를 뒀다.
const MIN_FILES: usize = 1100;

/// 이유로 인정하는 표지. 대소문자를 가리지 않는다.
const REASON_MARKERS: &[&str] = &["이유:", "사유:", "reason:"];

/// 호출 줄 위로 이유 주석을 찾는 줄 수의 상한. 여러 줄에 걸친 문장의 첫 줄 위 주석까지 닿게 한다.
const LOOKBACK_LINES: usize = 6;

/// 임시 폴더 타입을 쓰는 파일인지 판정할 이름.
const TEMP_TYPE_NAMES: &[&str] = &["tempfile", "TempDir", "NamedTempFile", "TempPath"];

/// 자동 삭제를 끄는 호출 표기. 앞의 두 개는 인자가 없을 때만 해당한다.
const DISABLING_CALLS: &[&str] = &[".keep()", ".into_path()", ".disable_cleanup("];

#[derive(Debug, PartialEq, Eq)]
struct Site {
    line: usize,
    reasoned: bool,
}

/// 공백을 지운 코드 줄에서 호출 표기를 찾는다. `. keep ( )`처럼 띄어 쓴 표기도 같다.
fn calls_on(code_line: &str) -> usize {
    let compact: String = code_line.chars().filter(|c| !c.is_whitespace()).collect();
    DISABLING_CALLS
        .iter()
        .map(|call| compact.matches(call).count())
        .sum()
}

fn has_reason(comment_view_line: &str) -> bool {
    let Some(at) = comment_view_line.find("//") else {
        return false;
    };
    let comment = comment_view_line[at..].to_lowercase();
    REASON_MARKERS.iter().any(|m| comment.contains(m))
}

/// 문장이 끝나는 줄인지. 이유 주석을 찾을 때 앞 문장의 주석까지 거슬러 오르지 않게 한다.
fn ends_statement(code_line: &str) -> bool {
    let t = code_line.trim_end();
    t.ends_with(';') || t.ends_with('{') || t.ends_with('}')
}

/// 한 파일의 자동 삭제 해제 호출과 이유 유무를 돌려준다.
fn sites(src: &str) -> Vec<Site> {
    let code = mask_non_code(src);
    if !TEMP_TYPE_NAMES.iter().any(|name| code.contains(name)) {
        return Vec::new();
    }
    let code_lines: Vec<&str> = code.lines().collect();
    let comment_lines: Vec<String> = mask_literals(src).lines().map(str::to_string).collect();
    let mut out = Vec::new();
    for (i, line) in code_lines.iter().enumerate() {
        let n = calls_on(line);
        if n == 0 {
            continue;
        }
        let mut reasoned = has_reason(&comment_lines[i]);
        let mut j = i;
        while !reasoned && j > 0 && i - j < LOOKBACK_LINES {
            j -= 1;
            let prev_code = code_lines[j];
            if has_reason(&comment_lines[j]) {
                reasoned = true;
            } else if !prev_code.trim().is_empty() && ends_statement(prev_code) {
                break;
            }
        }
        for _ in 0..n {
            out.push(Site {
                line: i + 1,
                reasoned,
            });
        }
    }
    out
}

#[test]
fn every_disabled_temp_cleanup_states_a_reason() {
    let root = repo_root();
    let files = rust_sources(&root, SCAN_ROOTS);
    assert!(
        files.len() >= MIN_FILES,
        "훑은 Rust 파일이 {}개뿐이다(하한 {MIN_FILES}). SCAN_ROOTS와 저장소 루트를 확인한다.",
        files.len()
    );
    let mut missing = Vec::new();
    let mut total = 0;
    for (rel, src) in &files {
        for site in sites(src) {
            total += 1;
            if !site.reasoned {
                missing.push(format!("{}:{}", rel.display(), site.line));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "임시 폴더·파일의 자동 삭제를 끄면서 이유를 적지 않은 곳이 있다(전체 {total}곳 중 {}곳). 호출 줄이나 \
         그 문장 바로 위 주석에 `이유:`로 남기는 까닭과 누가 언제 지우는지를 적거나, 소유 값(TempDir)을 유지해 \
         drop에서 지워지게 한다:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}

#[test]
fn an_unreasoned_keep_is_reported_and_a_reasoned_one_is_not() {
    let src = "use tempfile::TempDir;\n\
               fn a(d: TempDir) {\n\
               \x20   let p = d.keep();\n\
               }\n\
               fn b(d: TempDir) {\n\
               \x20   // 이유: 받는 셸이 나중에 읽는다.\n\
               \x20   let p = d\n\
               \x20       .into_path();\n\
               }\n\
               fn c(d: TempDir) {\n\
               \x20   let p = d.disable_cleanup(true); // Reason: 진단용으로 남긴다.\n\
               }\n";
    assert_eq!(
        sites(src),
        vec![
            Site {
                line: 3,
                reasoned: false
            },
            Site {
                line: 8,
                reasoned: true
            },
            Site {
                line: 11,
                reasoned: true
            },
        ]
    );
}

#[test]
fn a_reason_of_the_previous_statement_does_not_count() {
    let src = "use tempfile::TempDir;\n\
               fn a(d: TempDir) {\n\
               \x20   // 이유: 앞 문장의 설명이다.\n\
               \x20   let x = 1;\n\
               \x20   let p = d.keep();\n\
               }\n";
    assert_eq!(
        sites(src),
        vec![Site {
            line: 5,
            reasoned: false
        }]
    );
}

#[test]
fn literals_comments_and_files_without_temp_types_are_skipped() {
    // 문자열·주석 안의 표기는 호출이 아니다.
    let in_text = "use tempfile::TempDir;\n\
                   fn a() {\n\
                   \x20   let s = \".keep()\"; // d.keep() 은 쓰지 않는다\n\
                   }\n";
    assert!(sites(in_text).is_empty());
    // 문자열의 표지는 이유가 아니다.
    let marker_in_string = "use tempfile::TempDir;\n\
                            fn a(d: TempDir) {\n\
                            \x20   let p = (d.keep(), \"// 이유: 아님\");\n\
                            }\n";
    assert_eq!(
        sites(marker_in_string),
        vec![Site {
            line: 3,
            reasoned: false
        }]
    );
    // 임시 폴더 타입이 없는 파일의 같은 이름 메서드는 보지 않는다.
    let unrelated = "fn a(s: Set) {\n    s.keep();\n}\n";
    assert!(sites(unrelated).is_empty());
}
