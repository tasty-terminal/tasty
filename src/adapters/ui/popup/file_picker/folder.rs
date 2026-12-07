//! Folder mode confirmation target.
use super::join_dir;

/// 폴더 모드의 확정 대상. 고른 하위 폴더가 있으면 그 폴더, 없으면 지금 보고 있는 폴더다.
pub(super) fn target(d: &crate::state::FilePickerData) -> String {
    match d.selected.as_slice() {
        [name] if d.entries.iter().any(|e| &e.name == name && e.is_dir) => {
            join_dir(d.mirror_ws_id.is_some(), &d.current_dir, name)
        }
        _ => d.current_dir.clone(),
    }
}
