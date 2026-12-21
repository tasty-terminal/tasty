use crate::runtime::engine::engine_session::EnginePersistence;

pub(crate) const SINGLE_WORKSPACE: &str = "a display window holds exactly one workspace";

/// Initial bootstrap and replacement do not add a second workspace.
pub(crate) fn display_allows_new_workspace(owner: &EnginePersistence) -> bool {
    owner.display.is_none()
}
