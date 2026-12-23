//! `workflow-get --format dot` 의 출력. Graphviz 에 바로 넘길 수 있는 DOT 본문을 응답의 실행 보기로 만든다.

use serde_json::Value;

use super::graph_table::{slots, state_label};

/// 따옴표로 싼 DOT 문자열.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn body(result: &Value) -> String {
    let workflow = &result["workflow"];
    let mut out = String::from("digraph G {\n  rankdir=LR;\n  compound=true;\n");
    let mut job = None;
    for (at, slot) in slots(workflow) {
        if job != Some(at) {
            if job.is_some() {
                out.push_str("  }\n");
            }
            // 이름이 cluster 로 시작해야 Graphviz 가 테두리를 그린다.
            out.push_str(&format!(
                "  subgraph {} {{\n    label={};\n",
                quoted(&format!("cluster_{at}")),
                quoted(at)
            ));
            job = Some(at);
        }
        out.push_str(&node(result, slot));
    }
    if job.is_some() {
        out.push_str("  }\n");
    }
    let edges = workflow.get("edges").and_then(Value::as_array);
    let edges: Vec<&Value> = edges.into_iter().flatten().collect();
    for edge in &edges {
        // 같은 쌍의 depends_on 이 있으면 binding 은 그리지 않는다.
        let covered = edge["kind"] == "binding"
            && edges.iter().any(|other| {
                other["kind"] == "depends_on"
                    && other["from"] == edge["from"]
                    && other["to"] == edge["to"]
            });
        if !covered {
            out.push_str(&edge_line(workflow, edge).unwrap_or_default());
        }
    }
    out.push_str("}\n");
    out
}

fn node(result: &Value, slot: &Value) -> String {
    let id = slot.get("id").and_then(Value::as_str).unwrap_or_default();
    let state = state_label(result, slot);
    let color = match state.as_str() {
        "ready" | "requesting" => "lightblue",
        "running" | "requested" => "yellow",
        "succeeded" => "lightgreen",
        "failed" => "salmon",
        "cancelled" => "gray",
        "skipped" | "not selected" => "lightgray",
        "unknown" => "orange",
        _ => "white",
    };
    // 갈래에서 고르지 않은 자리는 실패 때문에 건너뛴 자리와 테두리로 구분한다.
    let style = if state == "not selected" {
        "\"filled,dashed\""
    } else {
        "filled"
    };
    format!(
        "    {} [label={}, style={style}, fillcolor={color}];\n",
        quoted(id),
        quoted(&format!("{id}\n{state}")),
    )
}

/// 간선 한 줄. 앞 job 의 결과를 읽는 간선은 그 job 의 마지막 자리에서 job 테두리를 잘라 긋는다.
fn edge_line(workflow: &Value, edge: &Value) -> Option<String> {
    let to = edge.get("to")?.as_str()?;
    let kind = edge.get("kind")?.as_str()?;
    let selection = edge.get("selection").and_then(Value::as_str);
    let mut attrs = edge_attrs(kind, selection);
    let from = match edge.pointer("/from/slot").and_then(Value::as_str) {
        Some(slot) => slot,
        None => {
            let job = edge.pointer("/from/job")?.as_str()?;
            attrs.push(format!("ltail={}", quoted(&format!("cluster_{job}"))));
            let last = slots(workflow).filter(|(at, _)| *at == job).last()?;
            last.1.get("id")?.as_str()?
        }
    };
    let attrs = if attrs.is_empty() {
        String::new()
    } else {
        format!(" [{}]", attrs.join(", "))
    };
    Some(format!("  {} -> {}{attrs};\n", quoted(from), quoted(to)))
}

/// 관계는 선 모양·색과 라벨로 구분한다. Graphviz 에는 임의 파선 배열이 없어 파선 관계는 색과 라벨로
/// 가른다. 전이는 선택 상태를 라벨로 싣고, 선택된 간선은 굵게, 선택되지 않았거나 쓸 수 없는 간선은
/// 반투명으로 그린다.
fn edge_attrs(kind: &str, selection: Option<&str>) -> Vec<String> {
    let line = |style: &str, color: &str, label: &str| {
        vec![
            format!("style={style}"),
            format!("color={color}"),
            format!("label={}", quoted(label)),
        ]
    };
    match (kind, selection) {
        ("fallback", _) => line("dashed", "orangered", "fallback"),
        ("reduce", _) => line("dotted", "blue", "reduce"),
        ("binding" | "from_job", _) => line("dashed", "darkcyan", "binding"),
        ("transition", Some("selected")) => {
            let mut attrs = line("dashed", "slateblue", "selected");
            attrs.push("penwidth=2".into());
            attrs
        }
        ("transition", Some(state @ ("not_selected" | "unavailable"))) => {
            let mut attrs = line("dashed", "\"#6a5acd66\"", state);
            attrs.push("fontcolor=gray".into());
            attrs
        }
        ("transition", state) => line("dashed", "slateblue", state.unwrap_or("pending")),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::graph_table::tests::response;

    #[test]
    fn jobs_are_clusters_and_each_relation_has_its_own_line() {
        assert_eq!(
            body(&response()),
            r##"digraph G {
  rankdir=LR;
  compound=true;
  subgraph "cluster_issue" {
    label="issue";
    "review" [label="review\nfailed", style=filled, fillcolor=salmon];
    "check" [label="check\nrunning", style=filled, fillcolor=yellow];
    "late" [label="late\nrequested", style=filled, fillcolor=yellow];
    "other" [label="other\nnot selected", style="filled,dashed", fillcolor=lightgray];
  }
  subgraph "cluster_merge" {
    label="merge";
    "decide" [label="decide\nskipped", style=filled, fillcolor=lightgray];
  }
  "review" -> "check";
  "check" -> "late" [style=dashed, color=orangered, label="fallback"];
  "check" -> "other" [style=dashed, color="#6a5acd66", label="not_selected", fontcolor=gray];
  "other" -> "decide" [style=dashed, color=darkcyan, label="binding", ltail="cluster_issue"];
}
"##
        );
    }
}
