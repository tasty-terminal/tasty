//! 폴더 권한을 줄이는 시험이 쓰는 되돌림 guard. 쓰기·탐색 권한이 빠진 폴더는 그 안의 항목을 지울 수 없어
//! 소유 `TempDir`의 Drop이 폴더를 남긴다. 단언이 실패하거나 panic해도 Drop에서 권한을 되돌린다.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Drop에서 등록한 폴더의 권한을 소유자 rwx(0o700)로 되돌린다.
///
/// 소유 `TempDir`보다 뒤에 선언해 먼저 drop되게 한다. 권한을 줄이기 전에, 복사처럼 시험 도중에 생기는
/// 사본은 그 경로를 만드는 호출 전에 등록한다. Drop 때 없는 경로나 폴더가 아닌 경로는 건너뛰고, 되돌리기
/// 실패도 무시한다(되감기 중 panic하면 원래 panic이 가려진다). 상위 폴더를 먼저 되돌려야 하위 폴더에 닿으므로
/// 경로의 깊이가 얕은 것부터 되돌린다.
#[derive(Default)]
pub struct DirModeRestore {
    paths: Vec<PathBuf>,
}

impl DirModeRestore {
    /// 아무 경로도 등록하지 않은 guard.
    pub fn new() -> Self {
        Self::default()
    }

    /// `paths`를 등록한 guard.
    pub fn of<P: Into<PathBuf>>(paths: impl IntoIterator<Item = P>) -> Self {
        Self {
            paths: paths.into_iter().map(Into::into).collect(),
        }
    }

    /// 경로를 하나 더 등록한다. 아직 없는 경로도 된다.
    pub fn add(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.paths.push(path.into());
        self
    }
}

impl Drop for DirModeRestore {
    fn drop(&mut self) {
        let mut paths = std::mem::take(&mut self.paths);
        paths.sort_by_key(|p| p.components().count());
        for path in paths {
            let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
            if is_dir {
                // 실패는 무시한다. 되감기 중에 panic하면 원래 panic이 가려지고, 남은 폴더는 측정에서 드러난다.
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).ok();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DirModeRestore;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::{Path, PathBuf};
    use tasty_utils::local_path::LocalPathExt as _;

    fn lock_with_entry(dir: &Path) {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join_local("entry"), "x").unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    /// 권한을 줄인 폴더를 품은 임시 폴더를 만들고 panic한다. 임시 폴더 경로를 바깥에 남긴다.
    fn panic_with_locked_child(outer: &Path, guarded: bool) -> PathBuf {
        let mut seen = PathBuf::new();
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let dir = tempfile::Builder::new()
                .prefix("dir-mode-")
                .tempdir_in(outer)
                .unwrap();
            seen = dir.path().to_path_buf();
            let locked = dir.path().join_local("locked");
            let _restore = guarded.then(|| DirModeRestore::of([&locked]));
            lock_with_entry(&locked);
            panic!("시험 본문의 단언 실패를 흉내 낸다");
        }));
        assert!(unwound.is_err());
        seen
    }

    #[test]
    fn a_panic_still_removes_a_folder_with_a_locked_child() {
        let outer = tempfile::tempdir().unwrap();
        let guarded = panic_with_locked_child(outer.path(), true);
        assert!(
            !guarded.exists(),
            "guard가 권한을 되돌려 TempDir이 지웠어야 한다"
        );

        // 대조: guard가 없으면 잠긴 하위 폴더 때문에 TempDir Drop이 지우지 못한다(root는 권한을 무시한다).
        let probe = outer.path().join_local("probe");
        std::fs::write(&probe, "x").unwrap();
        let root = std::fs::metadata(&probe).unwrap().uid() == 0;
        let bare = panic_with_locked_child(outer.path(), false);
        let _cleanup = DirModeRestore::of([bare.join_local("locked")]);
        if !root {
            assert!(
                bare.join_local("locked").exists(),
                "guard 없이는 잠긴 폴더가 남아야 한다"
            );
        }
    }

    #[test]
    fn missing_and_non_folder_paths_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join_local("file");
        std::fs::write(&file, "x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();
        let mut restore = DirModeRestore::new();
        restore.add(dir.path().join_local("not-yet")).add(&file);
        drop(restore);
        assert!(!dir.path().join_local("not-yet").exists());
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o400, "파일 권한은 건드리지 않는다");
    }

    #[test]
    fn a_locked_parent_is_restored_before_its_child() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join_local("parent");
        let child = parent.join_local("child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join_local("entry"), "x").unwrap();
        std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o000)).unwrap();
        // 깊은 경로를 먼저 등록해도 얕은 경로부터 되돌린다.
        drop(DirModeRestore::of([&child, &parent]));
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
