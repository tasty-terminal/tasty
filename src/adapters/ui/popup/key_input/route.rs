//! 입력 이벤트가 난 범위 경로(window → workspace → pane → tab → surface)를 계산한다.
//! 팝업이 이벤트에 반응할지는 그 팝업의 범위가 이 경로에 있는지로 정한다.
//! 포인터는 좌표가 든 가장 깊은 노드까지, 키보드는 포커스된 surface 와 그 조상을 경로로 쓴다.

use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::PopupScope;
use crate::core::CoreState;
use crate::model::{LogicalPx, LogicalRect};
use crate::state::MainViewState;

/// 이벤트가 속한 범위 노드들. 비어 있는 단계는 이벤트가 그 깊이까지 내려가지 않았다는 뜻이다.
/// 경로는 이 모듈의 계산 함수로만 만든다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScopePath {
    workspace: Option<u32>,
    pane: Option<u32>,
    tab: Option<u32>,
    surface: Option<u32>,
}

impl ScopePath {
    /// Window 만 담은 경로. 모듈 밖에서 계산 없이 경로를 만들지 못하게 `Default` 대신 비공개로 둔다.
    const WINDOW: Self = Self {
        workspace: None,
        pane: None,
        tab: None,
        surface: None,
    };

    /// `level` 의 범위 노드가 두 경로에서 같은 노드인지. `Window`·engine 은 늘 같다.
    pub(crate) fn same_at(
        &self,
        other: &ScopePath,
        level: crate::adapters::ui::input::key_level::KeyLevel,
    ) -> bool {
        use crate::adapters::ui::input::key_level::KeyLevel;
        let same = |a: Option<u32>, b: Option<u32>| a.is_some() && a == b;
        match level {
            KeyLevel::Engine | KeyLevel::Window => true,
            KeyLevel::Workspace => same(self.workspace, other.workspace),
            KeyLevel::Pane => same(self.pane, other.pane),
            KeyLevel::Tab => same(self.tab, other.tab),
            KeyLevel::Surface => same(self.surface, other.surface),
        }
    }

    /// `scope` 가 이 경로 위에 있는지. `Window` 는 모든 경로의 뿌리라 항상 참이다.
    pub(crate) fn contains(&self, scope: &PopupScope) -> bool {
        match scope {
            PopupScope::Window => true,
            PopupScope::Workspace(id) => self.workspace == Some(*id),
            PopupScope::Pane(id) => self.pane == Some(*id),
            PopupScope::Tab(id) => self.tab == Some(*id),
            PopupScope::Surface(id) => self.surface == Some(*id),
        }
    }
}

/// 좌표 `pos` 의 범위 경로. surface 안이면 surface 와 그 조상을, 같은 탭의 surface 사이 분할선처럼 탭
/// 콘텐츠 안이지만 surface 밖이면 tab 까지를, 탭 바처럼 pane 안이지만 탭 콘텐츠 밖이면 pane 과 workspace
/// 를, workspace 작업 영역 밖(사이드바·상단바·하단바·상태바)이면 window 만 담는다.
/// Workspace 는 작업 영역(`workspace_rect`) 안일 때만 담는다. 작업 영역이 없는 창은 담지 않는다.
/// 사각형 판정은 포인터의 surface 판정(`surface_id_at_position`)과 같은 반열림 규칙이라, 맞닿은 경계 점은
/// 오른쪽·아래 영역에 든다.
pub(crate) fn path_at(layout: &LayoutContext, pos: egui::Pos2) -> ScopePath {
    let (x, y) = (LogicalPx(pos.x), LogicalPx(pos.y));
    let hit = |r: &egui::Rect| logical(*r).contains(x, y);
    let workspace = layout
        .workspace_rect
        .is_some_and(|r| hit(&r))
        .then_some(layout.active_workspace_id);
    if let Some(&(surface, _)) = layout.surface_rects.iter().find(|(_, r)| hit(r)) {
        let owner = layout.surface_owners.iter().find(|o| o.surface == surface);
        return ScopePath {
            workspace,
            pane: owner.map(|o| o.pane),
            tab: owner.map(|o| o.tab),
            surface: Some(surface),
        };
    }
    if let Some(&(pane, _)) = layout.pane_rects.iter().find(|(_, r)| hit(r)) {
        return ScopePath {
            workspace,
            pane: Some(pane),
            tab: tab_content_at(layout, pane, x, y),
            ..ScopePath::WINDOW
        };
    }
    ScopePath {
        workspace,
        ..ScopePath::WINDOW
    }
}

/// `pane` 의 활성 탭 콘텐츠 영역(`tab_content_rects`, 탭 바 아래) 안이면 그 활성 탭. 콘텐츠 영역은 surface
/// 배치에 쓰는 사각형이라 surface 사이 분할선과 attach 대기 중인 새 탭·새 surface 자리도 덮는다.
fn tab_content_at(layout: &LayoutContext, pane: u32, x: LogicalPx, y: LogicalPx) -> Option<u32> {
    let (_, content) = layout
        .tab_content_rects
        .iter()
        .find(|(id, _)| *id == pane)?;
    if !logical(*content).contains(x, y) {
        return None;
    }
    layout
        .active_tab_ids
        .iter()
        .find(|(id, _)| *id == pane)
        .map(|(_, tab)| *tab)
}

/// egui 가 준 논리 사각형을 길이 타입 사각형으로 옮긴다.
fn logical(r: egui::Rect) -> LogicalRect {
    LogicalRect {
        x: LogicalPx(r.min.x),
        y: LogicalPx(r.min.y),
        width: LogicalPx(r.width()),
        height: LogicalPx(r.height()),
    }
}

/// 포커스된 surface 와 그 조상의 범위 경로. `EngineRead` 는 `CoreState` 로 역참조되므로 두 쪽에서 부를 수
/// 있다. 포커스된 surface 가 없으면 활성 workspace 까지만 담는다.
pub(crate) fn path_of_focus(state: &MainViewState, core: &CoreState) -> ScopePath {
    if core.workspaces().is_empty() {
        return ScopePath::WINDOW;
    }
    let Some(surface) = state.focused_surface_id(core) else {
        return ScopePath {
            workspace: Some(state.active_workspace(core).id),
            ..ScopePath::WINDOW
        };
    };
    let path = tree_path(core.node_of_surface(surface), core);
    ScopePath {
        surface: Some(surface),
        ..path
    }
}

/// 트리 노드 `node`의 `path_to_root`를 층별로 담는다. 노드가 트리에 없으면 빈 경로다.
pub(crate) fn tree_path(node: Option<tasty_core::TreeNodeId>, core: &CoreState) -> ScopePath {
    use tasty_core::NodeKind;
    let mut path = ScopePath::WINDOW;
    for step in node
        .and_then(|node| core.path_to_root(node))
        .unwrap_or_default()
    {
        let layer = match step.kind() {
            NodeKind::Workspace => &mut path.workspace,
            NodeKind::Pane => &mut path.pane,
            NodeKind::Tab => &mut path.tab,
            NodeKind::Surface => &mut path.surface,
            NodeKind::PaneSplit | NodeKind::SurfaceSplit => continue,
        };
        *layer = layer.or(core.domain_id_of(step));
    }
    path
}

/// 단축키가 실행되는 명령 대상(`command_target`)의 범위 경로. 생성 대기 초안이 선택돼 있으면 초안의
/// workspace·pane·탭이다.
pub(crate) fn path_of_command_target(state: &MainViewState, core: &CoreState) -> ScopePath {
    #[cfg(feature = "gui")]
    {
        if core.workspaces().is_empty() {
            return ScopePath::WINDOW;
        }
        let target = state.command_target(core);
        let copied = ScopePath {
            workspace: target.workspace,
            pane: target.pane,
            tab: target.tab,
            surface: target.surface_id(),
        };
        // 초안 칸은 트리 노드가 아니라 초안을 만들 때 적어 둔 View 좌표라 그대로 낸다.
        if target.draft.is_some() {
            return copied;
        }
        // 대상은 활성 workspace → 포커스 pane → 선택 탭 → 선택 surface 사슬이다. 가장 깊은 칸의 트리 경로가
        // 그 사슬과 같으면 경로를 쓰고, 도메인 id가 겹쳐 대표 노드가 다른 자리를 가리키면 사슬을 낸다.
        let deepest = match copied {
            ScopePath {
                surface: Some(id), ..
            } => core.node_of_surface(id),
            ScopePath { tab: Some(id), .. } => core.node_of_tab(id),
            ScopePath { pane: Some(id), .. } => core.node_of_pane(id),
            ScopePath {
                workspace: Some(id),
                ..
            } => core.node_of_workspace(id),
            _ => None,
        };
        let path = tree_path(deepest, core);
        if path == copied { path } else { copied }
    }
    #[cfg(not(feature = "gui"))]
    path_of_focus(state, core)
}

/// Resolves the layout owner even when the target tab or workspace is hidden.
pub(in super::super) fn layout_owner_key(
    window: tasty_model::NodeKey,
    core: &tasty_core::TreeIndex,
    scope: &PopupScope,
) -> Option<tasty_model::NodeKey> {
    let node = match *scope {
        PopupScope::Window => return Some(window),
        PopupScope::Workspace(id) => core.node_of_workspace(id),
        PopupScope::Pane(id) => core.node_of_pane(id),
        PopupScope::Tab(id) => core.node_of_tab(id),
        PopupScope::Surface(id) => core.node_of_surface(id),
    };
    node.map(|node| node.key())
}

/// `key`가 새 색인에서도 `scope`의 도메인 id를 가진 노드로 남아 있는지. 대표가 바뀌어도(화면 순서 변경 등)
/// 살아 있는 노드의 목록은 그 노드에 둔다.
pub(in super::super) fn layout_owner_holds(
    window: tasty_model::NodeKey,
    core: &tasty_core::TreeIndex,
    key: tasty_model::NodeKey,
    scope: &PopupScope,
) -> bool {
    use tasty_core::NodeKind;
    let (kind, id) = match *scope {
        PopupScope::Window => return key == window,
        PopupScope::Workspace(id) => (NodeKind::Workspace, id),
        PopupScope::Pane(id) => (NodeKind::Pane, id),
        PopupScope::Tab(id) => (NodeKind::Tab, id),
        PopupScope::Surface(id) => (NodeKind::Surface, id),
    };
    core.domain_of(kind, key) == Some(id)
}

/// 범위 노드 `scope`와 그 조상의 경로. 범위 대상이 엔진에 없으면 아는 단계까지만 담는다.
pub(crate) fn path_of_scope(core: &CoreState, scope: &PopupScope) -> ScopePath {
    // workspace 칸은 pane 칸 id의 대표 pane이 든 workspace다.
    let ws_of_pane = |pane: u32| tree_path(core.node_of_pane(pane), core).workspace;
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
            let pane = tree_path(core.node_of_tab(tab), core).pane;
            ScopePath {
                workspace: pane.and_then(ws_of_pane),
                pane,
                tab: Some(tab),
                surface: None,
            }
        }
        PopupScope::Surface(surface) => {
            let path = tree_path(core.node_of_surface(surface), core);
            ScopePath {
                workspace: path.pane.and_then(ws_of_pane),
                pane: path.pane,
                tab: path.tab,
                surface: Some(surface),
            }
        }
    }
}

/// 포커스 노드의 경로. 포커스된 팝업(키 주인, host·plugin)이 있으면 그 논리 범위의 경로이고, 없으면 엔진
/// 포커스 surface 의 경로다.
pub(crate) fn path_of_focus_node(state: &MainViewState, core: &CoreState) -> ScopePath {
    state.key_owner_scope().map_or_else(
        || path_of_focus(state, core),
        |scope| path_of_scope(core, &scope),
    )
}

/// 누름 하나의 버튼·좌표·누르기 직전 포커스 노드 경로. winit 이 누름을 처리하는 시점에 한 이벤트에서 함께
/// 남긴다. 그 처리(click-to-activate, 선택 시작)가 egui 프레임보다 먼저 포커스를 옮기므로 프레임 안에서 읽으면
/// 이미 옮겨진 값이다. 한 프레임에 누름이 여럿이면 첫 누름이다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PressSnapshot {
    pub(crate) pos: egui::Pos2,
    button: egui::PointerButton,
    pub(in super::super) occluder: Option<super::super::key_input::occlusion::Occluder>,
    focus_before: ScopePath,
}

impl PressSnapshot {
    /// 지금 상태에서 `pos`(logical px)를 `button`으로 누른 스냅샷.
    pub(crate) fn take(
        state: &MainViewState,
        core: &CoreState,
        pos: egui::Pos2,
        button: egui::PointerButton,
    ) -> Self {
        Self {
            pos,
            button,
            focus_before: path_of_focus_node(state, core),
            occluder: state.popup_pointer_target(pos),
        }
    }
}

/// 한 프레임의 누름 하나. 팝업이 누름에 반응할지는 이 값 하나로 정한다(host·plugin 공통).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RoutedPress {
    /// The painted region that was uppermost at press time can close before plugin input is read.
    pub(crate) occluder: Option<super::super::key_input::occlusion::Occluder>,
    /// 누른 좌표(logical px).
    pub(crate) pos: egui::Pos2,
    /// 누른 좌표의 범위 경로.
    pub(crate) path: ScopePath,
    /// 누르기 직전의 포커스 노드 경로. 그 경로가 팝업의 범위를 담지 않았으면 다른 범위에서 들어오는 첫
    /// 클릭이라 바깥 클릭이 아니다.
    pub(crate) focus_before: ScopePath,
    pub(crate) button: egui::PointerButton,
    /// 누름 스냅샷(`MainViewState::take_press_snapshot`)이 이 누름의 포커스 위치를 이미 정했는지. 별도 창은 사건 입구가
    /// 정했는지를 `PopupManager::window_press_decided` 로 읽는다.
    pub(crate) focus_decided: bool,
}

impl RoutedPress {
    /// 이번 프레임 egui 입력에 눌린 버튼(왼쪽·오른쪽·가운데)과 그 좌표.
    pub(crate) fn egui_press(ctx: &egui::Context) -> Option<(egui::Pos2, egui::PointerButton)> {
        ctx.input(|i| {
            let button = [
                egui::PointerButton::Primary,
                egui::PointerButton::Secondary,
                egui::PointerButton::Middle,
            ]
            .into_iter()
            .find(|b| i.pointer.button_pressed(*b))?;
            Some((i.pointer.interact_pos()?, button))
        })
    }

    /// 스냅샷 하나에서 만든 누름. 좌표·버튼·직전 포커스가 모두 그 스냅샷 것이다.
    pub(crate) fn from_snapshot(snapshot: PressSnapshot, layout: Option<&LayoutContext>) -> Self {
        Self {
            pos: snapshot.pos,
            path: layout.map_or(ScopePath::WINDOW, |l| path_at(l, snapshot.pos)),
            focus_before: snapshot.focus_before,
            button: snapshot.button,
            focus_decided: true,
            occluder: snapshot.occluder,
        }
    }

    /// 포커스 경로를 모르는 그리기(별도 창, 시험)의 누름. 누른 경로를 직전 포커스로 본다. 별도 창은
    /// Window 범위 팝업만 있어 결과가 같다.
    pub(crate) fn from_frame_at_press(
        ctx: &egui::Context,
        layout: Option<&LayoutContext>,
    ) -> Option<Self> {
        let (pos, button) = Self::egui_press(ctx)?;
        let path = layout.map_or(ScopePath::WINDOW, |l| path_at(l, pos));
        Some(Self {
            pos,
            path,
            focus_before: path,
            button,
            focus_decided: false,
            occluder: None,
        })
    }

    pub(crate) fn is_primary(&self) -> bool {
        self.button == egui::PointerButton::Primary
    }
}

#[cfg(test)]
#[path = "tests/route_tests.rs"]
mod tests;
