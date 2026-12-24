//! Explorer와 로컬·원격 파일 선택기가 공유하는 디렉터리 조회·정렬·표시 함수.

#[cfg(feature = "gui")]
pub(crate) mod find_query;
#[cfg(feature = "gui")]
mod os_hidden;

use std::path::Path;
#[cfg(feature = "gui")]
use std::path::PathBuf;
use std::time::SystemTime;

use tasty_model::{SortColumn, SortDir};

use crate::core::file_kind::{FileKind, file_kind};

/// `Default` 는 OS 에서 읽지 않은 항목(`..` 행·원격 응답·시험 견본)을 만들 때 나머지 칸을 채운다.
#[derive(Clone, Debug, Default)]
pub(crate) struct DirEntryInfo {
    /// 원격 응답에는 없다. client가 조회 경로와 name으로 만들며 GUI에서만 사용한다.
    #[cfg(feature = "gui")]
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    /// metadata의 바이트 길이. 디렉터리도 OS가 돌려준 길이를 보관하며 metadata를 못 읽으면 0이다.
    pub(crate) size: u64,
    pub(crate) modified: Option<SystemTime>,
    /// 소문자 확장자. 디렉터리이거나 확장자가 없으면 비어 있다.
    pub(crate) ext: String,
    /// 항목이 심볼릭 링크인가. 원격 항목은 server 가 `list_dir_result` 에 실은 값이고, 싣지 않는 옛 server 면 `NotALink`다.
    /// headless server 도 원격 client 에 보내야 하므로 GUI 조합에 두지 않는다.
    pub(crate) link: EntryLink,
    /// OS 가 숨김으로 표시했는가(Windows 숨김 속성, macOS `UF_HIDDEN`). 이름 앞 점 규칙은 담지 않는다.
    /// 원격 항목은 server 가 `list_dir_result` 에 실은 값이고, 싣지 않는 옛 server 면 거짓이다.
    /// 읽는 쪽이 GUI 의 탐색기뿐이라 `path` 처럼 GUI 에서만 둔다.
    #[cfg(feature = "gui")]
    pub(crate) os_hidden: bool,
    /// 수정 시각을 유지한 교체를 가르는 OS 값. 로컬 Unix 만 채우고 Windows·원격·`..` 행은 `None` 이다.
    #[cfg(feature = "gui")]
    pub(crate) change: Option<ChangeStamp>,
}

/// Unix 의 inode 와 상태 변경 시각(ctime). 목록이 이미 읽은 metadata 에 들어 있어 추가 조회가 없다.
/// ctime 은 내용을 쓰거나 이름을 바꾸면 OS 가 현재 시각으로 올리며 `touch -r`·`cp -p` 로 되돌릴 수 없다.
/// Windows 는 std 가 변경 시각과 파일 ID 를 안정 API 로 주지 않아(파일을 따로 열어야 한다) 담지 않는다.
#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ChangeStamp {
    ino: u64,
    ctime: i64,
    ctime_nsec: i64,
}

#[cfg(feature = "gui")]
impl ChangeStamp {
    #[cfg(unix)]
    fn of(meta: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            ino: meta.ino(),
            ctime: meta.ctime(),
            ctime_nsec: meta.ctime_nsec(),
        })
    }

    #[cfg(not(unix))]
    fn of(_meta: &std::fs::Metadata) -> Option<Self> {
        None
    }
}

/// 썸네일·미리보기 캐시가 같은 내용으로 보는 값: 수정 시각 · 크기 · (Unix) inode·ctime.
/// 이것이 모두 같은 교체는 구분하지 못한다(Windows 에서 크기도 시각도 같은 교체 등).
#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ContentKey {
    modified: Option<SystemTime>,
    size: u64,
    change: Option<ChangeStamp>,
}

#[cfg(feature = "gui")]
impl DirEntryInfo {
    /// 목록과 하위 검색이 공유하는 숨김 판정. 링크는 항목 자신의 OS 표시를 쓴다.
    pub(crate) fn is_hidden(&self) -> bool {
        self.os_hidden || (self.name.starts_with('.') && self.name != "..")
    }

    pub(crate) fn content_key(&self) -> ContentKey {
        ContentKey {
            modified: self.modified,
            size: self.size,
            change: self.change,
        }
    }
}

/// 목록 항목의 링크 상태. 링크는 `path`(링크 자신의 경로)로 탐색하고 조작한다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EntryLink {
    #[default]
    NotALink,
    /// 대상이 있다. 종류·크기·수정 시각은 대상의 값이다.
    Valid,
    /// 대상이 없다. 폴더로 보지 않으며 크기·수정 시각은 링크 자신의 값이다.
    Broken,
}

/// 숨김 파일도 포함한다. 개별 항목 읽기 오류는 건너뛰고 metadata 오류는 기본값으로 처리한다.
/// `DirEntry::metadata`는 링크를 따라가지 않으므로 링크는 대상의 metadata로 종류를 정한다.
pub(crate) fn read_dir_entries(dir: &Path) -> std::io::Result<Vec<DirEntryInfo>> {
    read_dir_entries_while(dir, || true)
}

/// 파일 선택 창이 보일 폴더 하나.
#[cfg(feature = "gui")]
#[derive(Debug, Default)]
pub(crate) struct FolderListing {
    pub(crate) entries: Vec<DirEntryInfo>,
    /// 이 폴더의 디스크는 대소문자만 다른 이름을 같은 파일로 본다.
    pub(crate) folds_case: bool,
}

#[cfg(feature = "gui")]
pub(crate) fn read_folder(dir: &Path) -> std::io::Result<FolderListing> {
    let entries = read_dir_entries(dir)?;
    let folds_case = folds_case(dir, &entries);
    Ok(FolderListing {
        entries,
        folds_case,
    })
}

/// 있는 이름의 대소문자를 바꾼 이름으로도 파일을 찾는지 본다. 영문자가 든 이름이 없으면 알 수 없어 거짓이다.
#[cfg(feature = "gui")]
fn folds_case(dir: &Path, entries: &[DirEntryInfo]) -> bool {
    use tasty_utils::local_path::LocalPathExt as _;
    let swapped = |name: &str| -> String {
        name.chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect()
    };
    entries
        .iter()
        .map(|entry| (entry, swapped(&entry.name)))
        .find(|(entry, other)| {
            *other != entry.name && !entries.iter().any(|entry| entry.name == *other)
        })
        .is_some_and(|(_, other)| std::fs::symlink_metadata(dir.join_local(other)).is_ok())
}

/// 항목 사이에 취소 여부를 확인한다. 이미 실행 중인 OS 조회 자체는 중단할 수 없다.
pub(crate) fn read_dir_entries_while(
    dir: &Path,
    mut keep_reading: impl FnMut() -> bool,
) -> std::io::Result<Vec<DirEntryInfo>> {
    tasty_utils::loop_thread::assert_may_wait("folder listing");
    let started = tracing::enabled!(target: "tasty::explorer::perf", tracing::Level::TRACE)
        .then(std::time::Instant::now);
    let mut out = Vec::new();
    let mut entries = std::fs::read_dir(dir)?;
    while keep_reading() {
        let Some(entry) = entries.next() else { break };
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
        // 링크면 대상의 metadata를 먼저 읽고, 대상이 없으면 링크 자신의 값을 쓴다.
        let target = is_link.then(|| std::fs::metadata(&path).ok());
        let link = match &target {
            None => EntryLink::NotALink,
            Some(Some(_)) => EntryLink::Valid,
            Some(None) => EntryLink::Broken,
        };
        let meta = match target {
            Some(Some(target)) => Some(target),
            _ => entry.metadata().ok(),
        };
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        #[cfg(feature = "gui")]
        let change = meta.as_ref().and_then(ChangeStamp::of);
        let ext = if is_dir {
            String::new()
        } else {
            path.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_lowercase())
                .unwrap_or_default()
        };
        // 대상이 있는 링크의 `meta` 는 대상의 값이라 OS 표시는 링크 자신에게서 따로 읽는다.
        #[cfg(feature = "gui")]
        let os_hidden =
            os_hidden::is_os_hidden(&entry, meta.as_ref().filter(|_| link != EntryLink::Valid));
        out.push(DirEntryInfo {
            #[cfg(feature = "gui")]
            path,
            name,
            is_dir,
            size,
            modified,
            ext,
            link,
            #[cfg(feature = "gui")]
            os_hidden,
            #[cfg(feature = "gui")]
            change,
        });
    }
    if let Some(started) = started {
        tracing::trace!(target: "tasty::explorer::perf", entries = out.len(),
            elapsed_ms = started.elapsed().as_secs_f64() * 1000.0, "directory_read");
    }
    Ok(out)
}

/// 정렬 방향과 무관하게 디렉터리를 먼저 두고 선택한 컬럼으로 정렬한다.
pub(crate) fn sort_entries(entries: &mut [DirEntryInfo], col: SortColumn, dir: SortDir) {
    entries.sort_by(|a, b| compare_entries(a, b, col, dir));
}

/// `sort_entries` 의 순서. 이미 정렬한 목록에 항목을 끼워 넣을 자리를 찾을 때도 쓴다.
pub(crate) fn compare_entries(
    a: &DirEntryInfo,
    b: &DirEntryInfo,
    col: SortColumn,
    dir: SortDir,
) -> std::cmp::Ordering {
    if a.is_dir != b.is_dir {
        return b.is_dir.cmp(&a.is_dir);
    }
    let ord = match col {
        SortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        SortColumn::Size => a.size.cmp(&b.size),
        SortColumn::Modified => a.modified.cmp(&b.modified),
        SortColumn::Type => type_key(a)
            .cmp(&type_key(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
    };
    match dir {
        SortDir::Asc => ord,
        SortDir::Desc => ord.reverse(),
    }
}

/// Type 정렬 키. Type 열에 보이는 낱말과 같은 묶음이 붙어 있도록 링크 여부, 종류, 확장자 순으로 묶는다.
/// 번역문이 아니라 분류의 선언 순서라 언어와 무관하다.
fn type_key(e: &DirEntryInfo) -> (u8, FileKind, &str) {
    let link = match e.link {
        EntryLink::NotALink => 0,
        EntryLink::Valid => 1,
        EntryLink::Broken => 2,
    };
    (link, file_kind(&e.ext), &e.ext)
}

/// 수정 시각이 이 컴퓨터의 시간대에서 속한 날짜를 `YYYY-MM-DD` 로 표시한다.
/// 값이 없거나 표현할 수 없는 시각이면 대시를 쓴다.
#[cfg(feature = "gui")]
pub(crate) fn format_modified(m: Option<SystemTime>) -> String {
    modified_date_in(m, crate::clock::local_zone)
}

/// `zone` 이 돌려주는 시간대의 날짜를 쓴다. 대시를 쓰는 입력에서는 `zone` 을 부르지 않는다.
#[cfg(feature = "gui")]
fn modified_date_in(m: Option<SystemTime>, zone: impl FnOnce() -> jiff::tz::TimeZone) -> String {
    m.and_then(|t| crate::clock::system_time_date(t, zone))
        .unwrap_or_else(|| "—".to_string())
}

/// 1024 단위로 파일 크기를 표시한다. 디렉터리는 대시다.
#[cfg(any(feature = "gui", test))]
pub(crate) fn human_size(is_dir: bool, size: u64) -> String {
    if is_dir {
        return "—".to_string();
    }
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut s = size as f64;
    let mut u = 0;
    while s >= 1024.0 && u < UNITS.len() - 1 {
        s /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{} {}", size, UNITS[0])
    } else {
        format!("{:.1} {}", s, UNITS[u])
    }
}

/// 세 자리마다 쉼표를 넣는다.
#[cfg(any(feature = "gui", test))]
pub(crate) fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
// 테스트 임시 파일의 삭제 실패는 무시한다.
#[allow(clippy::let_underscore_must_use)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn digits_are_grouped_by_three() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(499_712), "499,712");
        assert_eq!(group_digits(1_204_000), "1,204,000");
    }

    #[cfg(feature = "gui")]
    fn at_unix(seconds: u64) -> SystemTime {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)
    }

    #[cfg(feature = "gui")]
    fn hours(offset: i8) -> jiff::tz::TimeZone {
        jiff::tz::TimeZone::fixed(jiff::tz::Offset::constant(offset))
    }

    #[cfg(feature = "gui")]
    #[test]
    fn the_modified_date_is_the_date_in_the_given_zone() {
        // 2026-11-17T15:30:00Z. UTC보다 9시간 앞선 곳에서는 다음 날이다.
        let evening = Some(at_unix(1_794_929_400));
        assert_eq!(modified_date_in(evening, || hours(9)), "2026-11-18");
        assert_eq!(modified_date_in(evening, || hours(0)), "2026-11-17");
        // 2026-11-18T01:02:03Z. UTC보다 5시간 늦은 곳에서는 전날이다.
        let night = Some(at_unix(1_794_963_723));
        assert_eq!(modified_date_in(night, || hours(-5)), "2026-11-17");
        assert_eq!(modified_date_in(night, || hours(0)), "2026-11-18");
    }

    /// epoch 이전 수정 시각도 날짜로 쓴다. 견본은 Windows FILETIME 0(1601-01-01T00:00:00Z)이다.
    #[cfg(feature = "gui")]
    #[test]
    fn a_modified_time_before_the_epoch_is_written_as_a_date() {
        let filetime_zero = std::time::UNIX_EPOCH - std::time::Duration::from_secs(11_644_473_600);
        assert_eq!(
            modified_date_in(Some(filetime_zero), || hours(0)),
            "1601-01-01"
        );
        assert_eq!(
            modified_date_in(Some(filetime_zero), || hours(-5)),
            "1600-12-31"
        );
        let just_before = std::time::UNIX_EPOCH - std::time::Duration::from_secs(1);
        assert_eq!(
            modified_date_in(Some(just_before), || hours(0)),
            "1969-12-31"
        );
        assert_eq!(
            modified_date_in(Some(just_before), || hours(9)),
            "1970-01-01"
        );
    }

    /// 시각 라이브러리가 받는 마지막 초는 9999-12-30T22:00:00Z이고 그 뒤는 대시다.
    #[cfg(feature = "gui")]
    #[test]
    fn a_modified_time_past_the_representable_range_is_a_dash() {
        let last = 253_402_207_200;
        assert_eq!(
            modified_date_in(Some(at_unix(last)), || hours(0)),
            "9999-12-30"
        );
        assert_eq!(
            modified_date_in(Some(at_unix(last)), || hours(9)),
            "9999-12-31"
        );
        assert_eq!(modified_date_in(Some(at_unix(last + 1)), || hours(0)), "—");
        // 9999-12-31T00:00:00Z와 10000-01-01T00:00:00Z
        assert_eq!(
            modified_date_in(Some(at_unix(253_402_214_400)), || hours(0)),
            "—"
        );
        assert_eq!(
            modified_date_in(Some(at_unix(253_402_300_800)), || hours(0)),
            "—"
        );
    }

    #[cfg(feature = "gui")]
    #[test]
    fn the_zone_is_asked_for_only_when_there_is_a_date_to_write() {
        let asked = std::cell::Cell::new(0);
        let zone = || {
            asked.set(asked.get() + 1);
            hours(9)
        };
        assert_eq!(modified_date_in(None, zone), "—");
        assert_eq!(modified_date_in(Some(at_unix(253_402_207_201)), zone), "—");
        assert_eq!(asked.get(), 0);
        assert_eq!(
            modified_date_in(Some(at_unix(1_794_929_400)), zone),
            "2026-11-18"
        );
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn human_size_units() {
        assert_eq!(human_size(true, 999), "—");
        assert_eq!(human_size(false, 512), "512 B");
        assert_eq!(human_size(false, 4096), "4.0 KB");
    }

    #[test]
    fn sort_dirs_first() {
        let mut v = vec![
            DirEntryInfo {
                #[cfg(feature = "gui")]
                path: "/z".into(),
                name: "z".into(),
                size: 1,
                ..Default::default()
            },
            DirEntryInfo {
                #[cfg(feature = "gui")]
                path: "/a".into(),
                name: "a".into(),
                is_dir: true,
                ..Default::default()
            },
        ];
        sort_entries(&mut v, SortColumn::Name, SortDir::Asc);
        assert!(v[0].is_dir);
    }

    fn file(name: &str) -> DirEntryInfo {
        DirEntryInfo {
            #[cfg(feature = "gui")]
            path: name.into(),
            name: name.into(),
            ext: name
                .rsplit_once('.')
                .map_or(String::new(), |(_, e)| e.into()),
            ..Default::default()
        }
    }

    fn names(v: &[DirEntryInfo]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn type_sort_keeps_one_kind_together() {
        let mut v: Vec<_> = ["d.rs", "c.zip", "b.html", "a.gz", "e.yml", "f.yaml"]
            .into_iter()
            .map(file)
            .collect();
        sort_entries(&mut v, SortColumn::Type, SortDir::Asc);
        assert_eq!(
            names(&v),
            ["a.gz", "c.zip", "b.html", "f.yaml", "e.yml", "d.rs"]
        );
    }

    #[cfg(feature = "gui")]
    #[test]
    fn type_sort_puts_links_after_plain_files() {
        let mut link = file("a.md");
        link.link = EntryLink::Valid;
        let mut broken = file("b.md");
        broken.link = EntryLink::Broken;
        let mut v = vec![broken, link, file("z.md"), file("y.rs")];
        sort_entries(&mut v, SortColumn::Type, SortDir::Asc);
        assert_eq!(names(&v), ["z.md", "y.rs", "a.md", "b.md"]);
    }

    #[test]
    fn read_dir_entries_lists_files_and_dirs() {
        let scratch = tempfile::Builder::new()
            .prefix("tasty_fs_list_test_")
            .tempdir()
            .expect("temp dir");
        let tmp = scratch.path().to_path_buf();
        std::fs::create_dir_all(tmp.join_local("sub")).unwrap();
        std::fs::write(tmp.join_local("a.txt"), b"hello").unwrap();
        let mut entries = read_dir_entries(&tmp).unwrap();
        sort_entries(&mut entries, SortColumn::Name, SortDir::Asc);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir);
        assert_eq!(entries[0].name, "sub");
        assert!(!entries[1].is_dir);
        assert_eq!(entries[1].name, "a.txt");
        assert_eq!(entries[1].size, 5);
        assert_eq!(entries[1].ext, "txt");
    }

    #[cfg(unix)]
    #[test]
    fn links_take_their_kind_from_the_target_and_a_broken_link_is_not_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir(d.join_local("real")).unwrap();
        std::fs::write(d.join_local("file.md"), b"hello").unwrap();
        std::os::unix::fs::symlink(d.join_local("real"), d.join_local("dir_link")).unwrap();
        std::os::unix::fs::symlink(d.join_local("file.md"), d.join_local("file_link.md")).unwrap();
        std::os::unix::fs::symlink(d.join_local("gone"), d.join_local("broken")).unwrap();
        let entries = read_dir_entries(d).unwrap();
        let find = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
        assert!(find("dir_link").is_dir);
        assert_eq!(find("dir_link").link, EntryLink::Valid);
        assert!(!find("file_link.md").is_dir);
        assert_eq!(find("file_link.md").size, 5);
        assert_eq!(find("file_link.md").link, EntryLink::Valid);
        assert!(!find("broken").is_dir);
        assert_eq!(find("broken").link, EntryLink::Broken);
        assert!(find("real").is_dir);
        assert_eq!(find("real").link, EntryLink::NotALink);
    }

    /// `body` 를 쓰고 수정 시각을 `at` 초(UNIX)로 되돌린 뒤 목록이 읽은 항목을 돌려준다.
    #[cfg(feature = "gui")]
    fn write_at(path: &Path, body: &[u8], at: u64) -> DirEntryInfo {
        std::fs::write(path, body).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at))
            .unwrap();
        drop(file);
        read_dir_entries(path.parent().unwrap())
            .unwrap()
            .into_iter()
            .find(|e| e.path == path)
            .unwrap()
    }

    #[cfg(feature = "gui")]
    #[test]
    fn the_content_key_tells_a_new_size_at_the_same_modified_time() {
        let at = Some(SystemTime::UNIX_EPOCH);
        let old = DirEntryInfo {
            size: 10,
            modified: at,
            ..Default::default()
        };
        let new = DirEntryInfo {
            size: 11,
            modified: at,
            ..Default::default()
        };
        assert_ne!(old.content_key(), new.content_key());
        assert_eq!(old.content_key(), old.clone().content_key());
    }

    #[cfg(feature = "gui")]
    #[test]
    fn listing_an_untouched_file_again_keeps_its_content_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("a.txt");
        let first = write_at(&path, b"same", 1_000_000);
        let again = read_dir_entries(dir.path()).unwrap().remove(0);
        assert_eq!(first.content_key(), again.content_key());
    }

    /// 크기와 수정 시각을 되돌린 다시 쓰기도 ctime 이 올라 다른 내용으로 본다. ctime 은 커널의 거친
    /// 시계로 매겨지므로 같은 틱 안의 두 쓰기를 피하려고 잠깐 기다린다.
    #[cfg(all(feature = "gui", unix))]
    #[test]
    fn a_rewrite_with_the_same_size_and_modified_time_gets_a_new_key_on_unix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join_local("a.txt");
        let old = write_at(&path, b"aaaa", 1_000_000);
        tasty_utils::time::sleep(std::time::Duration::from_millis(50));
        let new = write_at(&path, b"bbbb", 1_000_000);
        assert_eq!((old.size, old.modified), (new.size, new.modified));
        assert!(old.change.is_some());
        assert_ne!(old.content_key(), new.content_key());
    }
}

#[cfg(test)]
mod cancellation_tests {
    use tasty_utils::local_path::LocalPathExt as _;
    #[test]
    fn a_cancelled_directory_scan_checks_before_reading_the_next_entry() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..100 {
            std::fs::write(dir.path().join_local(format!("item{i}")), b"").unwrap();
        }
        let mut checked = 0;
        let entries = super::read_dir_entries_while(dir.path(), || {
            checked += 1;
            checked <= 7
        })
        .unwrap();
        assert_eq!(entries.len(), 7);
        assert_eq!(checked, 8);
        let entries = super::read_dir_entries_while(dir.path(), || false).unwrap();
        assert!(entries.is_empty());
    }
}

#[cfg(test)]
#[path = "fs_list/tests/perf_tests.rs"]
mod perf_tests;
