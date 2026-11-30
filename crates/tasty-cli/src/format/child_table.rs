//! `terminal|claude|codex children`·`terminal tree` 의 기본 출력. 자식 목록의 세 응답 모양
//! (`{"children"}`·bare 배열, `surface_id`·`child_surface_id`)과 트리 응답(`{"nodes"}`, `id`)에서 같은
//! 부모 ID 표를 만든다. 자식 목록은 한 단계라 `parents` 가 모든 행에서 같고, 트리는 행마다 다르다.
//! 트리의 External 노드는 `external:<키>` 로 적어, 숫자 키(`"12"`)가 surface 12 와 같은 표 ID 가 되지 않게 한다.

use std::collections::HashSet;

use anyhow::{Result, anyhow};
use serde_json::{Map, Value};

pub(crate) use super::parent_table::TABLE_FORMAT;
use super::parent_table::{self, IdOrder, TableRow};
use crate::out::out;

const COLUMNS: [&str; 7] = [
    "nickname",
    "state",
    "cwd",
    "last_report_at",
    "index",
    "confidence",
    "evidence",
];

/// 매니페스트의 문자열 인자는 값을 제한하지 못하므로 요청을 보내기 전에 CLI 가 확인한다.
pub(crate) fn wants_table(params: &Value) -> Result<bool> {
    match params.get("format").and_then(Value::as_str) {
        None | Some(TABLE_FORMAT) => Ok(true),
        Some("json") => Ok(false),
        Some(other) => Err(anyhow!(
            "{}",
            tasty_i18n::t_fmt("cli.plugin_cli.invalid_children_format", other)
        )),
    }
}

/// 자식 목록·트리 응답이면 표를 만든다. 둘 다 아니면 None.
fn table_body(result: &Value) -> Option<String> {
    let (entries, tree) = match result {
        Value::Array(entries) => (entries, false),
        other => match other.get("children") {
            Some(children) => (children.as_array()?, false),
            None => (other.get("nodes")?.as_array()?, true),
        },
    };
    let objects = entries.iter().filter_map(Value::as_object);
    // 트리 노드 중 External 키. `attach:o<n>` 원격 노드는 키 그대로다.
    let external: HashSet<&str> = if tree {
        objects
            .clone()
            .filter(|node| node.get("kind").and_then(Value::as_str) == Some("external"))
            .filter_map(|node| node.get("id").and_then(Value::as_str))
            .collect()
    } else {
        HashSet::new()
    };
    let rows = objects.map(|child| child_row(child, &external)).collect();
    Some(parent_table::render(&COLUMNS, rows, IdOrder::Numeric))
}

fn child_row(child: &Map<String, Value>, external: &HashSet<&str>) -> TableRow {
    let scalar = |key: &str| child.get(key).and_then(scalar_text);
    let node_id = |key: &str| {
        child.get(key).and_then(|value| match value {
            Value::String(key) if external.contains(key.as_str()) => {
                Some(format!("external:{key}"))
            }
            other => scalar_text(other),
        })
    };
    TableRow {
        id: scalar("child_surface_id")
            .or_else(|| scalar("surface_id"))
            .or_else(|| node_id("id"))
            .unwrap_or_default(),
        parents: node_id("parent").into_iter().collect(),
        cells: vec![
            scalar("nickname"),
            scalar("state"),
            scalar("cwd"),
            child
                .get("last_report_at")
                .and_then(Value::as_u64)
                .and_then(report_time),
            scalar("index"),
            scalar("confidence"),
            scalar("evidence"),
        ],
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// 밀리초 보고 시각을 초 단위 UTC 로 내린다.
fn report_time(millis: u64) -> Option<String> {
    let secs = i64::try_from(millis / 1000).ok()?;
    Some(crate::hook_failure::utc_from_secs(secs))
}

/// 자식 목록 응답이면 표를 쓰고 true, 아니면 아무것도 쓰지 않고 false.
pub(crate) fn write_table(result: &Value) -> Result<bool> {
    let Some(body) = table_body(result) else {
        return Ok(false);
    };
    out!("{body}")?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const HEADER: &str = "| id | parents | nickname | state | cwd | last_report_at | index | confidence | evidence |\n\
                          |---|---|---|---|---|---|---|---|---|\n";

    fn fields() -> Value {
        json!({
            "index": 2, "nickname": "lane", "state": "idle", "cwd": "/w",
            "parent": 7, "last_report_at": 1_767_613_212_999_u64,
            "confidence": "reported", "evidence": "hook_idle", "role": "ignored"
        })
    }

    #[test]
    fn the_three_response_shapes_print_the_same_table() {
        let with_id = |key: &str| {
            let mut child = fields();
            child[key] = json!(10);
            child
        };
        let expected = format!(
            "{HEADER}| 10 | 7 | lane | idle | /w | 2026-01-05T11:40:12Z | 2 | reported | hook_idle |\n"
        );
        let terminal_or_codex = json!({ "children": [with_id("surface_id")] });
        let claude = json!([with_id("child_surface_id")]);
        assert_eq!(table_body(&terminal_or_codex).as_deref(), Some(&*expected));
        assert_eq!(table_body(&claude).as_deref(), Some(&*expected));
    }

    #[test]
    fn missing_null_and_old_host_values_read_as_no_value() {
        let body = table_body(&json!({ "children": [{
            "surface_id": 3, "index": 0, "state": "active", "nickname": null, "cwd": null,
            "parent": null, "last_report_at": null,
        }, {
            "surface_id": 4, "index": 1, "state": "idle",
        }] }))
        .expect("list");
        assert_eq!(
            body,
            format!(
                "{HEADER}| 3 | - | - | active | - | - | 0 | - | - |\n| 4 | - | - | idle | - | - | 1 | - | - |\n"
            )
        );
    }

    #[test]
    fn an_external_parent_is_its_key_and_rows_sort_as_numbers() {
        let child = |id: u32| json!({ "surface_id": id, "parent": "codex:t1", "index": 0 });
        let body = table_body(&json!({ "children": [child(10), child(9)] })).expect("list");
        let lines: Vec<&str> = body.lines().skip(2).collect();
        assert!(lines[0].starts_with("| 9 | codex:t1 |"), "{body}");
        assert!(lines[1].starts_with("| 10 | codex:t1 |"), "{body}");
    }

    /// 트리의 행마다 부모가 다르고, External 노드와 그 노드를 가리키는 부모 칸은 `external:<키>` 다.
    #[test]
    fn a_tree_response_prints_one_row_per_node_with_its_own_parent() {
        let body = table_body(&json!({ "base": 3, "nodes": [
            { "id": "codex:t1", "kind": "external", "parent": null },
            { "id": 2, "kind": "surface", "parent": "codex:t1", "index": 0, "state": "idle" },
            { "id": 3, "kind": "surface", "parent": 2, "index": 1, "nickname": "me" },
            { "id": 10, "kind": "surface", "parent": 3, "index": 0 },
            { "id": 4, "kind": "surface", "parent": 3, "index": 1 },
        ], "diagnostics": [] }))
        .expect("tree");
        assert_eq!(
            body,
            format!(
                "{HEADER}| external:codex:t1 | - | - | - | - | - | - | - | - |\n\
                 | 2 | external:codex:t1 | - | idle | - | - | 0 | - | - |\n\
                 | 3 | 2 | me | - | - | - | 1 | - | - |\n\
                 | 4 | 3 | - | - | - | - | 1 | - | - |\n\
                 | 10 | 3 | - | - | - | - | 0 | - | - |\n"
            )
        );
    }

    /// External 키 `"12"` 와 그 아래 surface 12 는 다른 행이다. 원격 출처 노드는 키 그대로다.
    #[test]
    fn a_numeric_external_key_and_the_surface_with_that_number_are_two_rows() {
        let body = table_body(&json!({ "base": 12, "nodes": [
            { "id": "12", "kind": "external", "parent": null },
            { "id": 12, "kind": "surface", "parent": "12", "index": 0 },
            { "id": 13, "kind": "surface", "parent": 12, "index": 0 },
            { "id": "attach:o3", "kind": "remote", "origin": 3, "parent": null },
            { "id": 14, "kind": "surface", "parent": "attach:o3", "index": 0 },
        ], "diagnostics": [] }))
        .expect("tree");
        assert_eq!(
            body,
            format!(
                "{HEADER}| attach:o3 | - | - | - | - | - | - | - | - |\n\
                 | 14 | attach:o3 | - | - | - | - | 0 | - | - |\n\
                 | external:12 | - | - | - | - | - | - | - | - |\n\
                 | 12 | external:12 | - | - | - | - | 0 | - | - |\n\
                 | 13 | 12 | - | - | - | - | 0 | - | - |\n"
            )
        );
    }

    /// 자식 목록의 External 부모 키는 접두 없이 그대로다.
    #[test]
    fn a_children_list_keeps_its_external_parent_key_bare() {
        let body = table_body(&json!({ "children": [
            { "surface_id": 12, "parent": "12", "index": 0, "kind": "external" },
        ] }))
        .expect("list");
        assert!(
            body.lines().nth(2).unwrap().starts_with("| 12 | 12 |"),
            "{body}"
        );
    }

    #[test]
    fn no_children_is_the_two_header_lines() {
        assert_eq!(table_body(&json!([])).as_deref(), Some(HEADER));
        assert_eq!(
            table_body(&json!({ "children": [] })).as_deref(),
            Some(HEADER)
        );
    }

    #[test]
    fn a_response_that_is_not_a_list_is_left_to_the_json_printer() {
        assert!(table_body(&json!({ "error": "x" })).is_none());
    }

    #[test]
    fn report_time_rounds_down_to_the_second() {
        assert_eq!(
            report_time(1_767_613_200_999).as_deref(),
            Some("2026-01-05T11:40:00Z")
        );
    }

    #[test]
    fn only_table_and_json_are_accepted_and_table_is_the_default() {
        assert!(wants_table(&json!({})).unwrap());
        assert!(wants_table(&json!({ "format": "table" })).unwrap());
        assert!(!wants_table(&json!({ "format": "json" })).unwrap());
        assert!(wants_table(&json!({ "format": "dot" })).is_err());
    }
}
