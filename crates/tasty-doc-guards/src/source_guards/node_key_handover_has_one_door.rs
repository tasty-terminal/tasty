//! 노드 키를 바꾸는 공개 입구는 mirror 교체 한 곳이다.
//!
//! 노드 키는 노드 값을 만들 때 한 번 받고 값과 함께 옮겨진다. 키를 바꾸는 공개 함수는
//! `Workspace::take_keys_from` 하나이고, 이 함수는 두 값 중 하나가 교체 대상 슬롯이라는 제약을 타입에 담지
//! 못하므로 부르는 자리를 tasty-core의 mirror 교체 한 곳으로 고정한다. 시험도 그 교체를 거쳐 인계를 본다.
//!
//! 분할 노드의 키 칸(`PaneNode::Split`·`SurfaceLayout::Split`의 `node_id`)은 enum 변형의 공개 칸이라 패턴으로
//! `&mut`를 묶어 두 분할의 키를 맞바꿀 수 있다. 그래서 tasty-model 밖에서는 그 칸 이름을 칸 자리(구조체
//! 패턴·리터럴의 칸)에 쓰지 못하게 하고, 읽기는 `PaneNode::split_key`·`SurfaceLayout::split_node`, 생성은
//! `SurfaceLayout::split`으로 한다.
//!
//! `src/`와 `crates/` 전체(시험 파일 포함)를 주석·문자열을 가린 원문에서 본다. 한계: 매크로가 만든 이름과
//! trait 객체를 거친 간접 호출은 추적하지 않는다. 칸 자리 판정은 앞뒤 토큰만 보므로 함수 인자
//! `f(a, node_id: …)` 같은 자리도 걸린다(놓침이 아니라 과검출이고, 걸리면 이름을 바꾼다).

use crate::source_text::mask_non_code;

const DOOR: &str = "take_keys_from";
const DEFINITION: &str = "crates/tasty-model/src/layout/node_key.rs";
const CALLER: &str = "crates/tasty-core/src/tree/workspaces.rs";
const SPLIT_KEY_FIELD: &str = "node_id";
const MODEL_DIR: &str = "crates/tasty-model/";

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `name`이 식별자 토큰으로 나오는 바이트 위치(앞뒤가 식별자 문자가 아님). `r#name`도 잡는다.
fn token_positions(masked: &str, name: &str) -> Vec<usize> {
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            let before = masked[..*at].chars().next_back();
            let after = masked[at + name.len()..].chars().next();
            !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
        })
        .map(|(at, _)| at)
        .collect()
}

/// `at`에서 시작하는 식별자가 구조체 패턴·리터럴의 칸 자리인가. 앞으로는 `r#`, 공백, 바인딩 방식
/// `ref`·`mut`을 건너뛴 첫 토큰이 `{`나 `,`이고, 뒤의 첫 비공백 문자가 `:`·`,`·`}`이다.
fn is_field_position(masked: &str, at: usize, len: usize) -> bool {
    let mut head = masked[..at].strip_suffix("r#").unwrap_or(&masked[..at]);
    loop {
        head = head.trim_end();
        let stripped = ["ref", "mut"].iter().find_map(|word| {
            head.strip_suffix(word)
                .filter(|rest| !rest.chars().next_back().is_some_and(is_ident_char))
        });
        match stripped {
            Some(rest) => head = rest,
            None => break,
        }
    }
    let before_ok = matches!(head.chars().next_back(), Some('{' | ','));
    let after = masked[at + len..].trim_start();
    let after_ok = (after.starts_with(':') && !after.starts_with("::"))
        || after.starts_with(',')
        || after.starts_with('}');
    before_ok && after_ok
}

fn line_of(masked: &str, at: usize) -> usize {
    masked[..at].matches('\n').count() + 1
}

/// 원문에서 칸 자리 `node_id` 출현의 줄 번호.
fn split_key_field_lines(raw: &str) -> Vec<usize> {
    let masked = mask_non_code(raw);
    token_positions(&masked, SPLIT_KEY_FIELD)
        .into_iter()
        .filter(|at| is_field_position(&masked, *at, SPLIT_KEY_FIELD.len()))
        .map(|at| line_of(&masked, at))
        .collect()
}

#[test]
fn node_keys_change_only_through_the_mirror_replacement() {
    let files = super::rust_sources();
    let units = super::scanned_units(&files);
    for unit in ["src", "crates/tasty-core", "crates/tasty-model"] {
        assert!(
            units.contains(unit),
            "수집 단위에 `{unit}`이 없다. 순회 범위를 확인한다."
        );
    }

    let mut door_hits = Vec::new();
    let mut field_hits = Vec::new();
    let mut definition_seen = false;
    for (rel_path, raw) in &files {
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let masked = mask_non_code(raw);
        let doors = token_positions(&masked, DOOR);
        if rel == DEFINITION {
            definition_seen = !doors.is_empty();
        } else if rel == CALLER {
            if doors.len() != 1 {
                door_hits.push(format!("  {rel}: {}회(1회여야 한다)", doors.len()));
            }
        } else {
            door_hits.extend(
                doors
                    .iter()
                    .map(|at| format!("  {rel}:{}", line_of(&masked, *at))),
            );
        }
        if !rel.starts_with(MODEL_DIR) {
            field_hits.extend(
                split_key_field_lines(raw)
                    .into_iter()
                    .map(|line| format!("  {rel}:{line}")),
            );
        }
    }
    assert!(
        definition_seen,
        "`{DEFINITION}`에 `{DOOR}` 정의가 없다. 옮겼으면 이 가드의 경로를 따라 옮긴다."
    );
    assert!(
        door_hits.is_empty(),
        "`{DOOR}`는 `{CALLER}`의 mirror 교체에서 한 번만 부른다. 다른 출현:\n{}",
        door_hits.join("\n")
    );
    assert!(
        field_hits.is_empty(),
        "tasty-model 밖에서 분할 키 칸 `{SPLIT_KEY_FIELD}`을 칸 자리에 쓴다:\n{}\n읽기는 `PaneNode::split_key`·`SurfaceLayout::split_node`, 생성은 `SurfaceLayout::split`을 쓴다.",
        field_hits.join("\n")
    );
}

#[test]
fn split_key_field_position_catches_bindings_and_literals() {
    let caught = [
        "match n { PaneNode::Split { node_id, .. } => {} }",
        "match n { PaneNode::Split { first, node_id, .. } => {} }",
        "match n { PaneNode::Split { node_id: a, .. } => {} }",
        "match n { SurfaceLayout::Split { node_id: ref mut a, .. } => {} }",
        "match n { PaneNode::Split { ref mut node_id, .. } => {} }",
        "match n { PaneNode::Split { ref node_id, .. } => {} }",
        "match n { PaneNode::Split { mut node_id, .. } => {} }",
        "match n { SurfaceLayout::Split { r#node_id: a, .. } => {} }",
        "match n { SurfaceLayout::Split { ref mut r#node_id, .. } => {} }",
        "match n { S::Split {\n    first,\n    node_id,\n    ..\n} => {} }",
        "let s = SurfaceLayout::Split { direction, ratio, first, second, node_id: x };",
        "let s = SurfaceLayout::Split { direction, ratio, first, second, node_id };",
    ];
    for src in caught {
        assert_eq!(split_key_field_lines(src).len(), 1, "걸려야 한다: {src}");
    }
    let passed = [
        "fn node_id(&self) -> &str { &self.id }",
        "let a = graph.node_id();",
        "let node_id = SplitNode::allocate();",
        "set_split_hint(node_id.id(), true);",
        "let v = r#\"{\"node_id\": 1}\"#;",
        "// PaneNode::Split { node_id, .. }",
        "let s = \"Split { node_id, .. }\";",
        "let f = |a, node_id| a + node_id;",
        "let other_node_id = 1;",
    ];
    for src in passed {
        assert!(
            split_key_field_lines(src).is_empty(),
            "걸리면 안 된다: {src}"
        );
    }
}

#[test]
fn door_token_matches_paths_and_raw_identifiers_only_as_a_whole_word() {
    for src in [
        "new.take_keys_from(old);",
        "let f = Workspace::take_keys_from;",
        "use x::Workspace; Workspace::r#take_keys_from(a, b);",
    ] {
        assert_eq!(token_positions(&mask_non_code(src), DOOR).len(), 1, "{src}");
    }
    for src in [
        "fn take_keys_from_all() {}",
        "// take_keys_from(old)",
        "let s = \"take_keys_from\";",
    ] {
        assert!(
            token_positions(&mask_non_code(src), DOOR).is_empty(),
            "{src}"
        );
    }
}
