//! 입력 재현과 상태 조회용 디버그 IPC.

#[cfg(all(debug_assertions, feature = "gui"))]
pub(super) mod debug;
#[cfg(debug_assertions)]
pub(super) mod debug_display_mode;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(super) mod debug_empty_reason;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(super) mod debug_html_script;
#[cfg(debug_assertions)]
pub(super) mod debug_nav;
#[cfg(debug_assertions)]
pub(super) mod debug_network;
#[cfg(debug_assertions)]
pub(crate) mod debug_plugin;
#[cfg(debug_assertions)]
pub(super) mod debug_state;
#[cfg(debug_assertions)]
pub(super) mod debug_task_runs;
#[cfg(debug_assertions)]
pub(super) mod debug_terminal;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(super) mod debug_webview_overlay;
#[cfg(all(debug_assertions, feature = "gui"))]
pub mod ime;
// surface.file.list는 호스트의 전 창 합산 조회에서 사용한다.
#[cfg(all(debug_assertions, target_os = "macos", feature = "gui"))]
pub(super) mod input_source;
// PluginManager 조회는 창 없이도 가능하다. debug 조건은 모듈 안에 있다.
#[cfg(debug_assertions)]
pub mod popup;
#[cfg(all(debug_assertions, feature = "gui"))]
pub(super) mod tool;
