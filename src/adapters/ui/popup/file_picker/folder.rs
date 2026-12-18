//! Folder mode confirmation target.
use super::join_dir;

/// 폴더 모드의 확정 대상. 고른 하위 폴더가 있으면 그 폴더, 없으면 지금 보고 있는 폴더다.
pub(super) fn target(
    d: &crate::state::FilePickerData,
    syntax: Option<tasty_remote::remote_path_syntax::RemoteSyntax>,
) -> String {
    match d.selected.as_slice() {
        [name] if d.entries.iter().any(|e| &e.name == name && e.is_dir) => {
            join_dir(syntax, &d.current_dir, name)
        }
        _ => d.current_dir.clone(),
    }
}
