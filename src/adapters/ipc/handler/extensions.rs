//! 플러그인·훅·파일 핸들러·웹훅처럼 호스트를 확장하는 기능.

pub(super) mod completion_strategy;
pub(super) mod file_handler;
#[cfg(feature = "gui")]
pub(crate) mod file_picker;
pub(super) mod hook_handler;
// `list_global` 이 두 hook 목록을 합산하므로 크레이트 안에서 보여야 한다.
pub(crate) mod hooks;
// 증명을 남기는 file_picker 와 소비하는 markdown 이 GUI 전용이다.
#[cfg(feature = "gui")]
pub(crate) mod picker_proofs;
pub mod plugin;
pub(super) mod webhook;
