//! attach 점유와 원격 프로필·자격증명·원격 조회.

pub(super) mod agent_children;
pub(crate) mod attach;
#[cfg(feature = "gui")]
pub(super) mod git_viewer;
#[cfg(feature = "gui")]
pub(super) mod markdown_mirror;
pub(super) mod passkey;
pub(super) mod remote_profile;
