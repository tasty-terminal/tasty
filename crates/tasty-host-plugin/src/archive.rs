//! 받은 플러그인 아카이브(tar.gz)를 임시 폴더에 푼다.
//!
//! 결과는 매니페스트가 바로 든 폴더라 폴더 설치 입구에 그대로 넘길 수 있다. 푸는 일만 하고
//! 설치·승인·버전 판정은 하지 않는다. `tar`의 풀기 함수는 링크와 소유자까지 되살리므로 쓰지 않고,
//! 일반 파일과 디렉터리만 직접 만든다.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use tasty_utils::local_path::LocalPathExt as _;
use tempfile::TempDir;

const MANIFEST: &str = "tasty-plugin.toml";
const MAX_DEPTH: usize = 16;
/// 항목마다 붙는 tar 헤더·패딩·긴 이름 기록에 주는 여유.
const ENTRY_OVERHEAD: u64 = 2048;
/// 끝 표시와 블록 맞춤에 주는 여유.
const TRAILER_OVERHEAD: u64 = 64 * 1024;

/// 아카이브 하나에서 받아들이는 양.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// 파일과 디렉터리를 합친 항목 수.
    pub max_entries: usize,
    /// 푼 파일 내용의 합계.
    pub max_unpacked_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 4096,
            max_unpacked_bytes: 256 * 1024 * 1024,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UnpackError {
    #[error("could not unpack the plugin archive: {0}")]
    Io(#[from] io::Error),
    #[error("the plugin archive has an unsafe path: {0:?}")]
    UnsafePath(String),
    /// 링크·장치처럼 일반 파일도 디렉터리도 아닌 항목.
    #[error("the plugin archive has an unsupported entry: {0:?}")]
    UnsupportedEntry(String),
    #[error("the plugin archive has more than {0} entries")]
    TooManyEntries(usize),
    #[error("the plugin archive unpacks to more than {0} bytes")]
    TooLarge(u64),
    #[error("the plugin archive has an unexpected layout: {0}")]
    Layout(String),
}

/// 푼 플러그인. 버리면 임시 폴더도 지워진다.
#[derive(Debug)]
pub struct UnpackedPlugin {
    root: TempDir,
    id: String,
}

impl UnpackedPlugin {
    /// 매니페스트가 바로 든 폴더.
    pub fn dir(&self) -> PathBuf {
        self.root.path().join_local(&self.id)
    }
}

/// `reader`의 tar.gz를 `parent` 아래 새 임시 폴더에 푼다. 최상위는 `expected_id` 폴더 하나여야
/// 하고, `expected_id`는 경로 조각 하나로 쓸 수 있는 이름이어야 한다. 실패하면 푼 것을 남기지
/// 않는다. `parent`에는 Tasty 홈을 넘긴다. 시스템 임시 폴더는 설치할 자리와 다른 디스크이거나
/// 메모리일 수 있다.
pub fn unpack(
    reader: impl Read,
    parent: &Path,
    expected_id: &str,
    limits: &Limits,
) -> Result<UnpackedPlugin, UnpackError> {
    tasty_utils::loop_thread::assert_may_wait("plugin unpack");
    // 구분자나 `..`이 든 id는 임시 폴더 밖의 매니페스트를 이번에 푼 것으로 보이게 한다.
    if safe_parts(expected_id, false)?.len() != 1 {
        return Err(UnpackError::UnsafePath(expected_id.to_owned()));
    }
    let root = tempfile::Builder::new()
        .prefix("plugin-unpack-")
        .tempdir_in(parent)?;
    let exceeded = Rc::new(Cell::new(false));
    let bounded = Bounded {
        inner: flate2::read::GzDecoder::new(reader),
        left: stream_limit(limits),
        exceeded: Rc::clone(&exceeded),
    };
    write_entries(bounded, root.path(), expected_id, limits).map_err(|error| {
        // tar가 읽기 오류를 감싸므로 상한에 걸렸는지는 표시로 가린다.
        if exceeded.get() {
            UnpackError::TooLarge(limits.max_unpacked_bytes)
        } else {
            error
        }
    })?;
    let unpacked = UnpackedPlugin {
        root,
        id: expected_id.to_owned(),
    };
    match fs::symlink_metadata(unpacked.dir().join_local(MANIFEST)) {
        Ok(metadata) if metadata.is_file() => Ok(unpacked),
        Ok(_) => Err(UnpackError::Layout(format!("{MANIFEST} is not a file"))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(UnpackError::Layout(format!("{MANIFEST} is missing")))
        }
        Err(error) => Err(error.into()),
    }
}

fn stream_limit(limits: &Limits) -> u64 {
    u64::try_from(limits.max_entries)
        .unwrap_or(u64::MAX)
        .saturating_mul(ENTRY_OVERHEAD)
        .saturating_add(TRAILER_OVERHEAD)
        .saturating_add(limits.max_unpacked_bytes)
}

fn write_entries(
    stream: impl Read,
    root: &Path,
    expected_id: &str,
    limits: &Limits,
) -> Result<(), UnpackError> {
    let mut archive = tar::Archive::new(stream);
    let mut count = 0;
    let mut left = limits.max_unpacked_bytes;
    let mut spellings = HashMap::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        count += 1;
        if count > limits.max_entries {
            return Err(UnpackError::TooManyEntries(limits.max_entries));
        }
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(|error| {
            UnpackError::UnsafePath(String::from_utf8_lossy(error.as_bytes()).into_owned())
        })?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(UnpackError::UnsupportedEntry(name));
        }
        let parts = safe_parts(&name, kind.is_dir())?;
        if parts[0] != expected_id {
            return Err(UnpackError::Layout(format!(
                "{name:?} is outside the {expected_id:?} folder"
            )));
        }
        let path = parts
            .iter()
            .fold(root.to_owned(), |path, part| path.join_local(part));
        if kind.is_dir() {
            fs::create_dir_all(&path)?;
            check_spelling(&mut spellings, &parts)?;
            continue;
        }
        if parts.len() == 1 {
            return Err(UnpackError::Layout(format!("{name:?} is not a folder")));
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let executable = entry.header().mode()? & 0o111 != 0;
        let mut file = create(&path, &name)?;
        check_spelling(&mut spellings, &parts)?;
        left = copy_within(&mut entry, &mut file, left)?
            .ok_or(UnpackError::TooLarge(limits.max_unpacked_bytes))?;
        set_mode(&file, executable)?;
    }
    // tar의 끝 표시 뒤까지 읽어야 gzip의 체크섬이 확인된다.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    Ok(())
}

/// 어느 OS에서 풀어도 같은 자리를 가리키는 상대 경로만 조각으로 나눈다. ASCII 밖의 글자는 파일
/// 시스템마다 같은 이름으로 보는 기준이 달라 같은 아카이브가 OS에 따라 폴더 하나로 합쳐지거나
/// 둘로 갈리므로 ASCII 이름만 받는다.
fn safe_parts(name: &str, is_dir: bool) -> Result<Vec<&str>, UnpackError> {
    let trimmed = if is_dir {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    let parts: Vec<&str> = trimmed.split('/').collect();
    // 끝의 점과 공백은 Windows가 떼어 다른 이름이 된다. `.`과 `..`도 여기서 걸린다.
    let safe = parts.len() <= MAX_DEPTH
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.is_ascii()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| matches!(c, '\\' | ':') || c.is_control())
        });
    if safe {
        Ok(parts)
    } else {
        Err(UnpackError::UnsafePath(name.to_owned()))
    }
}

/// 대소문자만 다른 경로가 앞서 나왔으면 거절한다. 파일 시스템에 따라 하나로 합쳐지거나 둘로
/// 갈리므로 어느 OS에서나 받지 않는다. [`safe_parts`]가 ASCII 이름만 남겨 두어 ASCII 소문자 비교가
/// 모든 파일 시스템의 대소문자 무시 비교와 같다. `seen`은 소문자로 바꾼 앞부분마다 처음 나온 철자다.
/// 만든 뒤에 불러야 파일 시스템이 받지 않는 긴 이름을 여기 쌓지 않는다.
fn check_spelling(seen: &mut HashMap<String, String>, parts: &[&str]) -> Result<(), UnpackError> {
    for end in 1..=parts.len() {
        let path = parts[..end].join("/");
        let first = seen
            .entry(path.to_ascii_lowercase())
            .or_insert_with(|| path.clone());
        if *first != path {
            return Err(UnpackError::Layout(format!(
                "{path:?} and {first:?} differ only in case"
            )));
        }
    }
    Ok(())
}

/// 이미 있는 이름이면 실패한다. 같은 철자의 파일이 두 번 나오는 것을 여기서 막는다. 대소문자만
/// 다른 이름은 [`check_spelling`]이 거절하고, 대소문자를 가리지 않는 파일 시스템에서는 여기서
/// 먼저 걸리기도 한다.
fn create(path: &Path, name: &str) -> Result<File, UnpackError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => {
                UnpackError::Layout(format!("{name:?} appears more than once"))
            }
            _ => error.into(),
        })
}

/// 실제로 쓴 바이트를 세어 남은 양을 돌려준다. `left`를 넘으면 `None`이다.
fn copy_within(from: &mut impl Read, to: &mut File, mut left: u64) -> io::Result<Option<u64>> {
    let mut buffer = [0u8; 16384];
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            return Ok(Some(left));
        }
        let Some(rest) = left.checked_sub(read as u64) else {
            return Ok(None);
        };
        left = rest;
        to.write_all(&buffer[..read])?;
    }
}

/// 실행 비트만 옮긴다. 소유자·setuid·시각은 아카이브의 값을 쓰지 않는다.
#[cfg(unix)]
fn set_mode(file: &File, executable: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    file.set_permissions(fs::Permissions::from_mode(if executable {
        0o755
    } else {
        0o644
    }))
}

#[cfg(not(unix))]
fn set_mode(_file: &File, _executable: bool) -> io::Result<()> {
    Ok(())
}

/// 압축을 푼 흐름의 길이를 제한한다. 헤더만 끝없이 이어지는 압축 폭탄도 여기서 멈춘다.
struct Bounded<R> {
    inner: R,
    left: u64,
    exceeded: Rc<Cell<bool>>,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        match self.left.checked_sub(read as u64) {
            Some(left) => {
                self.left = left;
                Ok(read)
            }
            None => {
                self.exceeded.set(true);
                Err(io::Error::other("the unpacked stream is too large"))
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/archive_tests.rs"]
mod tests;
