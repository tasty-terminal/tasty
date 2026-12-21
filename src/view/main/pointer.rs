//! 마우스·드래그·드롭·선택.

pub(crate) mod clipboard;
pub(super) mod divider_drag;
pub(super) mod file_drag;
pub(super) mod file_drop;
pub(super) mod mouse;
pub(super) mod pointer_end;
pub(crate) mod selection;
pub(super) mod titlebar_press;
#[cfg(target_os = "linux")]
pub(super) mod x11_drop;
