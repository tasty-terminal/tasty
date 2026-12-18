//! 번들 플러그인 가드에서 읽는 BUILTINS 명부와 문서 표.

use crate::local_path::LocalPathExt as _;
use std::collections::BTreeSet;

use crate::repo_root;
use crate::source_text::strip_comment_lines as strip_comments;

pub const BUILTIN_SRC: &str = "crates/tasty-host-plugin/src/builtin.rs";
pub const PACKAGING_DOC: &str = "docs/dev-guide/plugin-packaging.md";
pub const PACKAGING_TABLE_HEAD: &str = "| crate | plugin ID |";
pub const CATALOG_DOC: &str = "docs/plugins/index.md";
const CATALOG_TABLE_HEAD: &str = "| 플러그인 (id) | 무엇 | 주요 기여 |";
/// 검사 대상 문자열을 소스에 직접 남기지 않도록 조립한다.
pub const ID_PREFIX: &str = concat!("com.", "tasty.");

pub fn read(rel: &str) -> String {
    let path = repo_root().join_local(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
}

/// `BuiltinSpec { id: "..." }` 항목에서 id를 뽑는다.
fn ids_in(block: &str) -> BTreeSet<String> {
    block
        .lines()
        .flat_map(|line| line.split('{'))
        .filter_map(|line| field(line.trim(), "id:"))
        .collect()
}

fn field(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// 주석을 지운 뒤 BUILTINS 배열 정의마다 id 집합을 읽는다.
pub fn builtin_tables() -> Vec<BTreeSet<String>> {
    builtin_tables_in(&read(BUILTIN_SRC))
}

/// [`builtin_tables`]와 같은 판독을 주어진 `builtin.rs` 원문에 한다. 공식 플러그인 해석기가 체크아웃 원문을 읽는다.
pub fn builtin_tables_in(src: &str) -> Vec<BTreeSet<String>> {
    let src = strip_comments(src);
    let mut tables = Vec::new();
    let mut cursor = 0usize;
    while let Some(i) = src[cursor..].find("const BUILTINS") {
        let start = cursor + i;
        let end = src[start..]
            .find("\n];")
            .map(|e| start + e)
            .unwrap_or(src.len());
        tables.push(ids_in(&src[start..end]));
        cursor = end;
    }
    tables
}

/// BUILTINS의 id 집합. 정의가 하나라는 것은 `builtins_is_one_table_of_plugins`가 본다.
pub fn builtin_ids() -> BTreeSet<String> {
    builtin_tables()
        .into_iter()
        .next()
        .expect("BUILTINS 정의 없음")
}

/// 지정한 머리글로 시작하는 표만 읽는다.
pub fn table_rows(doc: &str, head: &str) -> Vec<Vec<String>> {
    let text = read(doc);
    let mut rows = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if !inside {
            if t == head {
                inside = true;
            }
            continue;
        }
        if !t.starts_with('|') {
            break;
        }
        if t.chars().all(|c| "|-: ".contains(c)) {
            continue; // 구분선
        }
        rows.push(
            t.trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect(),
        );
    }
    assert!(
        !rows.is_empty(),
        "{doc} 에서 헤더 {head:?} 로 시작하는 표를 못 찾았다 — 표가 옮겨졌거나 헤더가 바뀌었다"
    );
    rows
}

pub fn backticked(cell: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = cell;
    while let Some(i) = rest.find('`') {
        let after = &rest[i + 1..];
        match after.find('`') {
            Some(j) => {
                out.push(after[..j].to_string());
                rest = &after[j + 1..];
            }
            None => break,
        }
    }
    out
}

pub fn packaging_specs() -> BTreeSet<(String, String)> {
    table_rows(PACKAGING_DOC, PACKAGING_TABLE_HEAD)
        .iter()
        .filter_map(|r| {
            let krate = backticked(r.first()?).into_iter().next()?;
            let id = backticked(r.get(1)?).into_iter().next()?;
            Some((id, krate))
        })
        .collect()
}

pub fn catalog_ids() -> BTreeSet<String> {
    table_rows(CATALOG_DOC, CATALOG_TABLE_HEAD)
        .iter()
        .filter_map(|r| {
            backticked(r.first()?)
                .into_iter()
                .find(|t| t.starts_with(ID_PREFIX))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_inline_and_multiline_builtin_specs_after_rustfmt() {
        let src = r#"
const BUILTINS: &[BuiltinSpec] = &[
    BuiltinSpec { id: "short" },
    // BuiltinSpec { id: "removed" },
    BuiltinSpec {
        id: "long",
    },
];
"#;
        assert_eq!(
            builtin_tables_in(src),
            vec![BTreeSet::from(["short".to_owned(), "long".to_owned()])]
        );
    }
}
