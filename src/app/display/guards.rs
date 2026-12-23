use crate::runtime::engine::engine_session::EnginePersistence;

pub(crate) const SINGLE_WORKSPACE: &str = "a display window holds exactly one workspace";

/// workflow workspace 를 새로 만들 때의 이름. 알아보는 데는 쓰지 않는다.
pub(crate) const WORKFLOW_WORKSPACE_NAME: &str = "Workflow";

/// 이 engine 의 첫 workspace 에 붙일 이름.
pub(crate) fn first_workspace_name(owner: &EnginePersistence) -> &'static str {
    if owner.is_workflow() {
        WORKFLOW_WORKSPACE_NAME
    } else {
        "Workspace 1"
    }
}

/// Initial bootstrap and replacement do not add a second workspace.
pub(crate) fn display_allows_new_workspace(owner: &EnginePersistence) -> bool {
    owner.display.is_none()
}
