//! workflow 식별자·workspace·표시 방향을 보관하는 surface. 레이아웃 캐시·줌·선택은 호스트 뷰가 맡는다.
//! snapshot 변환도 호스트가 처리한다. 그래프가 달라질 수 있어 줌·팬·선택은 복원하지 않고 auto-fit한다.

use std::path::PathBuf;

use super::surface_trait::Surface;
use crate::SurfaceId;

/// 레이어가 뻗어나가는 방향. 캔버스 크롬의 방향 토글이 바꾼다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WorkflowDirection {
    /// 레이어는 왼쪽에서 오른쪽으로, 같은 레이어의 노드는 세로로 배치한다. 기본 방향이다.
    #[default]
    LeftRight,
    /// 레이어가 위 → 아래. 형제는 가로로 늘어선다.
    TopDown,
}

impl WorkflowDirection {
    /// snapshot 직렬화용 안정 식별자.
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowDirection::LeftRight => "lr",
            WorkflowDirection::TopDown => "td",
        }
    }

    /// 식별자 → 방향. 알 수 없으면 기본값(`LeftRight`).
    // 알 수 없는 값도 기본값을 반환하므로 실패 가능한 FromStr 대신 별도 API를 쓴다.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "td" => WorkflowDirection::TopDown,
            _ => WorkflowDirection::LeftRight,
        }
    }

    /// 토글 결과.
    pub fn toggled(self) -> Self {
        match self {
            WorkflowDirection::LeftRight => WorkflowDirection::TopDown,
            WorkflowDirection::TopDown => WorkflowDirection::LeftRight,
        }
    }
}

/// workflow 관찰 surface.
pub struct WorkflowGraphSurface {
    pub id: SurfaceId,
    /// 관찰 대상 workflow 의 식별자(`agent.workflow_list` 의 `WorkflowSummary::id` — `m:<키>` 또는
    /// `c:<root task id>`).
    ///
    /// `None` 이면 host view 가 workspace 안에서 자동 선택한다(진행 중인 workflow 우선,
    /// 없으면 가장 최근 갱신). 사용자가 헤더 드롭다운으로 고르면 `Some` 이 되어
    /// 그때부터 고정된다 — 폴링이 대상을 바꿔치기하지 않는다.
    pub workflow_id: Option<String>,
    /// 조회할 workspace. None이면 현재 활성 workspace가 아니라 이 surface의 소속 workspace다.
    pub workspace_id: Option<u32>,
    /// 레이어 진행 방향. 토글 결과가 레이아웃 영속에 실린다.
    pub direction: WorkflowDirection,
}

impl WorkflowGraphSurface {
    pub fn new(id: SurfaceId) -> Self {
        Self {
            id,
            workflow_id: None,
            workspace_id: None,
            direction: WorkflowDirection::default(),
        }
    }

    /// 관찰 대상을 지정한 생성자 (IPC/CLI params · snapshot 복원 공용).
    pub fn with_target(
        id: SurfaceId,
        workflow_id: Option<String>,
        workspace_id: Option<u32>,
        direction: WorkflowDirection,
    ) -> Self {
        Self {
            id,
            workflow_id,
            workspace_id,
            direction,
        }
    }
}

impl Surface for WorkflowGraphSurface {
    crate::impl_surface_any!();

    fn kind(&self) -> &'static str {
        "workflow_graph"
    }
    fn type_name(&self) -> &'static str {
        "Workflow"
    }
    fn surface_id(&self) -> Option<SurfaceId> {
        Some(self.id)
    }

    fn display_name(&self) -> String {
        // 사용자 workflow 키는 제목으로 쓰고 자동 생성 ID는 기본 표시명으로 대신한다.
        match self
            .workflow_id
            .as_deref()
            .and_then(|id| id.strip_prefix("m:"))
        {
            Some(key) if !key.is_empty() => key.to_string(),
            _ => self.type_name().to_string(),
        }
    }

    fn source_cwd(&self) -> Option<PathBuf> {
        // 파일이나 디렉터리에 연결된 surface가 아니므로 상속할 cwd가 없다.
        None
    }

    fn to_tree_json(&self) -> serde_json::Value {
        let mut obj = serde_json::json!({
            "kind": self.kind(),
            "type": self.type_name(),
            "id": self.id,
            "direction": self.direction.as_str(),
        });
        if let Some(workflow) = &self.workflow_id {
            obj["workflow_id"] = serde_json::json!(workflow);
        }
        if let Some(ws) = self.workspace_id {
            obj["workspace_id"] = serde_json::json!(ws);
        }
        obj
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_round_trips_through_str() {
        for d in [WorkflowDirection::LeftRight, WorkflowDirection::TopDown] {
            assert_eq!(WorkflowDirection::from_str(d.as_str()), d);
        }
        assert_eq!(
            WorkflowDirection::from_str("diagonal"),
            WorkflowDirection::LeftRight
        );
    }

    #[test]
    fn direction_toggle_is_an_involution() {
        for d in [WorkflowDirection::LeftRight, WorkflowDirection::TopDown] {
            assert_eq!(d.toggled().toggled(), d);
        }
    }

    #[test]
    fn display_name_uses_explicit_workflow_key_only() {
        let mut s = WorkflowGraphSurface::new(7);
        assert_eq!(s.display_name(), "Workflow");
        s.workflow_id = Some("m:build-and-deploy".to_string());
        assert_eq!(s.display_name(), "build-and-deploy");
        s.workflow_id = Some("c:t-1700000000-000001".to_string());
        assert_eq!(s.display_name(), "Workflow");
    }

    #[test]
    fn source_cwd_is_none() {
        assert_eq!(WorkflowGraphSurface::new(1).source_cwd(), None);
    }
}
