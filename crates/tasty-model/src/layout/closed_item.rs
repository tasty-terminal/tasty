use std::collections::VecDeque;
use std::path::PathBuf;

use crate::{PaneId, SplitDirection, SurfaceDescriptor, SurfaceId, TabId, WorkspaceId};

/// Explicit surface ID → snapshot JSON. `None`이면 영속화에서 제외(휘발성 surface).
/// 호출자가 `SurfaceKindRegistry`를 캡처해 넘긴다 — core는 registry 타입을 알지 않는다.
pub type SnapshotFn<'a> = &'a mut dyn FnMut(SurfaceId) -> Option<serde_json::Value>;

/// Maximum number of closed items to keep.
const MAX_CLOSED_ITEMS: usize = 10;

/// 닫힌 터미널의 스크롤백 값. 호스트가 디스크 저장과 같은 형식으로 인코딩한 바이트이며
/// model은 내용을 해석하지 않는다. 인코딩·해석과 형식 버전은 호스트가 맡는다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScrollbackBlob {
    /// 인코딩된 스크롤백.
    pub bytes: Vec<u8>,
    /// 담긴 줄 수. 0이면 스크롤백이 없는 것으로 본다.
    pub lines: usize,
}

/// 닫을 때 호스트가 터미널에서 읽어 넘기는 값. model은 터미널 객체를 보지 않는다.
pub struct TerminalCapture {
    pub cwd: Option<PathBuf>,
    pub scrollback: ScrollbackBlob,
}

/// `surface_id` → [`TerminalCapture`]. 살아 있는 터미널이 없으면 None이다.
pub type TerminalCaptureFn<'a> = dyn Fn(SurfaceId) -> Option<TerminalCapture> + 'a;

/// 닫힌 surface의 스크롤백. Empty는 스크롤백이 없음을 뜻한다.
pub enum ClosedScrollback {
    Empty,
    Inline(ScrollbackBlob),
}

/// Snapshot of a surface's content at close time.
pub struct ClosedSurface {
    pub id: SurfaceId,
    pub cwd: Option<PathBuf>,
    /// Command to re-launch the TUI app that was running (e.g. "claude -r <session-id>").
    pub restore_command: Option<String>,
    /// Scrollback buffer (see [`ClosedScrollback`]).
    pub scrollback: ClosedScrollback,
}

/// Snapshot of a closed panel (terminal, tab with split surfaces, etc).
pub enum ClosedPanel {
    Terminal(ClosedSurface),
    Tab {
        layout: ClosedSurfaceLayout,
        focused_surface: SurfaceId,
    },
    /// Non-terminal surface — captured via SurfaceKindRegistry snapshot. `kind`은
    /// surface kind 식별자(예: `"markdown"`, `"image"`), `snapshot`은 해당 kind의
    /// `restore` 콜백이 받을 JSON. core는 kind별 분기를 알지 않는다.
    Generic {
        kind: String,
        snapshot: serde_json::Value,
    },
}

/// Mirrors SurfaceLayout but with ClosedSurface instead of live Terminal.
pub enum ClosedSurfaceLayout {
    Single(ClosedSurface),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<ClosedSurfaceLayout>,
        second: Box<ClosedSurfaceLayout>,
    },
}

/// Snapshot of a closed tab.
pub struct ClosedTab {
    pub id: TabId,
    pub name: String,
    pub explicit_name: Option<String>,
    pub panel: ClosedPanel,
}

/// Snapshot of a closed pane tree (mirrors PaneNode).
pub enum ClosedPaneNode {
    Leaf(ClosedPane),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<ClosedPaneNode>,
        second: Box<ClosedPaneNode>,
    },
}

/// Snapshot of a closed pane.
pub struct ClosedPane {
    pub id: PaneId,
    pub tabs: Vec<ClosedTab>,
    pub active_tab: usize,
}

/// A recently closed item, ready for restoration.
pub enum ClosedItem {
    Surface {
        surface: ClosedSurface,
        /// The tab name this surface belonged to.
        tab_name: String,
    },
    Tab(ClosedTab),
    /// 닫힌 pane과 분할 위치. 복원은 저장한 sibling_pane_id 옆에 다시 삽입하며
    /// 그 pane이 없으면 호출자의 포커스 pane을 대신 사용한다.
    Pane {
        pane: ClosedPane,
        sibling_pane_id: PaneId,
        direction: SplitDirection,
        ratio: f32,
        was_first: bool,
    },
    Workspace {
        id: WorkspaceId,
        name: String,
        subtitle: String,
        pane_layout: ClosedPaneNode,
        focused_pane: PaneId,
    },
}

// ── Capture functions: live model → closed snapshot ──

impl ClosedSurface {
    /// 호스트가 캡처한 값으로 snapshot을 만든다. `capture`가 None이면 빈 snapshot이다.
    pub fn from_capture(id: SurfaceId, capture: Option<TerminalCapture>) -> Self {
        let Some(capture) = capture else {
            return Self {
                id,
                cwd: None,
                restore_command: None,
                scrollback: ClosedScrollback::Empty,
            };
        };
        let scrollback = if capture.scrollback.lines == 0 {
            ClosedScrollback::Empty
        } else {
            ClosedScrollback::Inline(capture.scrollback)
        };
        Self {
            id,
            cwd: capture.cwd,
            restore_command: None,
            scrollback,
        }
    }
}

impl ClosedSurfaceLayout {
    /// Capture from a live SurfaceLayout. `terminal_lookup` 은 surface_id → 호스트가 캡처한 값.
    pub fn from_layout(
        layout: &crate::SurfaceLayout,
        terminal_lookup: &TerminalCaptureFn<'_>,
    ) -> Self {
        match layout {
            crate::SurfaceLayout::Leaf(surface) => {
                if surface.kind() == "terminal" {
                    ClosedSurfaceLayout::Single(ClosedSurface::from_capture(
                        surface.id,
                        terminal_lookup(surface.id),
                    ))
                } else {
                    // Non-terminal surfaces: store minimal placeholder with the surface ID.
                    ClosedSurfaceLayout::Single(ClosedSurface {
                        id: surface.surface_id().unwrap_or(0),
                        cwd: None,
                        restore_command: None,
                        scrollback: ClosedScrollback::Empty,
                    })
                }
            }
            crate::SurfaceLayout::Split {
                direction,
                ratio,
                first,
                second,
                ..
            } => ClosedSurfaceLayout::Split {
                direction: *direction,
                ratio: *ratio,
                first: Box::new(Self::from_layout(first, terminal_lookup)),
                second: Box::new(Self::from_layout(second, terminal_lookup)),
            },
        }
    }
}

impl ClosedPanel {
    /// Capture from a live Tab. `terminal_lookup` 은 surface_id → 호스트가 캡처한 값.
    pub fn from_tab(
        tab: &super::tab::Tab,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Option<Self> {
        if tab.is_split() {
            return Some(ClosedPanel::Tab {
                layout: ClosedSurfaceLayout::from_layout(tab.layout(), terminal_lookup),
                focused_surface: presentation.surface_id(tab).unwrap_or(0),
            });
        }
        let surface = tab.surface(tab.first_surface_id()?)?;
        Self::from_surface(surface, snapshot, terminal_lookup)
    }

    /// Terminal은 직접 캡처하고 나머지는 호스트의 snapshot 콜백을 사용한다.
    /// 콜백이 None이면 복원 목록에서 제외한다.
    pub fn from_surface(
        surface: &SurfaceDescriptor,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
    ) -> Option<Self> {
        if surface.kind() == "terminal" {
            return Some(ClosedPanel::Terminal(ClosedSurface::from_capture(
                surface.id,
                terminal_lookup(surface.id),
            )));
        }
        let snap = snapshot(surface.id)?;
        Some(ClosedPanel::Generic {
            kind: surface.kind().to_string(),
            snapshot: snap,
        })
    }
}

impl ClosedTab {
    /// Capture from a live Tab. Returns `None` if the tab's surface is not
    /// restorable (plugin RemoteSurface 등).
    pub fn from_tab(
        tab: &super::tab::Tab,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Option<Self> {
        let panel = ClosedPanel::from_tab(tab, snapshot, terminal_lookup, presentation)?;
        Some(Self {
            id: tab.id,
            name: tab.name.clone(),
            explicit_name: tab.explicit_name.clone(),
            panel,
        })
    }
}

impl ClosedPane {
    /// Capture from a live Pane. Tabs that are not restorable are skipped.
    pub fn from_pane(
        pane: &crate::Pane,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Self {
        Self {
            id: pane.id,
            tabs: pane
                .tabs
                .iter()
                .filter_map(|t| ClosedTab::from_tab(t, snapshot, terminal_lookup, presentation))
                .collect(),
            active_tab: presentation.tab_index(pane),
        }
    }
}

impl ClosedPaneNode {
    /// Capture from a live PaneNode.
    pub fn from_pane_node(
        node: &crate::PaneNode,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Self {
        match node {
            crate::PaneNode::Leaf(pane) => ClosedPaneNode::Leaf(ClosedPane::from_pane(
                pane,
                snapshot,
                terminal_lookup,
                presentation,
            )),
            crate::PaneNode::Split {
                direction,
                ratio,
                first,
                second,
                ..
            } => ClosedPaneNode::Split {
                direction: *direction,
                ratio: *ratio,
                first: Box::new(Self::from_pane_node(
                    first,
                    snapshot,
                    terminal_lookup,
                    presentation,
                )),
                second: Box::new(Self::from_pane_node(
                    second,
                    snapshot,
                    terminal_lookup,
                    presentation,
                )),
            },
        }
    }
}

impl ClosedItem {
    /// Capture a snapshot of a closed pane, together with the split geometry
    /// (`sibling_pane_id`/`direction`/`ratio`/`was_first`) needed to splice it
    /// back into roughly the same tree position on restore. Callers compute
    /// that geometry via `PaneNode::locate_split_context` *before* removing
    /// the pane from the tree (the parent `Split` node disappears once
    /// `PaneNode::close_pane` runs).
    #[allow(clippy::too_many_arguments)] // reason: 1:1 mirror of locate_split_context's tuple
    pub fn from_pane(
        pane: &crate::Pane,
        sibling_pane_id: PaneId,
        direction: SplitDirection,
        ratio: f32,
        was_first: bool,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Self {
        ClosedItem::Pane {
            pane: ClosedPane::from_pane(pane, snapshot, terminal_lookup, presentation),
            sibling_pane_id,
            direction,
            ratio,
            was_first,
        }
    }

    /// Capture a workspace snapshot.
    pub fn from_workspace(
        ws: &crate::Workspace,
        snapshot: SnapshotFn<'_>,
        terminal_lookup: &TerminalCaptureFn<'_>,
        presentation: &(impl crate::StructurePresentation + ?Sized),
    ) -> Self {
        ClosedItem::Workspace {
            id: ws.id,
            name: ws.name.clone(),
            subtitle: ws.subtitle.clone(),
            pane_layout: ClosedPaneNode::from_pane_node(
                ws.pane_layout(),
                snapshot,
                terminal_lookup,
                presentation,
            ),
            focused_pane: presentation.pane_id(ws).unwrap_or(0),
        }
    }
}

/// Inject restore_command into all ClosedSurface nodes using a lookup function.
/// Called after capture to populate restore commands from surface metadata.
pub fn inject_restore_commands(
    item: &mut ClosedItem,
    lookup: &dyn Fn(SurfaceId) -> Option<String>,
) {
    match item {
        ClosedItem::Surface { surface, .. } => {
            surface.restore_command = lookup(surface.id);
        }
        ClosedItem::Tab(tab) => inject_into_panel(&mut tab.panel, lookup),
        ClosedItem::Pane { pane, .. } => {
            for tab in &mut pane.tabs {
                inject_into_panel(&mut tab.panel, lookup);
            }
        }
        ClosedItem::Workspace { pane_layout, .. } => {
            inject_into_pane_node(pane_layout, lookup);
        }
    }
}

fn inject_into_panel(panel: &mut ClosedPanel, lookup: &dyn Fn(SurfaceId) -> Option<String>) {
    match panel {
        ClosedPanel::Terminal(s) => {
            s.restore_command = lookup(s.id);
        }
        ClosedPanel::Tab { layout, .. } => inject_into_surface_layout(layout, lookup),
        _ => {}
    }
}

fn inject_into_surface_layout(
    layout: &mut ClosedSurfaceLayout,
    lookup: &dyn Fn(SurfaceId) -> Option<String>,
) {
    match layout {
        ClosedSurfaceLayout::Single(s) => {
            s.restore_command = lookup(s.id);
        }
        ClosedSurfaceLayout::Split { first, second, .. } => {
            inject_into_surface_layout(first, lookup);
            inject_into_surface_layout(second, lookup);
        }
    }
}

fn inject_into_pane_node(node: &mut ClosedPaneNode, lookup: &dyn Fn(SurfaceId) -> Option<String>) {
    match node {
        ClosedPaneNode::Leaf(pane) => {
            for tab in &mut pane.tabs {
                inject_into_panel(&mut tab.panel, lookup);
            }
        }
        ClosedPaneNode::Split { first, second, .. } => {
            inject_into_pane_node(first, lookup);
            inject_into_pane_node(second, lookup);
        }
    }
}

/// 복원 항목과 원래 workspace. 로컬·원격 사용자가 스택을 공유하므로
/// mirror 복원 요청이 다른 workspace의 항목을 가져가지 않도록 출처를 보관한다.
pub struct ClosedEntry {
    /// 닫힐 때의 workspace. workspace 전체를 닫은 항목은 None이라 workspace별 복원에서 제외한다.
    pub origin_workspace: Option<WorkspaceId>,
    pub item: ClosedItem,
}

/// LIFO store for recently closed items.
pub struct ClosedItemStore {
    items: VecDeque<ClosedEntry>,
}

impl Default for ClosedItemStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ClosedItemStore {
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }

    /// Push a closed item together with the workspace it was closed in (`None`
    /// for a whole-workspace item). Returns the item evicted when the store is
    /// already at `MAX_CLOSED_ITEMS`.
    #[must_use = "evicted item can no longer be restored from the store"]
    pub fn push(
        &mut self,
        item: ClosedItem,
        origin_workspace: Option<WorkspaceId>,
    ) -> Option<ClosedItem> {
        let evicted = if self.items.len() >= MAX_CLOSED_ITEMS {
            self.items.pop_front() // Drop oldest
        } else {
            None
        };
        self.items.push_back(ClosedEntry {
            origin_workspace,
            item,
        });
        evicted.map(|e| e.item)
    }

    /// 최근 항목부터 찾아 keep(origin_workspace)가 참인 첫 항목을 꺼낸다.
    /// 호출자가 요청의 workspace 범위를 명시하도록 전역 pop은 제공하지 않는다.
    pub fn pop_matching(
        &mut self,
        keep: impl Fn(Option<WorkspaceId>) -> bool,
    ) -> Option<ClosedItem> {
        let idx = self.items.iter().rposition(|e| keep(e.origin_workspace))?;
        self.items.remove(idx).map(|e| e.item)
    }

    /// 복원 가능한 항목이 없는지 확인한다.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// List items for display (newest first).
    pub fn list(&self) -> impl Iterator<Item = &ClosedItem> {
        self.items.iter().rev().map(|e| &e.item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 줄 수만 의미 있는 시험용 값. model은 바이트를 해석하지 않는다.
    fn blob(lines: usize) -> ScrollbackBlob {
        ScrollbackBlob {
            bytes: vec![0xAB; lines],
            lines,
        }
    }

    fn surface_item(id: SurfaceId, scrollback: ClosedScrollback) -> ClosedItem {
        ClosedItem::Surface {
            surface: ClosedSurface {
                id,
                cwd: None,
                restore_command: None,
                scrollback,
            },
            tab_name: String::new(),
        }
    }

    #[test]
    fn from_capture_keeps_host_values_and_normalizes_empty_scrollback() {
        let s = ClosedSurface::from_capture(
            3,
            Some(TerminalCapture {
                cwd: Some(PathBuf::from("/tmp/x")),
                scrollback: blob(1),
            }),
        );
        assert_eq!(s.cwd.as_deref(), Some(std::path::Path::new("/tmp/x")));
        assert!(matches!(&s.scrollback, ClosedScrollback::Inline(b) if *b == blob(1)));

        let s = ClosedSurface::from_capture(
            4,
            Some(TerminalCapture {
                cwd: None,
                scrollback: ScrollbackBlob::default(),
            }),
        );
        assert!(matches!(s.scrollback, ClosedScrollback::Empty));

        let s = ClosedSurface::from_capture(5, None);
        assert_eq!(s.id, 5);
        assert!(s.cwd.is_none());
        assert!(matches!(s.scrollback, ClosedScrollback::Empty));
    }

    #[test]
    fn push_returns_evicted_item_over_capacity() {
        let mut store = ClosedItemStore::new();
        for i in 0..MAX_CLOSED_ITEMS {
            assert!(
                store
                    .push(surface_item(i as u32, ClosedScrollback::Empty), Some(1))
                    .is_none()
            );
        }
        let evicted = store
            .push(surface_item(999, ClosedScrollback::Empty), Some(1))
            .expect("eviction over capacity");
        match evicted {
            ClosedItem::Surface { surface, .. } => assert_eq!(surface.id, 0),
            _ => panic!("expected Surface"),
        }
        assert_eq!(store.len(), MAX_CLOSED_ITEMS);
    }

    fn ids_of(store: &ClosedItemStore) -> Vec<SurfaceId> {
        store
            .list()
            .map(|i| match i {
                ClosedItem::Surface { surface, .. } => surface.id,
                _ => panic!("expected Surface"),
            })
            .collect()
    }

    #[test]
    fn a_workspace_scoped_pop_skips_other_workspaces_however_recent() {
        let mut store = ClosedItemStore::new();
        for (id, ws) in [(1, 7), (2, 9), (3, 9)] {
            assert!(
                store
                    .push(surface_item(id, ClosedScrollback::Empty), Some(ws))
                    .is_none(),
                "용량 미만이라 evict 는 없다"
            );
        }

        let got = store.pop_matching(|o| o == Some(7)).expect("ws 7 item");
        match got {
            ClosedItem::Surface { surface, .. } => assert_eq!(surface.id, 1),
            _ => panic!("expected Surface"),
        }
        assert_eq!(
            ids_of(&store),
            vec![3, 2],
            "다른 워크스페이스 항목은 그대로"
        );
        assert!(
            store.pop_matching(|o| o == Some(7)).is_none(),
            "ws 7 에는 더 없다 — 다른 워크스페이스로 흘러가지 않는다"
        );
    }

    #[test]
    fn a_whole_workspace_item_never_matches_a_workspace_scope() {
        let mut store = ClosedItemStore::new();
        let evicted = store.push(
            ClosedItem::Workspace {
                id: 5,
                name: "w".into(),
                subtitle: String::new(),
                pane_layout: ClosedPaneNode::Leaf(ClosedPane {
                    id: 1,
                    tabs: Vec::new(),
                    active_tab: 0,
                }),
                focused_pane: 1,
            },
            None,
        );
        assert!(evicted.is_none(), "용량 미만이라 evict 는 없다");
        assert!(
            store.pop_matching(|o| o == Some(5)).is_none(),
            "출처가 None 이라 어떤 워크스페이스 스코프에도 안 걸린다"
        );
        assert_eq!(store.len(), 1, "후보가 아니었으므로 스택에 그대로 남는다");
        assert!(store.pop_matching(|_| true).is_some());
    }
}
