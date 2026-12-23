//! App integration for remote mirrors; each child imports its actual collaborators.
mod agent_children;
mod agent_origin;
pub(crate) mod attempts;
mod bulk;
mod connection;
mod copy_waits;
mod dispatch;
pub(in super::super) mod documents;
mod forward;
mod git_query;
mod graph_hop;
pub(crate) mod graph_reconnect;
mod halted;
mod home_probe;
mod html;
pub(crate) mod into_gui;
mod location;
mod markdown_deadline;
mod mirror_objects;
mod mirror_visibility;
mod navigation;
mod notification_sounds;
pub(crate) mod offers;
pub(crate) mod op_runs;
mod output;
pub(crate) mod pending;
mod projection;
mod resize_sync;
mod resources;
pub(crate) mod round_intake;
pub(crate) mod solicit;
mod survivors;
mod terminal_read;

mod file_download;
pub(crate) mod saved_row;
pub(crate) mod user_waits;
mod wire;
pub(crate) mod workspace_close;

#[cfg(test)]
pub(crate) mod tests;
// 이 시험은 X11 이벤트 루프로 App 을 만들어 Linux 에서만 컴파일한다(auto_attach::test_rig 와 같다).
#[cfg(all(test, target_os = "linux"))]
#[path = "attach_client/tests/session_object_lifecycle_tests.rs"]
mod session_object_lifecycle_tests;
// 이 재수출을 쓰는 App 시험은 X11 이벤트 루프가 필요해 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
pub(crate) use connection::adopt_reconnected_transport;

use git_query::deliver_git_query_result;

pub(crate) use bulk::{BULK_REJECT_PREFIX, BulkEndpoint, upload_file_over_bulk};
pub(in super::super) use connection::find_parked_with_workspace;
pub(crate) use forward::RemoteTarget;
