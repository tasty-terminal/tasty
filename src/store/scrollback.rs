//! 데이터 루트의 scrollback/<persist_id>.bin 저장소.
//! 레이아웃 슬롯의 scrollback_ref가 파일을 가리키며 포맷은
//! tasty_terminal::disk_scrollback::serialize_lines를 따른다.
//!
//! Product journal import reads the selected home's original bytes before copying them into BLOBs.
//! Legacy file cleanup still uses slot references; immutable journal payloads use their own pins/GC.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tasty_utils::local_path::LocalPathExt as _;

// 루트 경로 선택과 debug/release 구분은 tasty_home()에서 처리한다.
const SUBDIR: &str = "scrollback";
const EXT: &str = "bin";

/// 데이터 루트의 scrollback 디렉터리. 루트를 구하지 못하면 None이다.
pub fn scrollback_dir() -> Option<PathBuf> {
    tasty_utils::path::tasty_home().map(|h| h.join_local(SUBDIR))
}

fn file_path_in(dir: &Path, persist_id: &str) -> Option<PathBuf> {
    if persist_id.is_empty() || persist_id.contains(['/', '\\', '.']) {
        return None;
    }
    Some(dir.join_local(format!("{persist_id}.{EXT}")))
}

/// Read a legacy immutable capture from the explicitly selected data home during journal import.
pub(crate) fn read_bytes_from_home(home: &Path, persist_id: &str) -> io::Result<Option<Vec<u8>>> {
    let path = file_path_in(&home.join_local(SUBDIR), persist_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid persist_id"))?;
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn delete_in(dir: &Path, persist_id: &str) {
    let Some(path) = file_path_in(dir, persist_id) else {
        return;
    };
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("scrollback_store: delete {} failed: {e}", path.display()),
    }
}

/// known에 없는 bin 파일을 삭제한다. 임시 디렉터리로 GC를 시험할 수 있도록 경로를 받는다.
pub(crate) fn gc_orphans_in(dir: &Path, known: &HashSet<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::warn!("scrollback_store: read_dir {} failed: {e}", dir.display());
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some(EXT) {
            continue;
        }
        let stem = match path.file_stem().and_then(|s| s.to_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };
        if !known.contains(&stem)
            && let Err(e) = fs::remove_file(&path)
        {
            tracing::warn!(
                "scrollback_store: orphan delete {} failed: {e}",
                path.display()
            );
        }
    }
}

pub fn delete(persist_id: &str) {
    let Some(dir) = scrollback_dir() else { return };
    delete_in(&dir, persist_id);
}

/// GUI 부팅의 GC 진입점. headless에서는 gc_orphans_in을 직접 사용한다.
#[cfg(feature = "gui")]
pub fn gc_orphans(known: &HashSet<String>) {
    let Some(dir) = scrollback_dir() else { return };
    gc_orphans_in(&dir, known);
}

/// 설정 화면의 "scrollback 전부 지우기". GUI 전용 입력이다.
#[cfg(feature = "gui")]
pub fn clear_all() {
    tasty_utils::loop_thread::assert_may_wait("stored scrollback cleanup");
    gc_orphans(&HashSet::new());
}

/// Generate a fresh persist_id. 16-byte random value as lowercase hex.
pub fn new_persist_id() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    let mut s = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        write!(s, "{b:02x}").expect("formatting a byte into String cannot fail");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시험용 저장 파일. 내용은 해석하지 않으므로 형식을 맞추지 않는다.
    fn write(dir: &Path, id: &str) -> PathBuf {
        let path = file_path_in(dir, id).expect("valid id");
        fs::write(&path, b"capture").expect("write");
        path
    }

    #[test]
    fn delete_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = new_persist_id();
        let path = write(dir.path(), &id);
        delete_in(dir.path(), &id);
        delete_in(dir.path(), &id);
        assert!(!path.exists());
    }

    #[test]
    fn gc_orphans_removes_unknown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let keep = new_persist_id();
        let kept = write(dir.path(), &keep);
        let dropped = write(dir.path(), &new_persist_id());

        gc_orphans_in(dir.path(), &HashSet::from([keep]));

        assert!(kept.exists());
        assert!(!dropped.exists());
    }

    #[test]
    fn clear_all_removes_everything() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = write(dir.path(), &new_persist_id());
        let b = write(dir.path(), &new_persist_id());
        gc_orphans_in(dir.path(), &HashSet::new());
        assert!(!a.exists());
        assert!(!b.exists());
    }

    #[test]
    fn reading_tells_a_missing_file_from_an_invalid_id() {
        let home = tempfile::tempdir().expect("tempdir");
        let dir = home.path().join_local(SUBDIR);
        fs::create_dir_all(&dir).expect("mkdir");
        let id = new_persist_id();
        write(&dir, &id);
        assert_eq!(
            read_bytes_from_home(home.path(), &id).expect("read"),
            Some(b"capture".to_vec())
        );
        assert_eq!(
            read_bytes_from_home(home.path(), "nonexistent").expect("read"),
            None
        );
        for invalid in ["", "../escape", "with.dot"] {
            assert!(read_bytes_from_home(home.path(), invalid).is_err());
        }
    }
}
