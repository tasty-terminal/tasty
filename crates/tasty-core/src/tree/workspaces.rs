//! Composite reads borrow disjoint local and mirror projections. Neither tree is cloned.

use super::index::WorkspaceSlot;
use crate::CoreState;
use tasty_model::Workspace;

impl CoreState {
    /// Existing list indices refer to the combined display order. Journal input uses local only.
    pub fn workspaces(&self) -> WorkspaceRead<'_> {
        if self.mirror_workspaces.is_empty() {
            return WorkspaceRead::local(&self.local_workspaces, &self.workspace_selection);
        }
        WorkspaceRead {
            local: &self.local_workspaces,
            mirrors: &self.mirror_workspaces,
            order: &self.workspace_display_order,
            selection: &self.workspace_selection,
        }
    }

    /// 합성 화면 순번의 workspace. 색인의 저장 위치로 바로 꺼낸다.
    pub fn workspace_at(&self, index: usize) -> Option<&Workspace> {
        let slot = *self.index().display.get(index)?;
        Some(self.workspace_in(slot))
    }

    /// 화면 순번 `index`의 id를 가진 첫 저장 객체(local 먼저)를 가변으로 꺼낸다. 색인을 비운다.
    pub(crate) fn workspace_at_mut(&mut self, index: usize) -> Option<&mut Workspace> {
        let index_table = self.index();
        let id = self.workspace_in(*index_table.display.get(index)?).id;
        let slot = *index_table.first_slot.get(&id)?;
        self.invalidate_index();
        Some(self.workspace_in_mut(slot))
    }

    pub(crate) fn workspace_in(&self, slot: WorkspaceSlot) -> &Workspace {
        match slot {
            WorkspaceSlot::Local(at) => &self.local_workspaces[at],
            WorkspaceSlot::Mirror(at) => &self.mirror_workspaces[at],
        }
    }

    /// 저장 위치의 workspace를 가변으로 꺼낸다. 색인을 비우는 것은 부르는 쪽이 정한다.
    pub(in crate::tree) fn workspace_in_mut(&mut self, slot: WorkspaceSlot) -> &mut Workspace {
        match slot {
            WorkspaceSlot::Local(at) => &mut self.local_workspaces[at],
            WorkspaceSlot::Mirror(at) => &mut self.mirror_workspaces[at],
        }
    }

    /// surface의 `activation_generation`만 쓴다. id·부모를 바꿀 수 없으므로 색인을 비우지 않는다.
    /// 쓰는 대상은 surface가 든 pane의 id로 가변 순서에서 처음 찾은 pane 안의 첫 잎이다.
    pub(crate) fn set_surface_activation_generation(
        &mut self,
        id: u32,
        generation: Option<u64>,
    ) -> bool {
        let Some((slot, pane)) = self.surface_descriptor_target(id) else {
            return false;
        };
        let descriptor = self
            .workspace_in_mut(slot)
            .pane_layout_mut()
            .find_pane_mut(pane)
            .and_then(|pane| {
                pane.tabs.iter_mut().find_map(|tab| {
                    tab.layout_opt
                        .as_mut()
                        .and_then(|layout| layout.find_leaf_mut(id))
                })
            });
        match descriptor {
            Some(descriptor) => {
                descriptor.activation_generation = generation;
                true
            }
            None => false,
        }
    }

    /// surface `id`가 든 pane의 id와, 가변 순서에서 그 id의 pane을 가진 첫 workspace.
    fn surface_descriptor_target(&self, id: u32) -> Option<(WorkspaceSlot, u32)> {
        let index = self.index();
        let pane = index.surfaces.get(&id)?.pane;
        Some((*index.mut_pane_first.get(&pane)?, pane))
    }

    pub(crate) fn push_local_workspace(&mut self, workspace: Workspace) {
        self.insert_local_workspace(self.workspaces().len(), workspace);
    }

    pub fn push_mirror_workspace(&mut self, workspace: Workspace) {
        assert!(workspace.mirror, "remote projection requires a mirror");
        self.invalidate_index();
        self.refresh_workspace_display_order();
        self.workspace_display_order.push(workspace.id);
        self.mirror_projection_tokens
            .insert(workspace.id, std::sync::Arc::new(()));
        self.mirror_workspaces.push(workspace);
    }

    /// 저장된 원격 행을 화면 순서의 `index`에 넣는다. 목록보다 큰 값은 끝으로 둔다.
    pub fn insert_mirror_workspace(&mut self, index: usize, workspace: Workspace) {
        assert!(workspace.mirror, "remote projection requires a mirror");
        self.invalidate_index();
        self.refresh_workspace_display_order();
        let index = index.min(self.workspace_display_order.len());
        self.workspace_display_order.insert(index, workspace.id);
        self.mirror_projection_tokens
            .insert(workspace.id, std::sync::Arc::new(()));
        self.mirror_workspaces.push(workspace);
    }

    pub(crate) fn insert_local_workspace(&mut self, index: usize, workspace: Workspace) {
        assert!(!workspace.mirror, "local projection cannot own a mirror");
        self.invalidate_index();
        self.refresh_workspace_display_order();
        let local_index = self.workspace_display_order[..index]
            .iter()
            .filter(|id| {
                self.local_workspaces
                    .iter()
                    .any(|workspace| workspace.id == **id)
            })
            .count();
        self.workspace_display_order.insert(index, workspace.id);
        self.local_workspaces.insert(local_index, workspace);
    }

    pub(crate) fn remove_workspace_at(&mut self, index: usize) -> Workspace {
        let id = self
            .workspace_at(index)
            .expect("workspace index is valid")
            .id;
        self.invalidate_index();
        self.workspace_display_order
            .retain(|candidate| *candidate != id);
        if let Some(index) = self
            .local_workspaces
            .iter()
            .position(|workspace| workspace.id == id)
        {
            self.local_workspaces.remove(index)
        } else {
            let index = self
                .mirror_workspaces
                .iter()
                .position(|workspace| workspace.id == id)
                .expect("composite workspace exists");
            self.mirror_projection_tokens.remove(&id);
            self.mirror_workspaces.remove(index)
        }
    }

    /// 같은 id의 mirror를 새 값으로 바꾼다. 옛 잎의 실행 객체는 남는 트리의 같은 id 빈 칸 잎(새 값 안
    /// 또는 다른 workspace)으로 넘기고, 넘기지 못한 객체는 해제하지 않고 돌려준다. 노드 키는 옛 값에서
    /// 새 값으로만 넘긴다(다른 workspace의 키는 손대지 않는다). projection token은 늘 새로 낸다.
    pub fn replace_mirror_workspace(
        &mut self,
        workspace: Workspace,
    ) -> Result<Vec<Box<dyn tasty_model::Surface>>, Workspace> {
        assert!(workspace.mirror, "remote projection requires a mirror");
        if let Some(slot) = self
            .mirror_workspaces
            .iter_mut()
            .find(|candidate| candidate.id == workspace.id)
        {
            self.index = std::sync::OnceLock::new();
            self.mirror_projection_tokens
                .insert(workspace.id, std::sync::Arc::new(()));
            let mut workspace = workspace;
            // 저장된 원격 행의 이름·설명·카테고리는 사용자가 정한 값이다. 원격 구조로 덮지 않는다.
            if slot.remote_row.is_some() {
                workspace.remote_row = slot.remote_row.take();
                workspace.name = std::mem::take(&mut slot.name);
                workspace.subtitle = std::mem::take(&mut slot.subtitle);
                workspace.description = std::mem::take(&mut slot.description);
                workspace.category = slot.category;
            }
            // 노드 키 인계: workspace 키는 이 슬롯에 남고, 하위 층은 옛·새 값 안에서 일대일인 노드만 옛 키를
            // 받는다(`Workspace::take_keys_from`). 맞바꿈이라 옛 값은 남는 키를 들고 트리를 떠난다.
            workspace.take_keys_from(slot);
            let mut old = std::mem::replace(slot, workspace);
            self.hand_over_objects(&mut old);
            let mut rest = Vec::new();
            super::objects::take_all_in(&mut old, &mut rest);
            Ok(rest)
        } else {
            Err(workspace)
        }
    }

    pub fn mirror_projection_token(&self, id: u32) -> Option<std::sync::Weak<()>> {
        self.mirror_projection_tokens
            .get(&id)
            .map(std::sync::Arc::downgrade)
    }

    pub fn matches_mirror_projection(&self, id: u32, token: &std::sync::Weak<()>) -> bool {
        self.mirror_projection_token(id)
            .is_some_and(|current| current.ptr_eq(token))
    }

    /// A display continuation cannot reorder the committed local tree or discard new objects.
    pub fn apply_workspace_display_order(&mut self, order: Vec<u32>) -> bool {
        if order.len() != self.workspaces().len()
            || order
                .iter()
                .enumerate()
                .any(|(index, id)| order[..index].contains(id) || !self.has_workspace(*id))
            || !order
                .iter()
                .filter(|id| {
                    self.local_workspaces
                        .iter()
                        .any(|workspace| workspace.id == **id)
                })
                .copied()
                .eq(self.local_workspaces.iter().map(|workspace| workspace.id))
        {
            return false;
        }
        self.invalidate_index();
        self.workspace_display_order = order;
        true
    }

    pub(crate) fn reorder_local_workspaces(&mut self, order: &[u32]) -> Result<(), String> {
        if order.len() != self.local_workspaces.len()
            || order.iter().enumerate().any(|(index, id)| {
                order[..index].contains(id)
                    || !self
                        .local_workspaces
                        .iter()
                        .any(|workspace| workspace.id == *id)
            })
        {
            return Err("committed workspace order differs from the live local projection".into());
        }
        self.invalidate_index();
        self.local_workspaces
            .sort_by_key(|workspace| order.iter().position(|id| *id == workspace.id));
        self.reconcile_local_display_order();
        Ok(())
    }

    pub(crate) fn replace_local_workspaces(&mut self, workspaces: Vec<Workspace>) {
        assert!(workspaces.iter().all(|workspace| !workspace.mirror));
        self.invalidate_index();
        self.local_workspaces = workspaces;
        self.reconcile_local_display_order();
    }

    fn reconcile_local_display_order(&mut self) {
        let mut locals = self.local_workspaces.iter().map(|workspace| workspace.id);
        let mut order: Vec<_> = self
            .workspace_display_order
            .iter()
            .filter_map(|id| {
                if self
                    .mirror_workspaces
                    .iter()
                    .any(|workspace| workspace.id == *id)
                {
                    Some(*id)
                } else {
                    locals.next()
                }
            })
            .collect();
        order.extend(locals);
        self.workspace_display_order = order;
        self.refresh_workspace_display_order();
    }

    fn refresh_workspace_display_order(&mut self) {
        self.workspace_display_order = self
            .workspaces()
            .into_iter()
            .map(|workspace| workspace.id)
            .collect();
    }
}

/// Borrowed composite sequence. Iteration does not allocate, sort, or clone workspace objects.
#[derive(Clone, Copy)]
pub struct WorkspaceRead<'a> {
    local: &'a [Workspace],
    mirrors: &'a [Workspace],
    order: &'a [u32],
    /// 트리 뿌리의 workspace 선택 칸. 선택은 구조가 아니라 순회·순서에 쓰지 않는다.
    pub(in crate::tree) selection: &'a tasty_model::SelectionCell,
}

impl<'a> WorkspaceRead<'a> {
    pub(crate) fn local(local: &'a [Workspace], selection: &'a tasty_model::SelectionCell) -> Self {
        Self {
            local,
            mirrors: &[],
            order: &[],
            selection,
        }
    }
    /// 저장 순서(local → mirror)의 모든 workspace. 화면 반복자가 거르는 겹친 id도 낸다.
    pub(in crate::tree) fn stored(self) -> impl Iterator<Item = &'a Workspace> {
        self.local.iter().chain(self.mirrors)
    }
    pub fn len(self) -> usize {
        self.local.len() + self.mirrors.len()
    }
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    pub fn get(self, index: usize) -> Option<&'a Workspace> {
        self.iter().nth(index)
    }
    pub fn iter(self) -> WorkspaceIter<'a> {
        WorkspaceIter {
            read: self,
            ordered: 0,
            fallback: 0,
            yielded: 0,
        }
    }
}

pub struct WorkspaceIter<'a> {
    read: WorkspaceRead<'a>,
    ordered: usize,
    fallback: usize,
    yielded: usize,
}

impl<'a> Iterator for WorkspaceIter<'a> {
    type Item = &'a Workspace;
    fn next(&mut self) -> Option<Self::Item> {
        while let Some(id) = self.read.order.get(self.ordered) {
            self.ordered += 1;
            if let Some(workspace) = self
                .read
                .local
                .iter()
                .chain(self.read.mirrors)
                .find(|workspace| workspace.id == *id)
            {
                self.yielded += 1;
                return Some(workspace);
            }
        }
        while self.fallback < self.read.len() {
            let workspace = if self.fallback < self.read.local.len() {
                &self.read.local[self.fallback]
            } else {
                &self.read.mirrors[self.fallback - self.read.local.len()]
            };
            self.fallback += 1;
            if !self.read.order.contains(&workspace.id) {
                self.yielded += 1;
                return Some(workspace);
            }
        }
        None
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.read.len() - self.yielded;
        (remaining, Some(remaining))
    }
}
impl ExactSizeIterator for WorkspaceIter<'_> {}

impl<'a> IntoIterator for WorkspaceRead<'a> {
    type Item = &'a Workspace;
    type IntoIter = WorkspaceIter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &WorkspaceRead<'a> {
    type Item = &'a Workspace;
    type IntoIter = WorkspaceIter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
