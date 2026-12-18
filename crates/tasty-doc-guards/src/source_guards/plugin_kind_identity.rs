//! 호스트의 기능 선택은 플러그인의 이름이 아니라 선언을 따른다.
use super::{rust_sources, strip_comments};
use crate::cfg_predicate::cfg_gated_lines;

fn prohibited(line: &str) -> bool {
    let compact: String = line.split_whitespace().collect();
    compact.contains("\"com.tasty.")
        || ["html", "markdown", "image", "git-viewer"]
            .iter()
            .any(|name| {
                ["kind", "kind()", "kind.as_str()"].iter().any(|expr| {
                    ["==", "!="]
                        .iter()
                        .any(|op| compact.contains(&format!("{expr}{op}\"{name}\"")))
                })
            })
}

/// 한 줄의 직접 비교와 공식 ID 리터럴을 잡는다. 상수 경유, 별칭, 여러 줄에 걸친 비교는 놓칠 수 있다.
#[test]
fn host_uses_declared_capabilities() {
    let mut hits = Vec::new();
    let mut scanned = 0;
    for (path, text) in rust_sources() {
        let rel = path.to_string_lossy().replace('\\', "/");
        if !(rel.starts_with("src/") || rel.starts_with("crates/tasty-host-plugin/src/"))
            || rel.contains("/tests/")
            || rel.contains("_tests/")
            || rel.ends_with("tests.rs")
            || rel.starts_with("src/source_guards/")
            || matches!(
                rel.as_str(),
                "crates/tasty-host-plugin/src/official.rs" | // 공식 여부 판정
                "crates/tasty-host-plugin/src/builtin.rs" // 배포 명단
            )
        {
            continue;
        }
        if !text.contains("\"com.tasty.") && !text.contains("kind") {
            continue;
        }
        scanned += 1;
        let stripped = strip_comments(&text);
        let lines: Vec<_> = stripped.lines().collect();
        let test = cfg_gated_lines(&lines, "test");
        for (i, line) in lines.iter().enumerate() {
            if !test[i]
                && (line.contains("com.tasty.") || line.contains("kind"))
                && prohibited(line)
            {
                hits.push(format!("{rel}:{} {line}", i + 1));
            }
        }
    }
    assert!(scanned > 100);
    assert!(hits.is_empty(), "{}", hits.join("\n"));
}

#[test]
fn comparison_mutation_is_rejected() {
    assert!(prohibited(r#"if remote.kind() == "html" {"#));
    assert!(!prohibited("if remote.capabilities().opens_url {"));
}
