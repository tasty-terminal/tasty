use tasty_model::Workspace;
/// engine별 도메인 상태. GUI에서는 창마다 따로 보유하고 공유 자원은 Arc로 주입한다.
/// 외부 함수의 타입에 쓰이지만 내부 필드는 crate 밖에 노출하지 않는다.
pub struct CoreState {
    /// Revision of this committed live projection, never a command-decision source.
    pub(crate) committed_structure_revision: Option<u64>,
    // 트리 칸 넷은 `tree` 모듈 밖에 열지 않는다. 밖에서는 `tree`의 접근자로만 닿는다.
    pub(in crate::tree) local_workspaces: Vec<Workspace>,
    pub(in crate::tree) mirror_workspaces: Vec<Workspace>,
    /// Composite display projection; local relative order comes from the committed model.
    pub(in crate::tree) workspace_display_order: Vec<u32>,
    /// Lifetime token for volatile annotations; replaced by every remote structural projection.
    pub(in crate::tree) mirror_projection_tokens:
        std::collections::HashMap<u32, std::sync::Arc<()>>,
    /// 표시 순서의 카테고리. 생성·복원 뒤 기본 normal 항목을 앞에 두도록 정규화한다.
    pub(crate) categories: Vec<tasty_model::WorkspaceCategory>,
    /// 위 트리 칸의 노드 id·부모 색인. 트리 칸을 바꾸는 접근자가 같은 연산 안에서 비운다.
    pub(in crate::tree) index: std::sync::OnceLock<std::sync::Arc<super::index::TreeIndex>>,
    /// workspace 숲의 선택 칸(보이는 workspace와 보정 기준). 구조가 아니라 색인·비교에 들지 않는다.
    pub(in crate::tree) workspace_selection: tasty_model::SelectionCell,
}

impl CoreState {
    pub fn new_base() -> Self {
        Self {
            committed_structure_revision: None,
            local_workspaces: Vec::new(),
            mirror_workspaces: Vec::new(),
            workspace_display_order: Vec::new(),
            mirror_projection_tokens: Default::default(),
            categories: vec![tasty_model::WorkspaceCategory::normal()],
            index: std::sync::OnceLock::new(),
            workspace_selection: tasty_model::SelectionCell::default(),
        }
    }
}

impl CoreState {
    pub fn local_workspaces(&self) -> &[tasty_model::Workspace] {
        &self.local_workspaces
    }
    pub fn mirror_workspaces(&self) -> &[tasty_model::Workspace] {
        &self.mirror_workspaces
    }
    /// local workspace 전체를 가변으로 빌린다. projection 쓰기 경로가 id로 대상을 찾을 때 쓴다.
    pub(crate) fn local_workspaces_mut(&mut self) -> &mut [tasty_model::Workspace] {
        self.invalidate_index();
        &mut self.local_workspaces
    }
    /// mirror workspace 전체를 가변으로 빌린다.
    pub(crate) fn mirror_workspaces_mut(&mut self) -> &mut [tasty_model::Workspace] {
        self.invalidate_index();
        &mut self.mirror_workspaces
    }
    pub fn committed_structure_revision(&self) -> Option<u64> {
        self.committed_structure_revision
    }

    /// Remote is the only structural writer for mirror collections. A local ID cannot grant
    /// mutable access to the committed local projection through this entry point.
    pub fn mirror_workspace_mut(&mut self, id: u32) -> Option<&mut tasty_model::Workspace> {
        let at = self
            .mirror_workspaces
            .iter()
            .position(|workspace| workspace.id == id)?;
        self.invalidate_index();
        Some(&mut self.mirror_workspaces[at])
    }
    /// mirror를 트리에서 뺀다. 그 잎의 실행 객체 중 남는 트리에 같은 id 빈 칸 잎이 있는 것은 그 잎으로
    /// 넘기고, 나머지는 돌려준 값의 칸에 남아 값과 함께 해제된다.
    pub fn remove_mirror_workspace(&mut self, id: u32) -> Option<tasty_model::Workspace> {
        let index = self
            .mirror_workspaces
            .iter()
            .position(|workspace| workspace.id == id)?;
        self.invalidate_index();
        self.workspace_display_order
            .retain(|candidate| *candidate != id);
        self.mirror_projection_tokens.remove(&id);
        let mut removed = self.mirror_workspaces.remove(index);
        self.hand_over_objects(&mut removed);
        Some(removed)
    }
}
