//! Main popup and Settings chooser share save-name validation and overwrite detection.
//! Only directory receipts are inspected; choosing a path never writes a file.
use crate::core::fs_list::DirEntryInfo;
use std::path::Path;
use tasty_utils::local_path::LocalPathExt as _;

pub(crate) fn confirmed_path(
    dir: &Path,
    name: &str,
    ready: bool,
    entries: &[DirEntryInfo],
) -> Option<String> {
    let name = name.trim();
    let mut components = Path::new(name).components();
    let plain = matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    ) && !name.contains(['/', '\\']);
    (ready && plain && !entries.iter().any(|e| e.is_dir && e.name == name))
        .then(|| dir.join_local(name).to_string_lossy().into_owned())
}

/// Whether saving as `name` would replace a file. A file that the filters hide counts too.
pub(crate) fn overwrites(name: &str, entries: &[DirEntryInfo], folds_case: bool) -> bool {
    let name = name.trim();
    entries.iter().any(|e| {
        let same = e.name == name || (folds_case && e.name.to_lowercase() == name.to_lowercase());
        !e.is_dir && same
    })
}
