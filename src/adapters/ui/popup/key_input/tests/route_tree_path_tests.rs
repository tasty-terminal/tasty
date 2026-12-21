//! `path_of_*`가 트리 경로(`path_to_root`)를 읽게 바뀐 뒤에도, 바뀌기 전 본문(finders 조합) 사본과 같은
//! 경로를 내는지 본다. 장면: 좌우 두 pane, 범위 대상이 엔진에 없는 경우, mirror와 화면 순서 변경, 저장 원격 행
//! 둘, 겹치는 탭 id를 가진 mirror, 생성 대기 초안(새 탭·surface 분할·pane 분할).

use std::sync::Arc;

use super::{PANE_L, PANE_R, scene};
use crate::adapters::ui::popup::PopupScope;
use crate::adapters::ui::popup::key_input::route::{
    ScopePath, path_of_command_target, path_of_focus, path_of_focus_node, path_of_scope,
};
use crate::core::CoreState;
use crate::ipc::stream::{SplitAxis, StructuralOp};
use crate::state::MainViewState;

// ---- 참조: 바뀌기 전 본문 사본 ----

fn ref_focus(state: &MainViewState, core: &CoreState) -> ScopePath {
    if core.workspaces().is_empty() {
        return ScopePath::WINDOW;
    }
    let Some(surface) = state.focused_surface_id(core) else {
        return ScopePath {
            workspace: Some(state.active_workspace(core).id),
            ..ScopePath::WINDOW
        };
    };
    let workspace = core
        .find_workspace_index_for_surface(surface)
        .and_then(|(index, _)| core.workspace_at(index))
        .map(|ws| ws.id);
    ScopePath {
        workspace,
        pane: core.find_pane_for_surface(surface),
        tab: core.find_tab_for_surface(surface),
        surface: Some(surface),
    }
}

fn ref_command_target(state: &MainViewState, core: &CoreState) -> ScopePath {
    #[cfg(feature = "gui")]
    {
        if core.workspaces().is_empty() {
            return ScopePath::WINDOW;
        }
        let target = state.command_target(core);
        ScopePath {
            workspace: target.workspace,
            pane: target.pane,
            tab: target.tab,
            surface: target.surface_id(),
        }
    }
    #[cfg(not(feature = "gui"))]
    ref_focus(state, core)
}

fn ref_scope(core: &CoreState, scope: &PopupScope) -> ScopePath {
    let ws_of_pane = |pane: u32| {
        core.find_workspace_index_for_pane(pane)
            .and_then(|i| core.workspace_at(i))
            .map(|ws| ws.id)
    };
    match *scope {
        PopupScope::Window => ScopePath::WINDOW,
        PopupScope::Workspace(id) => ScopePath {
            workspace: Some(id),
            ..ScopePath::WINDOW
        },
        PopupScope::Pane(pane) => ScopePath {
            workspace: ws_of_pane(pane),
            pane: Some(pane),
            ..ScopePath::WINDOW
        },
        PopupScope::Tab(tab) => {
            let pane = core.find_pane_for_tab(tab);
            ScopePath {
                workspace: pane.and_then(ws_of_pane),
                pane,
                tab: Some(tab),
                surface: None,
            }
        }
        PopupScope::Surface(surface) => {
            let pane = core.find_pane_for_surface(surface);
            ScopePath {
                workspace: pane.and_then(ws_of_pane),
                pane,
                tab: core.find_tab_for_surface(surface),
                surface: Some(surface),
            }
        }
    }
}

/// 엔진의 모든 범위 노드와 엔진에 없는 id.
fn scopes(core: &CoreState) -> Vec<PopupScope> {
    const ABSENT: u32 = 987_654;
    let mut scopes = vec![
        PopupScope::Window,
        PopupScope::Workspace(ABSENT),
        PopupScope::Pane(ABSENT),
        PopupScope::Tab(ABSENT),
        PopupScope::Surface(ABSENT),
    ];
    for workspace in core
        .local_workspaces()
        .iter()
        .chain(core.mirror_workspaces())
    {
        scopes.push(PopupScope::Workspace(workspace.id));
        for pane_id in workspace.pane_layout().all_pane_ids() {
            scopes.push(PopupScope::Pane(pane_id));
            if let Some(pane) = workspace.pane_layout().find_pane(pane_id) {
                for tab in &pane.tabs {
                    scopes.push(PopupScope::Tab(tab.id));
                    if tab.layout_opt.is_some() {
                        scopes.extend(tab.all_surface_ids().into_iter().map(PopupScope::Surface));
                    }
                }
            }
        }
    }
    scopes
}

fn assert_paths_match(state: &MainViewState, core: &CoreState, context: &str) {
    assert_eq!(
        path_of_focus(state, core),
        ref_focus(state, core),
        "{context}: path_of_focus"
    );
    assert_eq!(
        path_of_command_target(state, core),
        ref_command_target(state, core),
        "{context}: path_of_command_target"
    );
    assert_eq!(
        path_of_focus_node(state, core),
        state
            .key_owner_scope()
            .map_or_else(|| ref_focus(state, core), |scope| ref_scope(core, &scope)),
        "{context}: path_of_focus_node"
    );
    for scope in scopes(core) {
        assert_eq!(
            path_of_scope(core, &scope),
            ref_scope(core, &scope),
            "{context}: path_of_scope({scope:?})"
        );
    }
}

fn mirror(id: u32, layout: crate::model::PaneNode) -> crate::model::Workspace {
    let mut workspace =
        crate::model::Workspace::from_restored(id, format!("m{id}"), String::new(), layout);
    workspace.mirror = true;
    workspace
}

#[test]
fn path_of_functions_match_reference_paths() {
    // 좌우 두 pane, 포커스를 바꿔 가며.
    for pane in [PANE_L, PANE_R] {
        let (state, session) = scene(pane);
        assert_paths_match(&state, &session.core_state, "two panes");
    }

    // mirror를 더하고 화면 순서를 바꾼 뒤.
    let (state, mut session) = scene(PANE_R);
    session.core_state.push_mirror_workspace(mirror(
        40,
        crate::model::PaneNode::Leaf(crate::model::Pane::new_with_terminal_marker(41, 42, 43)),
    ));
    assert_paths_match(&state, &session.core_state, "mirror appended");
    assert!(
        session
            .core_state
            .apply_workspace_display_order(vec![40, super::WORKSPACE])
    );
    assert_paths_match(&state, &session.core_state, "display order changed");

    // 저장 원격 행 둘: 행마다 자리표시 pane id 0.
    let (state, mut session) = scene(PANE_L);
    for (at, id) in [50, 51].into_iter().enumerate() {
        session.core_state.insert_mirror_workspace(
            at,
            crate::model::Workspace::new_remote_row(
                id,
                format!("row{id}"),
                crate::model::RemoteBinding {
                    profile: "p".into(),
                    remote_workspace: id,
                },
            ),
        );
    }
    assert_paths_match(&state, &session.core_state, "two remote rows");

    // 서로 다른 pane의 탭이 같은 id T이고 surface S는 두 번째 pane에만 있다.
    let (state, mut session) = scene(PANE_L);
    let first = crate::model::Pane::new_with_terminal_marker(61, 60, 6001);
    let second = crate::model::Pane::new_with_terminal_marker(62, 60, 6000);
    session.core_state.push_mirror_workspace(mirror(
        63,
        crate::model::PaneNode::split(
            crate::model::SplitDirection::Vertical,
            0.5,
            crate::model::PaneNode::Leaf(first),
            crate::model::PaneNode::Leaf(second),
        ),
    ));
    assert_paths_match(&state, &session.core_state, "same tab id in two panes");
    assert_eq!(
        path_of_scope(&session.core_state, &PopupScope::Surface(6000)),
        ScopePath {
            workspace: Some(63),
            pane: Some(62),
            tab: Some(60),
            surface: Some(6000),
        }
    );
}

/// 생성 대기 초안이 선택된 상태에서 명령 대상 경로가 초안 좌표 그대로다.
#[test]
fn draft_command_targets_keep_their_recorded_coordinates() {
    let ops: [fn(u32) -> StructuralOp; 3] = [
        |anchor| StructuralOp::NewTab {
            anchor_surface_id: anchor,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        },
        |anchor| StructuralOp::SplitSurface {
            placement: Default::default(),
            surface_id: anchor,
            direction: SplitAxis::Vertical,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        },
        |anchor| StructuralOp::SplitPane {
            placement: Default::default(),
            anchor_surface_id: anchor,
            direction: SplitAxis::Horizontal,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        },
    ];
    for op in ops {
        let (mut state, mut session) = crate::state::tests::test_mirror_state();
        let engine = session.borrow_mut();
        let core = &engine.read();
        assert_paths_match(&state, core, "mirror before the draft");
        let anchor = state.focused_surface_id(core).unwrap();
        let (sender, _queue) = tasty_remote::connection::channel();
        let view = Arc::new(());
        state
            .attach_pending
            .begin(
                core,
                &state.navigation,
                &op(anchor),
                sender.epoch(),
                Arc::downgrade(&view),
                std::time::Instant::now(),
            )
            .unwrap();
        assert_paths_match(&state, core, "draft selected");
    }
}

/// 같은 pane id를 local과 mirror가 함께 가진 장면과 그 mirror를 지운 뒤 장면에서 `path_of_*`가 낸 값.
/// 노드 id가 노드 키로 바뀌어도 키 → 도메인 id 읽기로 만든 경로는 같아야 한다.
fn shared_pane_id_paths() -> Vec<String> {
    let mut lines = Vec::new();
    for focus in [PANE_L, PANE_R] {
        let (state, mut session) = scene(focus);
        session.core_state.push_mirror_workspace(mirror(
            70,
            crate::model::PaneNode::Leaf(crate::model::Pane::new_with_terminal_marker(
                PANE_L, 71, 72,
            )),
        ));
        for stage in ["with mirror", "mirror removed"] {
            if stage == "mirror removed" {
                session
                    .core_state
                    .remove_mirror_workspace(70)
                    .expect("mirror 70");
            }
            let core = &session.core_state;
            lines.push(format!(
                "{focus} {stage} focus {:?}",
                path_of_focus(&state, core)
            ));
            lines.push(format!(
                "{focus} {stage} command {:?}",
                path_of_command_target(&state, core)
            ));
            for scope in scopes(core) {
                lines.push(format!(
                    "{focus} {stage} {scope:?} {:?}",
                    path_of_scope(core, &scope)
                ));
            }
        }
    }
    lines
}

/// 기점 `89714077d0`(노드 id가 도메인 id와 출현 순번이던 때)에서 [`shared_pane_id_paths`]가 낸 값.
const SHARED_PANE_ID_PATHS_AT_BASE: &[&str] = &[
    "10 with mirror focus ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 with mirror command ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 with mirror Window ScopePath { workspace: None, pane: None, tab: None, surface: None }",
    "10 with mirror Workspace(987654) ScopePath { workspace: Some(987654), pane: None, tab: None, surface: None }",
    "10 with mirror Pane(987654) ScopePath { workspace: None, pane: Some(987654), tab: None, surface: None }",
    "10 with mirror Tab(987654) ScopePath { workspace: None, pane: None, tab: Some(987654), surface: None }",
    "10 with mirror Surface(987654) ScopePath { workspace: None, pane: None, tab: None, surface: Some(987654) }",
    "10 with mirror Workspace(1) ScopePath { workspace: Some(1), pane: None, tab: None, surface: None }",
    "10 with mirror Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "10 with mirror Tab(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: None }",
    "10 with mirror Surface(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 with mirror Pane(20) ScopePath { workspace: Some(1), pane: Some(20), tab: None, surface: None }",
    "10 with mirror Tab(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: None }",
    "10 with mirror Surface(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "10 with mirror Workspace(70) ScopePath { workspace: Some(70), pane: None, tab: None, surface: None }",
    "10 with mirror Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "10 with mirror Tab(71) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(71), surface: None }",
    "10 with mirror Surface(72) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(71), surface: Some(72) }",
    "10 mirror removed focus ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 mirror removed command ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 mirror removed Window ScopePath { workspace: None, pane: None, tab: None, surface: None }",
    "10 mirror removed Workspace(987654) ScopePath { workspace: Some(987654), pane: None, tab: None, surface: None }",
    "10 mirror removed Pane(987654) ScopePath { workspace: None, pane: Some(987654), tab: None, surface: None }",
    "10 mirror removed Tab(987654) ScopePath { workspace: None, pane: None, tab: Some(987654), surface: None }",
    "10 mirror removed Surface(987654) ScopePath { workspace: None, pane: None, tab: None, surface: Some(987654) }",
    "10 mirror removed Workspace(1) ScopePath { workspace: Some(1), pane: None, tab: None, surface: None }",
    "10 mirror removed Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "10 mirror removed Tab(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: None }",
    "10 mirror removed Surface(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "10 mirror removed Pane(20) ScopePath { workspace: Some(1), pane: Some(20), tab: None, surface: None }",
    "10 mirror removed Tab(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: None }",
    "10 mirror removed Surface(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 with mirror focus ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 with mirror command ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 with mirror Window ScopePath { workspace: None, pane: None, tab: None, surface: None }",
    "20 with mirror Workspace(987654) ScopePath { workspace: Some(987654), pane: None, tab: None, surface: None }",
    "20 with mirror Pane(987654) ScopePath { workspace: None, pane: Some(987654), tab: None, surface: None }",
    "20 with mirror Tab(987654) ScopePath { workspace: None, pane: None, tab: Some(987654), surface: None }",
    "20 with mirror Surface(987654) ScopePath { workspace: None, pane: None, tab: None, surface: Some(987654) }",
    "20 with mirror Workspace(1) ScopePath { workspace: Some(1), pane: None, tab: None, surface: None }",
    "20 with mirror Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "20 with mirror Tab(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: None }",
    "20 with mirror Surface(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "20 with mirror Pane(20) ScopePath { workspace: Some(1), pane: Some(20), tab: None, surface: None }",
    "20 with mirror Tab(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: None }",
    "20 with mirror Surface(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 with mirror Workspace(70) ScopePath { workspace: Some(70), pane: None, tab: None, surface: None }",
    "20 with mirror Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "20 with mirror Tab(71) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(71), surface: None }",
    "20 with mirror Surface(72) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(71), surface: Some(72) }",
    "20 mirror removed focus ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 mirror removed command ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
    "20 mirror removed Window ScopePath { workspace: None, pane: None, tab: None, surface: None }",
    "20 mirror removed Workspace(987654) ScopePath { workspace: Some(987654), pane: None, tab: None, surface: None }",
    "20 mirror removed Pane(987654) ScopePath { workspace: None, pane: Some(987654), tab: None, surface: None }",
    "20 mirror removed Tab(987654) ScopePath { workspace: None, pane: None, tab: Some(987654), surface: None }",
    "20 mirror removed Surface(987654) ScopePath { workspace: None, pane: None, tab: None, surface: Some(987654) }",
    "20 mirror removed Workspace(1) ScopePath { workspace: Some(1), pane: None, tab: None, surface: None }",
    "20 mirror removed Pane(10) ScopePath { workspace: Some(1), pane: Some(10), tab: None, surface: None }",
    "20 mirror removed Tab(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: None }",
    "20 mirror removed Surface(101) ScopePath { workspace: Some(1), pane: Some(10), tab: Some(101), surface: Some(101) }",
    "20 mirror removed Pane(20) ScopePath { workspace: Some(1), pane: Some(20), tab: None, surface: None }",
    "20 mirror removed Tab(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: None }",
    "20 mirror removed Surface(201) ScopePath { workspace: Some(1), pane: Some(20), tab: Some(201), surface: Some(201) }",
];

#[test]
fn shared_pane_id_paths_match_the_values_at_the_base() {
    assert_eq!(shared_pane_id_paths(), SHARED_PANE_ID_PATHS_AT_BASE);
}
