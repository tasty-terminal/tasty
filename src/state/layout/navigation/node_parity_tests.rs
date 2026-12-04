//! 노드 칸 선택을 그것이 대신한 id 키 맵(기점 `NavigationState`)과 견준다. 참조 모델은 기점 맵 알고리즘을
//! 그대로 옮긴 것이고, 같은 명령 열을 같은 트리에 두 주인이 각각 적용한 뒤 읽기 전부와 사본 캡처가 같은지,
//! 선택 쓰기가 구조 정규형을 바꾸지 않는지 본다.

use std::collections::HashMap;

use tasty_core::canonical::live::core_canonical;
use tasty_core::workspaces::WorkspaceRead;
use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec};

use super::tests::{Tree, hold, split, tab};
use super::*;
use crate::model::{
    RestoredPresentation, SplitDirection, SplitNode, StructurePresentation,
    StructurePresentationSnapshot,
};

/// 기점 `navigation.rs`의 맵과 연산. 세대와 접힘은 비교 대상이 아니라 뺐다.
#[derive(Default)]
struct Reference {
    split_hints: HashMap<SplitNodeId, bool>,
    workspace: ChildSelection,
    panes: HashMap<WorkspaceId, u32>,
    selected_tabs: HashMap<u32, ChildSelection>,
    surfaces: HashMap<u32, SurfaceId>,
}

impl Reference {
    fn apply_replacement(&mut self, replacement: tasty_core::Replacement) {
        match replacement.source.kind {
            tasty_core::IdKind::Surface => {
                self.remap_surface_selection(replacement.target.id, replacement.source.id)
            }
            tasty_core::IdKind::Tab => {
                self.remap_tab_selection(replacement.target.id, replacement.source.id)
            }
            tasty_core::IdKind::Pane => {
                self.remap_pane_selection(replacement.target.id, replacement.source.id)
            }
            _ => {}
        }
    }

    fn restore(&mut self, workspaces: &WorkspaceRead<'_>, restored: &RestoredPresentation) {
        self.split_hints = restored.selection.split_hints.clone();
        self.reconcile(workspaces);
        if let Some(id) = restored.active_workspace {
            self.select_workspace(workspaces, id);
        }
        self.apply_snapshot(workspaces, &restored.selection);
    }

    fn apply_snapshot(
        &mut self,
        workspaces: &WorkspaceRead<'_>,
        selection: &StructurePresentationSnapshot,
    ) {
        self.split_hints
            .extend(selection.split_hints.iter().map(|(id, hint)| (*id, *hint)));
        self.reconcile(workspaces);
        for ws in workspaces {
            if let Some(id) = selection.panes.get(&ws.id) {
                self.select_pane(ws, *id);
            }
            for id in ws.pane_layout().all_pane_ids() {
                let Some(pane) = ws.pane_layout().find_pane(id) else {
                    continue;
                };
                if let Some(id) = selection.selected_tabs.get(&pane.id) {
                    self.select_tab(pane, *id);
                }
                for tab in &pane.tabs {
                    if let Some(id) = selection.surfaces.get(&tab.id) {
                        self.select_surface(tab, *id);
                    }
                }
            }
        }
    }

    fn workspace_id(&self, workspaces: &WorkspaceRead<'_>) -> Option<WorkspaceId> {
        self.workspace.resolve(&workspace_ids(workspaces))
    }

    fn workspace_index(&self, workspaces: &WorkspaceRead<'_>) -> usize {
        self.workspace_id(workspaces)
            .and_then(|id| workspaces.iter().position(|ws| ws.id == id))
            .unwrap_or(0)
    }

    fn pane_id(&self, workspace: &Workspace) -> Option<u32> {
        self.panes
            .get(&workspace.id)
            .copied()
            .filter(|id| workspace.pane_layout().find_pane(*id).is_some())
            .or_else(|| workspace.pane_layout().first_pane().map(|pane| pane.id))
    }

    fn tab_id(&self, pane: &Pane) -> Option<u32> {
        self.selected_tabs
            .get(&pane.id)
            .and_then(|selection| selection.resolve(&tab_ids(pane)))
            .or_else(|| pane.tabs.first().map(|tab| tab.id))
    }

    fn tab_index(&self, pane: &Pane) -> usize {
        self.tab_id(pane)
            .and_then(|id| pane.tabs.iter().position(|tab| tab.id == id))
            .unwrap_or(0)
    }

    fn surface_id(&self, tab: &Tab) -> Option<SurfaceId> {
        self.surfaces
            .get(&tab.id)
            .copied()
            .filter(|id| tab.contains_surface(*id))
            .or_else(|| tab.layout_if_initialized()?.first_surface_id())
    }

    fn select_workspace(&mut self, workspaces: &WorkspaceRead<'_>, id: WorkspaceId) -> bool {
        self.workspace.select(id, workspace_ids(workspaces))
    }

    fn select_pane(&mut self, workspace: &Workspace, id: u32) -> bool {
        if workspace.pane_layout().find_pane(id).is_none() {
            return false;
        }
        let changed = self.pane_id(workspace) != Some(id);
        self.panes.insert(workspace.id, id);
        changed
    }

    fn select_tab(&mut self, pane: &Pane, id: u32) -> bool {
        self.selected_tabs
            .entry(pane.id)
            .or_default()
            .select(id, tab_ids(pane))
    }

    fn select_surface(&mut self, tab: &Tab, id: SurfaceId) -> bool {
        if !tab.contains_surface(id) {
            return false;
        }
        let changed = self.surface_id(tab) != Some(id);
        self.surfaces.insert(tab.id, id);
        changed
    }

    fn goto_tab(&mut self, pane: &Pane, index: usize) -> crate::model::TabSwitch {
        let Some(tab) = pane.tabs.get(index) else {
            return crate::model::TabSwitch::OutOfRange {
                tabs: pane.tabs.len(),
            };
        };
        if self.select_tab(pane, tab.id) {
            crate::model::TabSwitch::Switched
        } else {
            crate::model::TabSwitch::AlreadyActive
        }
    }

    fn initialize_pane(&mut self, workspace: &Workspace, pane: u32) {
        if self
            .panes
            .get(&workspace.id)
            .is_none_or(|id| workspace.pane_layout().find_pane(*id).is_none())
        {
            self.select_pane(workspace, pane);
        }
    }

    fn initialize_tab(&mut self, pane: &Pane, index: usize) {
        let selection = self.selected_tabs.entry(pane.id).or_default();
        if !selection
            .selected
            .is_some_and(|id| pane.tabs.iter().any(|tab| tab.id == id))
            && let Some(tab) = pane.tabs.get(index)
        {
            selection.select(tab.id, tab_ids(pane));
        }
    }

    fn initialize_surface(&mut self, tab: &Tab, surface: u32) {
        if !self
            .surfaces
            .get(&tab.id)
            .is_some_and(|id| tab.contains_surface(*id))
        {
            self.select_surface(tab, surface);
        }
    }

    fn remap_surface_selection(&mut self, removed: u32, replacement: u32) {
        for selected in self.surfaces.values_mut() {
            if *selected == removed {
                *selected = replacement;
            }
        }
    }

    fn remap_tab_selection(&mut self, removed: u32, replacement: u32) {
        for selection in self.selected_tabs.values_mut() {
            if selection.selected == Some(removed) {
                selection.selected = Some(replacement);
            }
        }
    }

    fn remap_pane_selection(&mut self, removed: u32, replacement: u32) {
        for selected in self.panes.values_mut() {
            if *selected == removed {
                *selected = replacement;
            }
        }
    }

    fn reconcile(&mut self, workspaces: &WorkspaceRead<'_>) {
        self.workspace.reconcile(workspace_ids(workspaces));
        self.panes
            .retain(|ws, _| workspaces.iter().any(|w| w.id == *ws));
        let mut pane_ids = Vec::new();
        let mut live_tabs = Vec::new();
        let mut split_nodes = Vec::new();
        for ws in workspaces {
            if let Some(id) = self.pane_id(ws) {
                self.panes.insert(ws.id, id);
            }
            for id in ws.pane_layout().all_pane_ids() {
                let Some(pane) = ws.pane_layout().find_pane(id) else {
                    continue;
                };
                pane_ids.push(id);
                self.selected_tabs
                    .entry(id)
                    .or_default()
                    .reconcile(tab_ids(pane));
                for tab in &pane.tabs {
                    live_tabs.push(tab.id);
                    if let Some(layout) = tab.layout_if_initialized() {
                        layout.split_node_ids(&mut split_nodes);
                    }
                    if let Some(id) = self.surface_id(tab) {
                        self.surfaces.insert(tab.id, id);
                    } else {
                        self.surfaces.remove(&tab.id);
                    }
                }
            }
        }
        self.split_hints.retain(|id, _| split_nodes.contains(id));
        self.selected_tabs.retain(|id, _| pane_ids.contains(id));
        self.surfaces.retain(|id, _| live_tabs.contains(id));
    }
}

impl StructurePresentation for Reference {
    fn split_focus_second(&self, node: &SplitNode) -> bool {
        self.split_hints.get(&node.id()).copied().unwrap_or(true)
    }
    fn category_collapsed(&self, _category: u32) -> bool {
        false
    }
    fn pane_id(&self, workspace: &Workspace) -> Option<u32> {
        self.pane_id(workspace)
    }
    fn tab_index(&self, pane: &Pane) -> usize {
        self.tab_index(pane)
    }
    fn surface_id(&self, tab: &Tab) -> Option<SurfaceId> {
        self.surface_id(tab)
    }
}

/// 저장 노드 전부(화면 반복자가 숨기는 같은 id 노드 포함)의 읽기와 사본 캡처가 참조와 같다.
fn same(step: &str, core: &crate::core::CoreState, nav: &NavigationState, reference: &Reference) {
    let workspaces = core.workspaces();
    assert_eq!(
        (
            nav.workspace_id(&workspaces),
            nav.workspace_index(&workspaces)
        ),
        (
            reference.workspace_id(&workspaces),
            reference.workspace_index(&workspaces)
        ),
        "{step}: workspace"
    );
    let nodes = workspaces.selection_nodes();
    for ws in nodes.workspaces {
        assert_eq!(
            nav.pane_id(ws),
            reference.pane_id(ws),
            "{step}: pane of workspace {}",
            ws.id
        );
    }
    for pane in nodes.panes {
        assert_eq!(
            (nav.tab_id(pane), nav.tab_index(pane)),
            (reference.tab_id(pane), reference.tab_index(pane)),
            "{step}: tab of pane {}",
            pane.id
        );
    }
    for tab in nodes.tabs {
        assert_eq!(
            nav.surface_id(tab),
            reference.surface_id(tab),
            "{step}: surface of tab {}",
            tab.id
        );
    }
    for node in nodes.splits {
        assert_eq!(
            nav.split_focus_second(node),
            reference.split_focus_second(node),
            "{step}: hint of split {:?}",
            node.id()
        );
    }
    let live = StructurePresentationSnapshot::capture(workspaces, core.categories(), nav);
    let copy = StructurePresentationSnapshot::capture(workspaces, core.categories(), reference);
    assert_eq!(
        (
            &live.split_hints,
            &live.panes,
            &live.selected_tabs,
            &live.surfaces
        ),
        (
            &copy.split_hints,
            &copy.panes,
            &copy.selected_tabs,
            &copy.surfaces
        ),
        "{step}: captured copy"
    );
}

fn split_ids(core: &crate::core::CoreState) -> Vec<SplitNodeId> {
    let mut ids = Vec::new();
    for node in core.workspaces().selection_nodes().splits {
        ids.push(node.id());
    }
    ids
}

fn moved(id: u32, target: u32) -> E {
    E::SurfaceMoved {
        id,
        target,
        split: SplitSpec {
            direction: SplitDirection::Vertical,
            ratio: Ratio::from_f32(0.5),
            placement: Placement::After,
        },
    }
}

/// 한 트리와 선택을 건드리지 않는 같은 트리, 그 트리를 읽는 두 주인.
struct Run {
    tree: Tree,
    untouched: Tree,
    nav: NavigationState,
    reference: Reference,
}

type Act<'a> = &'a mut dyn FnMut(&crate::core::CoreState, &mut NavigationState, &mut Reference);

impl Run {
    /// 두 트리에 같은 사건을 적용하고 두 주인이 보정한 뒤 `act`를 하고 견준다.
    fn step(&mut self, name: &str, events: Vec<E>, act: Act<'_>) {
        self.tree.apply(events.clone());
        self.untouched.apply(events);
        self.nav.reconcile(&self.tree.core().workspaces());
        self.reference.reconcile(&self.tree.core().workspaces());
        act(self.tree.core(), &mut self.nav, &mut self.reference);
        same(name, self.tree.core(), &self.nav, &self.reference);
        assert_eq!(
            core_canonical(self.tree.core()),
            core_canonical(self.untouched.core()),
            "{name}: selection writes leave the canonical"
        );
    }
}

/// Given 세 workspace와 탭·분할·pane 분할이 있는 한 주인의 트리, When workspace 전환·탭 추가와 선택·탭 닫기
/// 이웃·여러 형제 동시 삭제·replacement·되돌리기 사본 적용·저장 View 복원(힌트 false)·힌트 false 분할의
/// 추출·재분할·닫기를 차례로 하면, Then 단계마다 노드 칸 읽기 전부와 사본 캡처가 기점 맵과 같고 구조 정규형은
/// 선택을 건드리지 않은 같은 트리와 같다.
#[test]
fn node_selection_reads_match_the_navigation_map_it_replaced() {
    let extra = vec![
        tab(101, 10, 1, 1001),
        tab(102, 10, 2, 1002),
        tab(103, 10, 3, 1003),
        split(2000, 2001),
        split(2001, 2002),
        E::PaneSplit {
            target: 20,
            pane: 21,
            split: SplitSpec {
                direction: SplitDirection::Vertical,
                ratio: Ratio::from_f32(0.5),
                placement: Placement::After,
            },
        },
        tab(210, 21, 0, 2100),
        split(2100, 2101),
    ];
    let mut run = Run {
        tree: Tree::new(vec![1, 2, 3], extra.clone()),
        untouched: Tree::new(vec![1, 2, 3], extra),
        nav: NavigationState::default(),
        reference: Reference::default(),
    };
    let none = &mut |_: &crate::core::CoreState, _: &mut NavigationState, _: &mut Reference| {};

    run.step("initial", vec![], none);
    run.step("workspace switch", vec![], &mut |core, nav, reference| {
        let workspaces = core.workspaces();
        assert_eq!(
            nav.select_workspace(&workspaces, 2),
            reference.select_workspace(&workspaces, 2)
        );
        let ws = core.workspaces().iter().find(|ws| ws.id == 2).unwrap();
        assert_eq!(
            nav.select_pane(&workspaces, ws, 21),
            reference.select_pane(ws, 21)
        );
    });
    run.step(
        "tab added and selected",
        vec![tab(104, 10, 4, 1004)],
        &mut |core, nav, reference| {
            let pane = core.find_pane_by_id(10).unwrap();
            assert_eq!(
                nav.goto_tab(&core.workspaces(), pane, 4),
                reference.goto_tab(pane, 4)
            );
            assert_eq!(
                nav.select_tab(&core.workspaces(), pane, 102),
                reference.select_tab(pane, 102)
            );
            let tab = &core.find_pane_by_id(20).unwrap().tabs[0];
            assert_eq!(
                nav.select_surface(&core.workspaces(), tab, 2002),
                reference.select_surface(tab, 2002)
            );
        },
    );
    run.step("tab close neighbour", vec![E::TabClosed { id: 102 }], none);
    run.step(
        "several siblings removed at once",
        vec![E::TabClosed { id: 101 }, E::TabClosed { id: 103 }],
        none,
    );
    run.step(
        "replacement",
        vec![moved(2002, 2100), E::SurfaceClosed { id: 2001 }],
        &mut |core, nav, reference| {
            let replacement = tasty_core::Replacement {
                source: tasty_core::EntityId {
                    kind: tasty_core::IdKind::Surface,
                    id: 2002,
                },
                target: tasty_core::EntityId {
                    kind: tasty_core::IdKind::Surface,
                    id: 2001,
                },
            };
            nav.apply_replacement(&core.workspaces(), replacement.clone());
            reference.apply_replacement(replacement);
        },
    );
    let captured = StructurePresentationSnapshot::capture(
        run.tree.core().workspaces(),
        run.tree.core().categories(),
        &run.nav,
    );
    run.step(
        "undo copy applied after other choices",
        vec![],
        &mut |core, nav, reference| {
            let workspaces = core.workspaces();
            nav.select_workspace(&workspaces, 3);
            reference.select_workspace(&workspaces, 3);
            nav.apply_snapshot(&workspaces, &captured);
            reference.apply_snapshot(&workspaces, &captured);
        },
    );
    run.step(
        "saved view restored with false hints",
        vec![],
        &mut |core, nav, reference| {
            let workspaces = core.workspaces();
            let mut restored = RestoredPresentation {
                active_workspace: Some(1),
                ..Default::default()
            };
            restored.selection.panes.insert(2, 20);
            restored.selection.selected_tabs.insert(10, 104);
            restored
                .selection
                .split_hints
                .extend(split_ids(core).into_iter().map(|id| (id, false)));
            nav.restore(&workspaces, &restored);
            reference.restore(&workspaces, &restored);
        },
    );
    run.step(
        "false-hint split extracted and split again",
        vec![moved(2100, 2000)],
        none,
    );
    run.step("split closed", vec![E::SurfaceClosed { id: 2101 }], none);
    assert!(
        !split_ids(run.tree.core()).is_empty(),
        "a split survives to compare its hint"
    );
}

fn workspace(id: u32, pane: u32, tab_id: u32, surfaces: &[u32]) -> Workspace {
    let mut ws =
        Workspace::new_with_terminal_marker(id, format!("ws {id}"), pane, tab_id, surfaces[0]);
    let tab = &mut ws.pane_layout_mut().find_pane_mut(pane).unwrap().tabs[0];
    for pair in surfaces.windows(2) {
        tab.split_surface_by_id_generic(
            pair[0],
            SplitDirection::Horizontal,
            crate::model::SurfaceDescriptor::new(pair[1], "empty"),
        );
    }
    ws
}

fn hold_all(workspaces: Vec<Workspace>) -> crate::core::CoreState {
    let mut iter = workspaces.into_iter();
    let mut core = hold(iter.next().unwrap());
    for mut ws in iter {
        ws.mirror = true;
        core.push_mirror_workspace(ws);
    }
    core
}

/// Given 같은 id의 pane·tab·surface 노드가 둘 이상인 mirror, When 쓰기·보정·짓는 중 초기화와 설치 전 포커스
/// 복원을 하면, Then 같은 id 노드 모두의 읽기가 id 하나에 값 하나를 둔 기점 맵과 같다(J1 (가)).
#[test]
fn duplicate_ids_share_one_selection_like_the_id_map() {
    // 같은 tab id 두 노드 [A, B]·[B, C]에 선택 A를 두고 보정한다. 기점은 방문 순서대로 갱신해 B가 남는다.
    let core = hold_all(vec![
        workspace(7, 70, 700, &[1, 2]),
        workspace(8, 80, 700, &[2, 3]),
    ]);
    let mut nav = NavigationState::default();
    let mut reference = Reference::default();
    let workspaces = core.workspaces();
    let first = &core
        .workspace_at(0)
        .unwrap()
        .pane_layout()
        .find_pane(70)
        .unwrap()
        .tabs[0];
    assert_eq!(
        nav.select_surface(&workspaces, first, 1),
        reference.select_surface(first, 1)
    );
    same("same-id tab before reconcile", &core, &nav, &reference);
    nav.reconcile(&workspaces);
    reference.reconcile(&workspaces);
    same("same-id tab after reconcile", &core, &nav, &reference);
    assert_eq!(reference.surfaces.get(&700), Some(&2));

    // 저장 원격 행 셋의 id 0 pane: 부팅 뒤 첫 보정과, 한 행을 바꿔 끼운 뒤에도 남은 행의 값이 같다.
    let mut core = hold_all(vec![
        workspace(11, 0, 110, &[1100]),
        workspace(12, 0, 120, &[1200]),
        workspace(13, 0, 130, &[1300]),
    ]);
    let mut nav = NavigationState::default();
    let mut reference = Reference::default();
    nav.reconcile(&core.workspaces());
    reference.reconcile(&core.workspaces());
    same("id 0 panes after boot", &core, &nav, &reference);
    let mut attached = workspace(12, 120, 121, &[1210, 1211]);
    attached.mirror = true;
    let mut scratch = SelectionScratch::load(&core.workspaces());
    let pane = attached.pane_layout().find_pane(120).unwrap();
    scratch.initialize_pane(&attached, 120);
    reference.initialize_pane(&attached, 120);
    scratch.initialize_tab(pane, 0);
    reference.initialize_tab(pane, 0);
    scratch.initialize_surface(&pane.tabs[0], 1211);
    reference.initialize_surface(&pane.tabs[0], 1211);
    drop(core.replace_mirror_workspace(attached));
    nav.store(&core.workspaces(), scratch);
    nav.reconcile(&core.workspaces());
    reference.reconcile(&core.workspaces());
    same("id 0 panes after one row attached", &core, &nav, &reference);

    // 짓는 중 반복 원격 id가 같은 로컬 id를 받으면 뒤 초기화가 앞 값을 다시 읽고, 설치 전 포커스 복원이
    // 그 값을 덮는다. 원격 id 0 노드는 매번 새 로컬 id라 같은 id 노드가 생기지 않는다(대조 열).
    for (rows, focus) in [
        (
            vec![
                workspace(21, 210, 2100, &[1, 2]),
                workspace(22, 220, 2100, &[2, 1]),
            ],
            Some(1),
        ),
        (
            vec![
                workspace(21, 210, 2100, &[1, 2]),
                workspace(22, 220, 2101, &[3, 4]),
            ],
            None,
        ),
    ] {
        let mut core = crate::core::CoreState::new_base();
        let mut nav = NavigationState::default();
        let mut reference = Reference::default();
        let mut scratch = SelectionScratch::load(&core.workspaces());
        for ws in &rows {
            let pane = ws.pane_layout().first_pane().unwrap();
            scratch.initialize_pane(ws, pane.id);
            reference.initialize_pane(ws, pane.id);
            scratch.initialize_tab(pane, 0);
            reference.initialize_tab(pane, 0);
            let last = *pane.tabs[0].all_surface_ids().last().unwrap();
            scratch.initialize_surface(&pane.tabs[0], last);
            reference.initialize_surface(&pane.tabs[0], last);
        }
        if let Some(surface) = focus {
            let tab = &rows[1].pane_layout().first_pane().unwrap().tabs[0];
            assert_eq!(
                scratch.select_surface(tab, surface),
                reference.select_surface(tab, surface)
            );
        }
        for mut ws in rows {
            ws.mirror = true;
            core.push_mirror_workspace(ws);
        }
        nav.store(&core.workspaces(), scratch);
        same("repeated remote id during a build", &core, &nav, &reference);
    }
}
