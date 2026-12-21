//! id에서 부모·경로를 찾는 함수가 workspace 전체를 돌지 않고 트리 색인(`tasty-core` `tree::index`)으로 답하는지
//! 확인한다. 대상은 `tree/finders.rs` 전체(목록 함수 `workspaces_in_category`·`category_index` 제외), activation
//! 쓰기 대상 선택(`set_surface_activation_generation`·`surface_descriptor_target`), 팝업 범위 경로
//! (`route.rs`의 `path_of_*` 넷), 본체 `src/core/state/finders.rs` 전체다. 화면 순번 조회 `workspace_at`은
//! 대상이 부를 수 있되 그 본문도 반복하지 않아야 한다.
//!
//! 잡지 못하는 것: 대상이 부르는 다른 함수 속의 반복(본문만 본다). 포커스·활성 workspace를 고르는 선택 해석
//! (`active_workspace_index`·`focused_surface_id`·`NavigationState::workspace_index` 등)은 id 목록을 돌지만
//! 부모 찾기가 아니라 대상 밖이다. 같은 id 노드 찾기와 선택 작업판 불러오기·저장의 트리 순회도 저장 노드 전부를
//! 도는 일이라, `tree` 모듈 안(`tree/selection.rs`의 `selection_nodes`)에서 돈다.

use super::{fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn read(rel: &str) -> String {
    strip_comments(
        &std::fs::read_to_string(repo_root().join_local(rel))
            .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
            .replace("\r\n", "\n"),
    )
}

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn body(src: &str, signature: &str, rel: &str) -> String {
    fn_body(src, signature).unwrap_or_else(|| panic!("{rel}: `{signature}` 정의가 없다"))
}

/// workspace 전체를 도는 꼴. `workspaces().is_empty()`(길이 합)는 반복이 아니다.
const SCANS: &[&str] = &[
    "workspaces_mut(",
    "local_workspaces(",
    "mirror_workspaces(",
    "all_pane_ids(",
    ".nth(",
];

fn scans_in(code: &str) -> Vec<String> {
    let code = squeeze(code).replace("workspaces().is_empty()", "");
    let mut found: Vec<String> = SCANS
        .iter()
        .filter(|scan| code.contains(*scan))
        .map(|scan| (*scan).to_string())
        .collect();
    if code.contains("workspaces()") {
        found.push("workspaces()".into());
    }
    found
}

fn assert_no_scan(code: &str, what: &str) {
    let found = scans_in(code);
    assert!(
        found.is_empty(),
        "{what} 에 workspace 전체를 도는 꼴이 있다: {found:?}. id의 소속·경로는 트리 색인으로 찾는다"
    );
}

#[test]
fn tree_finders_answer_from_the_index() {
    let rel = "crates/tasty-core/src/tree/finders.rs";
    let mut src = read(rel);
    for listing in ["pub fn workspaces_in_category(", "pub fn category_index("] {
        let listed = body(&src, listing, rel);
        src = src.replace(&listed, "");
    }
    assert!(
        src.contains("pub fn find_surface_by_id(") && src.contains("self.index()"),
        "{rel}: 대상 함수를 찾지 못했다"
    );
    assert_no_scan(&src, rel);
}

#[test]
fn activation_target_and_screen_position_use_the_index() {
    let rel = "crates/tasty-core/src/tree/workspaces.rs";
    let src = read(rel);
    for signature in [
        "pub(crate) fn set_surface_activation_generation(",
        "fn surface_descriptor_target(",
    ] {
        assert_no_scan(&body(&src, signature, rel), signature);
    }
    let at = squeeze(&body(&src, "pub fn workspace_at(", rel));
    for scan in ["workspaces()", ".iter()", "nth"] {
        assert!(
            !at.contains(scan),
            "`workspace_at` 이 `{scan}` 을 쓴다. 화면 순번은 색인의 저장 위치로 찾는다"
        );
    }
}

#[test]
fn popup_scope_paths_read_tree_paths() {
    let rel = "src/adapters/ui/popup/key_input/route.rs";
    let src = read(rel);
    for signature in [
        "pub(crate) fn path_of_focus(",
        "pub(crate) fn path_of_command_target(",
        "pub(crate) fn path_of_scope(",
        "pub(crate) fn path_of_focus_node(",
        "fn tree_path(",
    ] {
        assert_no_scan(&body(&src, signature, rel), signature);
    }
}

#[test]
fn app_finders_do_not_scan_workspaces() {
    let rel = "src/core/state/finders.rs";
    assert_no_scan(&read(rel), rel);
}

#[test]
fn a_planted_scan_is_caught() {
    assert_eq!(
        scans_in("for w in &self.workspaces() { }"),
        vec!["workspaces()".to_string()]
    );
    assert!(scans_in("if core.workspaces().is_empty() { }").is_empty());
}
