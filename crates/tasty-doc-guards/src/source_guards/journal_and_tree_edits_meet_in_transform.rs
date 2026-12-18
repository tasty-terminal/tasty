//! 저장 모양(journal 모델)을 바꾸는 코드와 화면 트리(`CoreState`)를 바꾸는 코드는 변환 모듈
//! (`crates/tasty-core/src/transform/`) 안에서만 한 함수에 만난다. 밖의 함수가 둘 다 하면 저장 모양과 화면 트리가 서로
//! 다른 규칙으로 바뀔 수 있다. 단위는 함수 본문이다(시험 밖, 변환 모듈 밖).
//!
//! - 저장 모양 표지: `evolve(`·`evolve_owned(`·`evolve_streams(` 호출, 서명의 `&mut JournalModel`·`&mut StructureModels`.
//! - 위임 표지: 변환 진입 `projection::apply(`·`bootstrap::initialize(` 호출.
//! - 직접 트리 쓰기 표지: (1) `impl CoreState`의 `&mut self` 메서드 호출(목록 [`TREE_MUT`], 잎 객체 칸 접근자는 뺌),
//!   (2)·(4) `CoreState` 칸 직접 쓰기(서명에 `CoreState`가 있는 함수와 `impl CoreState` 블록 안 메서드에서),
//!   (5) `CoreState` 통째 바꾸기(`core_state =`, `*core =`, `mem::replace`·`take`·`swap`의 core 대상).
//!
//! 규칙: 저장 모양 + 직접 트리 쓰기 함수는 0이다. 저장 모양 + 위임 함수는 [`DELEGATING`]에 고정한다.
//! 잡지 못하는 것: `JournalModel` 칸 대입만 하는 함수(서명이나 evolve 호출 없이), 다른 이름의 지역 변수로 받은
//! `CoreState` 칸 쓰기 가운데 서명에 `CoreState`가 없는 것, 매크로가 만든 호출.
//!
//! 같은 파일의 `journal_only_data_stays_in_the_journal_model`은 화면 쪽 노드 타입의 칸 이름이 허용 목록과 같고
//! journal 전용 자료(위치·레코드·저장 순서) 이름이 없는지 본다.

use crate::local_path::LocalPathExt as _;
use std::collections::BTreeSet;
use std::path::PathBuf;

use super::{block_after, fn_spans, mask_non_code, repo_root, rust_sources, word_positions};
use crate::cfg_predicate::cfg_gated_lines;
use crate::shipping_scope::test_only_files;

const TRANSFORM: &str = "crates/tasty-core/src/transform/";

const STORE_CALLS: &[&str] = &["evolve(", "evolve_owned(", "evolve_streams("];
const STORE_ARGS: &[&str] = &["&mutJournalModel", "&mutStructureModels"];
const DELEGATIONS: &[&str] = &["projection::apply(", "bootstrap::initialize("];

/// `impl CoreState`의 `&mut self` 메서드 가운데 트리를 바꾸는 것(정본).
const TREE_MUT: &[&str] = &[
    "workspace_at_mut",
    "workspace_in_mut",
    "push_local_workspace",
    "push_mirror_workspace",
    "insert_mirror_workspace",
    "insert_local_workspace",
    "remove_workspace_at",
    "apply_workspace_display_order",
    "reorder_local_workspaces",
    "replace_local_workspaces",
    "reconcile_local_display_order",
    "refresh_workspace_display_order",
    "invalidate_index",
    "local_workspaces_mut",
    "mirror_workspaces_mut",
    "mirror_workspace_mut",
    "remove_mirror_workspace",
    "replace_mirror_workspace",
    "set_surface_activation_generation",
];

/// 잎 객체 칸 접근자. 구조가 아닌 칸이라 직접 트리 쓰기로 세지 않는다(`tree/objects.rs`).
const LEAF_OBJECT: &[&str] = &[
    "node_mut",
    "leaf_at_mut",
    "leaf_object_mut",
    "take_leaf_object",
    "take_leaf_objects",
    "put_leaf_object",
    "hand_over_objects",
];

/// `CoreState`의 칸(접근자 없이 쓰면 직접 트리 쓰기).
const CORE_FIELDS: &[&str] = &[
    "categories",
    "committed_structure_revision",
    "local_workspaces",
    "mirror_workspaces",
    "workspace_display_order",
    "mirror_projection_tokens",
    "index",
];

const MUTATORS: &[&str] = &[
    "push(",
    "insert(",
    "retain(",
    "remove(",
    "clear(",
    "sort",
    "extend(",
    "truncate(",
    "drain(",
    "swap(",
    "iter_mut(",
    "get_mut(",
    "dedup",
    "pop(",
    "take(",
    "replace(",
    "set(",
];

/// 저장 모양 표지와 위임 표지를 함께 가진 함수(파일, 함수).
const DELEGATING: &[(&str, &str)] = &[("src/app/journal/publication.rs", "publish_session")];

#[derive(Debug, Default)]
struct Marks {
    store: bool,
    delegates: bool,
    writes: Vec<String>,
}

struct Function {
    rel: String,
    name: String,
    marks: Marks,
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn has_call(code: &str, call: &str) -> bool {
    code.match_indices(call).any(|(at, _)| {
        code[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    })
}

fn field_writes(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for field in CORE_FIELDS {
        let dot = format!(".{field}");
        for (at, _) in code.match_indices(&dot) {
            let rest = &code[at + dot.len()..];
            // 더 긴 이름이거나 같은 이름의 메서드 호출(`.categories()`)은 칸이 아니다.
            if rest
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '(')
            {
                continue;
            }
            let assigned = rest.starts_with('=') && !rest.starts_with("==");
            let mutated = rest
                .strip_prefix('.')
                .is_some_and(|after| MUTATORS.iter().any(|m| after.starts_with(m)));
            let borrowed = code[..at]
                .rfind("&mut")
                .is_some_and(|start| !code[start + 4..at].contains([',', ';', '(', ')', '{']));
            if assigned || mutated || borrowed {
                out.push(format!("칸 {field}"));
            }
        }
    }
    out
}

fn replacements(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in code.match_indices("core_state=") {
        if !code[at + "core_state=".len()..].starts_with('=') {
            out.push("core_state 바꾸기".into());
        }
    }
    for (at, _) in code.match_indices("core=") {
        let before = &code[..at];
        if before.ends_with('*') && !code[at + 5..].starts_with('=') {
            out.push("*core 바꾸기".into());
        }
    }
    for call in ["mem::replace(", "mem::take(", "mem::swap("] {
        for (at, _) in code.match_indices(call) {
            let args = &code[at + call.len()..];
            let end = args.find(';').unwrap_or(args.len());
            if args[..end].contains("core") {
                out.push(format!("{call} core"));
            }
        }
    }
    out
}

/// `impl CoreState` 블록(경로 접두 무관)의 범위.
fn core_impls(masked: &str) -> Vec<(usize, usize)> {
    word_positions(masked, "impl")
        .into_iter()
        .filter_map(|at| {
            let head: String = masked[at..]
                .chars()
                .take_while(|c| *c != '{')
                .filter(|c| !c.is_whitespace())
                .collect();
            let ty = head.strip_prefix("impl")?;
            let ty = ty.strip_prefix("<'_>").unwrap_or(ty);
            (ty == "CoreState" || ty.ends_with("::CoreState"))
                .then(|| block_after(masked, at + 4))
                .flatten()
        })
        .collect()
}

fn functions_in(rel: &str, src: &str) -> Vec<Function> {
    let masked = mask_non_code(src);
    let lines: Vec<&str> = masked.lines().collect();
    let gated = cfg_gated_lines(&lines, "test");
    let impls = core_impls(&masked);
    let line_of = |pos: usize| masked[..pos].bytes().filter(|b| *b == b'\n').count();
    fn_spans(&masked)
        .into_iter()
        .filter(|(_, _, _, kw)| !gated.get(line_of(*kw)).copied().unwrap_or(false))
        .map(|(name, open, close, kw)| {
            let signature = squash(&masked[kw..open]);
            let body = squash(&masked[open..close]);
            let in_core_impl = impls.iter().any(|(lo, hi)| *lo < kw && kw < *hi);
            let mut marks = Marks {
                store: STORE_CALLS.iter().any(|call| has_call(&body, call))
                    || STORE_ARGS.iter().any(|arg| signature.contains(arg)),
                delegates: DELEGATIONS.iter().any(|call| body.contains(call)),
                writes: Vec::new(),
            };
            for method in TREE_MUT {
                if body.contains(&format!(".{method}(")) {
                    marks.writes.push(format!("메서드 {method}"));
                }
            }
            if in_core_impl || signature.contains("CoreState") {
                marks.writes.extend(field_writes(&body));
            }
            marks.writes.extend(replacements(&body));
            Function {
                rel: rel.to_string(),
                name,
                marks,
            }
        })
        .collect()
}

fn product_sources() -> Vec<(String, String)> {
    let sources = rust_sources();
    let test_only: BTreeSet<PathBuf> = test_only_files(&repo_root(), &sources);
    sources
        .into_iter()
        .filter(|(rel, _)| !test_only.contains(rel))
        .map(|(rel, src)| (rel.to_string_lossy().replace('\\', "/"), src))
        .filter(|(rel, _)| !super::is_guard_source(rel))
        .collect()
}

#[test]
fn journal_and_tree_edits_meet_in_transform() {
    let functions: Vec<Function> = product_sources()
        .iter()
        .filter(|(rel, _)| !rel.starts_with(TRANSFORM))
        .flat_map(|(rel, src)| functions_in(rel, src))
        .collect();
    let both: Vec<String> = functions
        .iter()
        .filter(|f| f.marks.store && !f.marks.writes.is_empty())
        .map(|f| format!("{} `{}`: {:?}", f.rel, f.name, f.marks.writes))
        .collect();
    assert!(
        both.is_empty(),
        "변환 모듈 밖의 함수가 저장 모양과 화면 트리를 함께 바꾼다. 트리 쪽은 `projection::apply`나 bootstrap에 맡긴다:\n{}",
        both.join("\n")
    );
    let delegating: Vec<(&str, &str)> = functions
        .iter()
        .filter(|f| f.marks.store && f.marks.delegates)
        .map(|f| (f.rel.as_str(), f.name.as_str()))
        .collect();
    assert_eq!(
        delegating, DELEGATING,
        "저장 모양을 바꾸고 변환에 위임하는 함수 목록이 바뀌었다"
    );
    // 대조: 세 표지가 각각 0이 아니다(0건 판정이 빈 수집이 아님을 보인다).
    let store = functions.iter().filter(|f| f.marks.store).count();
    let delegates = functions.iter().filter(|f| f.marks.delegates).count();
    let writes = functions
        .iter()
        .filter(|f| !f.marks.writes.is_empty())
        .count();
    assert!(
        store > 0 && delegates > 0 && writes > 0,
        "표지 수 store={store} delegates={delegates} writes={writes}"
    );
}

/// `TREE_MUT`와 `LEAF_OBJECT`가 `impl CoreState`의 `&mut self` 메서드 전체와 같다. 새 메서드는 어느 쪽인지 정해야 한다.
#[test]
fn the_tree_write_list_covers_every_mutable_core_method() {
    let mut found = BTreeSet::new();
    for (_, src) in product_sources() {
        let masked = mask_non_code(&src);
        let impls = core_impls(&masked);
        for (name, open, _, kw) in fn_spans(&masked) {
            if impls.iter().any(|(lo, hi)| *lo < kw && kw < *hi)
                && squash(&masked[kw..open]).contains("(&mutself")
            {
                found.insert(name);
            }
        }
    }
    let listed: BTreeSet<String> = TREE_MUT
        .iter()
        .chain(LEAF_OBJECT)
        .map(|name| (*name).to_string())
        .collect();
    assert_eq!(found, listed);
}

/// The node_mut exemption is for runtime payload access. Its returned handle must not
/// carry a mutable layout, descriptor, or replaceable leaf slot.
#[test]
fn the_checked_node_handle_can_only_borrow_the_leaf_payload() {
    let src =
        std::fs::read_to_string(repo_root().join_local("crates/tasty-core/src/tree/address.rs"))
            .unwrap();
    let masked = mask_non_code(&src);
    let at = masked.find("pub struct NodeMut<").unwrap();
    let (open, close) = block_after(&masked, at).unwrap();
    assert_eq!(
        squash(&masked[open + 1..close]),
        "id:TreeNodeId,domain:Option<u32>,object:Option<&'amut(dynSurface+'static)>,"
    );
    let (_, open, _, start) = fn_spans(&masked)
        .into_iter()
        .find(|(name, ..)| name == "node_mut")
        .unwrap();
    assert!(squash(&masked[start..open]).ends_with("->Option<NodeMut<'_>>"));
}

/// 합성 입력: 저장 모양 + 직접 트리 쓰기, 저장 모양 + 위임, 시험 항목을 가른다.
#[test]
fn the_function_marks_split_store_delegation_and_tree_writes() {
    let src = "fn bad(model: &mut JournalModel, core: &mut CoreState) {\n    core.categories.push(c);\n}\n\
               fn delegated(model: &mut JournalModel, core: &mut CoreState) {\n    crate::evolve(model, b);\n    projection::apply(core, model, b, r);\n}\n\
               fn replaced(session: &mut S) {\n    tasty_core::evolve(m, b);\n    session.core_state = CoreState::new_base();\n}\n\
               fn reads(core: &CoreState) -> bool {\n    core.categories == x\n}\n\
               #[cfg(test)]\nmod tests {\n    fn t(model: &mut JournalModel, core: &mut CoreState) { core.push_mirror_workspace(w); }\n}\n";
    let marks: Vec<(String, bool, bool, usize)> = functions_in("src/x.rs", src)
        .into_iter()
        .map(|f| {
            (
                f.name,
                f.marks.store,
                f.marks.delegates,
                f.marks.writes.len(),
            )
        })
        .collect();
    assert_eq!(
        marks,
        [
            ("bad".to_string(), true, false, 1),
            ("delegated".to_string(), true, true, 0),
            ("replaced".to_string(), true, false, 1),
            ("reads".to_string(), false, false, 0),
        ]
    );
}

/// 구조체(또는 enum 변형) 본문의 칸 이름과 타입.
fn fields(rel: &str, header: &str) -> Vec<(String, String)> {
    let src = std::fs::read_to_string(repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"));
    let masked = mask_non_code(&src);
    let at = masked
        .find(header)
        .unwrap_or_else(|| panic!("{rel}: `{header}` 가 없다"));
    let (open, close) = block_after(&masked, at + header.len() - 1)
        .unwrap_or_else(|| panic!("{rel}: `{header}` 본문이 없다"));
    let body = &masked[open + 1..close];
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (i, c) in body.char_indices().chain([(body.len(), ',')]) {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                let item = body[start..i].trim();
                start = i + 1;
                let item = item
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("#["))
                    .collect::<Vec<_>>()
                    .join(" ");
                let item = item.trim();
                // 가시성 경로(`pub(in crate::tree)`)의 `::`가 아닌 첫 `:`가 이름과 타입을 가른다.
                let bytes = item.as_bytes();
                let colon = (0..bytes.len()).find(|&i| {
                    bytes[i] == b':'
                        && bytes.get(i + 1) != Some(&b':')
                        && (i == 0 || bytes[i - 1] != b':')
                });
                if let Some(colon) = colon {
                    let name = item[..colon].split_whitespace().last().unwrap_or("");
                    out.push((name.to_string(), squash(&item[colon + 1..])));
                }
            }
            _ => {}
        }
    }
    out
}

/// journal 전용 자료의 타입·칸 이름. 화면 쪽 칸 이름이나 타입에 나오면 실패한다.
const JOURNAL_ONLY: &[&str] = &[
    "Applied",
    "BatchId",
    "activation_high_water",
    "RemoteRow",
    "engine_incarnation",
    "engine_retired",
    "operations",
    "undo_records",
    "OperationId",
    "UndoRecord",
];

/// 화면 쪽 노드 타입과 그 칸 이름(허용 목록). 파생값 셋(`committed_structure_revision`·`activation_generation`·
/// `remote_row`), 원격 행 표시 투영 칸 넷(`Workspace`의 `name`·`subtitle`·`description`·`category`), 선택 칸 다섯, 노드 키 칸 넷이 들어 있다.
const TREE_FIELDS: &[(&str, &str, &[&str])] = &[
    (
        "crates/tasty-core/src/tree/state.rs",
        "pub struct CoreState {",
        &[
            "committed_structure_revision",
            "local_workspaces",
            "mirror_workspaces",
            "workspace_display_order",
            "mirror_projection_tokens",
            "categories",
            "index",
            "workspace_selection",
        ],
    ),
    (
        "crates/tasty-model/src/layout/workspace.rs",
        "pub struct Workspace {",
        &[
            "id",
            "name",
            "subtitle",
            "description",
            "pane_layout_opt",
            "mirror",
            "remote_row",
            "category",
            "pane_selection",
            "key",
        ],
    ),
    (
        "crates/tasty-model/src/layout/pane.rs",
        "pub struct Pane {",
        &["id", "tabs", "tab_selection", "key"],
    ),
    (
        "crates/tasty-model/src/layout/tab.rs",
        "pub struct Tab {",
        &[
            "id",
            "name",
            "explicit_name",
            "layout_opt",
            "surface_selection",
            "key",
        ],
    ),
    (
        "crates/tasty-model/src/layout/surface_layout.rs",
        "Split {",
        &["direction", "ratio", "first", "second", "node_id"],
    ),
    (
        "crates/tasty-model/src/layout/split_node_id.rs",
        "pub struct SplitNode {",
        &["id", "hint"],
    ),
    (
        "crates/tasty-model/src/layout/surface_leaf.rs",
        "pub struct SurfaceLeaf {",
        &["descriptor", "object", "key"],
    ),
    (
        "crates/tasty-model/src/layout/surface_descriptor.rs",
        "pub struct SurfaceDescriptor {",
        &["id", "kind", "activation_generation"],
    ),
    (
        "crates/tasty-type-attach/src/lib.rs",
        "pub struct TargetKey {",
        &["profile", "remote_workspace"],
    ),
];

#[test]
fn journal_only_data_stays_in_the_journal_model() {
    let mut forbidden = Vec::new();
    for (rel, header, expected) in TREE_FIELDS {
        let fields = fields(rel, header);
        let names: Vec<&str> = fields.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, *expected, "{rel} `{header}` 칸이 허용 목록과 다르다");
        for (name, ty) in &fields {
            for word in JOURNAL_ONLY {
                if name == word || ty.contains(word) {
                    forbidden.push(format!("{rel} {name}: {ty}"));
                }
            }
            if ["after", "rank"].contains(&name.as_str()) {
                forbidden.push(format!("{rel} {name}"));
            }
        }
    }
    assert!(
        forbidden.is_empty(),
        "journal 전용 자료가 화면 쪽 노드에 있다:\n{}",
        forbidden.join("\n")
    );
}
