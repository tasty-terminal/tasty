//! Tasty 홈의 themes 디렉터리에서 TOML 파일을 읽어 목록을 캐시한다.
//! 파일명이 테마 ID이며 읽기·파싱에 실패한 항목은 경고 후 건너뛴다.

use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};

use crate::file::ThemeFile;
use crate::store::{ThemeStoreError, themes_dir};

/// 스캔 결과 한 항목.
#[derive(Debug, Clone)]
pub struct ThemeEntry {
    /// 파일명 stem.
    pub id: String,
    /// 사용자에게 표시할 이름. 파일에 `label` 이 있으면 그 값, 없으면 `id`.
    pub label: String,
    /// 파싱된 파일 (필드 일부만 채워질 수 있음).
    pub file: ThemeFile,
}

/// 첫 조회 때 채우는 캐시. rescan으로 명시적으로 갱신한다.
static CACHE: OnceLock<Mutex<Vec<ThemeEntry>>> = OnceLock::new();

fn cache() -> &'static Mutex<Vec<ThemeEntry>> {
    CACHE.get_or_init(|| {
        let entries = themes_dir().and_then(|dir| do_scan(&dir));
        Mutex::new(entries.unwrap_or_default())
    })
}

/// 목록 복제·교체 중 poison이 발생하면 값을 복구하고 최초 한 번 로그를 남긴다.
pub(crate) const CACHE_WHAT: &str = "the theme scan cache";
pub(crate) static CACHE_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

/// 디스크에서 다시 스캔하여 캐시 갱신. 테마 파일을 모두 읽으므로 메인 루프에서 부르지 않는다.
pub fn rescan() -> Result<Vec<ThemeEntry>, ThemeStoreError> {
    rescan_in(&themes_dir()?)
}

/// 테마 폴더를 이미 아는 스레드가 쓰는 [`rescan`].
pub fn rescan_in(dir: &std::path::Path) -> Result<Vec<ThemeEntry>, ThemeStoreError> {
    // 한 번에 하나만 훑는다. 먼저 시작한 훑기가 늦게 끝나 새 목록을 옛 목록으로 덮지 않게 한다.
    static SCANNING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _scanning = SCANNING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entries = do_scan(dir)?;
    let lock = cache();
    let mut guard =
        tasty_utils::poison::recover_mutex(lock.lock(), CACHE_WHAT, &CACHE_POISON_REPORTED);
    *guard = entries.clone();
    Ok(entries)
}

/// 현재 캐시된 테마 목록. 없으면 디스크 스캔하여 캐시한다.
pub fn scan_themes() -> Vec<ThemeEntry> {
    let lock = cache();
    let guard = tasty_utils::poison::recover_mutex(lock.lock(), CACHE_WHAT, &CACHE_POISON_REPORTED);
    guard.clone()
}

/// 캐시한 목록을 복제하지 않고 읽는다. `read` 안에서 이 모듈의 다른 함수를 부르지 않는다.
pub(crate) fn with_themes<R>(read: impl FnOnce(&[ThemeEntry]) -> R) -> R {
    let lock = cache();
    let guard = tasty_utils::poison::recover_mutex(lock.lock(), CACHE_WHAT, &CACHE_POISON_REPORTED);
    read(&guard)
}

#[allow(clippy::cognitive_complexity)] // complexity-exempt: 테마 디렉토리 스캔 — 확장자/스템/읽기/파싱 4단계 조기 continue 나열, tasty-presets::storage::scan_dir 와 동형 패턴.
fn do_scan(dir: &std::path::Path) -> Result<Vec<ThemeEntry>, ThemeStoreError> {
    let mut out = Vec::new();
    let read_dir = match fs::read_dir(dir) {
        Ok(it) => it,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e.into()),
    };
    for entry in read_dir {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!("themes dir entry read failed: {e}");
                continue;
            }
        };
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "toml") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            tracing::warn!("theme file has no valid stem: {}", path.display());
            continue;
        };
        let text = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("theme file read failed ({}): {e}", path.display());
                continue;
            }
        };
        let file = match ThemeFile::parse(&text) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("theme file parse failed ({}): {e}", path.display());
                continue;
            }
        };
        let label = file.label.clone().unwrap_or_else(|| stem.to_string());
        out.push(ThemeEntry {
            id: stem.to_string(),
            label,
            file,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
mod poison_tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// poison 뒤에도 캐시가 유지되고 복구 보고 플래그가 설정되는지 확인한다.
    #[test]
    fn a_poisoned_scan_cache_still_lists_and_says_so() {
        let before = scan_themes().len();

        let panicked = std::thread::spawn(|| {
            let _held = cache().lock().expect("not poisoned yet");
            panic!("poison the scan cache");
        })
        .join();
        assert!(panicked.is_err());
        assert!(
            cache().lock().is_err(),
            "the cache lock must be poisoned now"
        );

        assert_eq!(scan_themes().len(), before, "the cached list must survive");
        assert!(
            CACHE_POISON_REPORTED.load(Ordering::Relaxed),
            "the poison must have been reported once"
        );
    }
}
