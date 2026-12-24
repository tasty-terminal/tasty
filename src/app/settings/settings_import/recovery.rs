//! 여러 파일을 바꾸는 가져오기의 복구 기록과 되돌리기.
//!
//! 기록에는 바꿀 파일마다 이전 내용과 새 내용의 해시가 있다. 기록이 디스크에 온전히 남은 뒤에만 파일을 바꾸고,
//! 모두 바꾸면 기록을 지운다. 기록이 남아 있으면 끝나지 않은 가져오기이므로 이전 내용으로 되돌린다. 그때까지
//! 앱은 `config.toml`과 `plugins.toml`을 저장하지 않는다([`tasty_settings::import_record`]).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use tasty_settings::import_record::IMPORT_RECORD_FILE;
use tasty_utils::file_replace::{self, Access, NewFile, Options, WriteLock};
use tasty_utils::local_path::LocalPathExt as _;

use super::commit::OpenError;

const JOURNAL_VERSION: u32 = 1;

/// 가져오기가 바꾸는 파일. 경로 대신 자리를 적어 기록이 홈 밖의 파일을 가리킬 수 없게 한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Target {
    Config,
    Plugins,
    /// 새 테마의 id.
    Theme(String),
}

impl Target {
    pub(super) fn path(&self, home: &Path) -> PathBuf {
        match self {
            Self::Config => home.join_local(tasty_settings::CONFIG_FILE),
            Self::Plugins => home.join_local(tasty_host_plugin::registry_state::FILE_NAME),
            Self::Theme(id) => themes_dir(home).join_local(format!("{id}.toml")),
        }
    }

    pub(super) fn name(&self) -> String {
        match self {
            Self::Config => tasty_settings::CONFIG_FILE.to_owned(),
            Self::Plugins => tasty_host_plugin::registry_state::FILE_NAME.to_owned(),
            Self::Theme(id) => format!("themes/{id}.toml"),
        }
    }

    fn is_valid(&self) -> bool {
        match self {
            Self::Theme(id) => tasty_themes::new_id::is_usable_stem(id),
            Self::Config | Self::Plugins => true,
        }
    }
}

pub(super) fn themes_dir(home: &Path) -> PathBuf {
    home.join_local("themes")
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub(super) target: Target,
    /// 바꾸기 전 내용. 파일이 없었으면 `null`이라고 적는다. 필드가 빠진 기록은 읽지 않는다.
    #[serde(deserialize_with = "Option::deserialize")]
    pub(super) before: Option<String>,
    after_sha256: String,
}

impl Entry {
    pub(super) fn new(target: Target, before: Option<String>, after: &str) -> Self {
        Self {
            target,
            before,
            after_sha256: digest(after.as_bytes()),
        }
    }

    fn is_valid(&self) -> bool {
        let hash = &self.after_sha256;
        // 새 테마 파일의 자리는 언제나 비어 있었다.
        let known_before = match self.target {
            Target::Theme(_) => self.before.is_none(),
            Target::Config | Target::Plugins => true,
        };
        self.target.is_valid()
            && known_before
            && hash.len() == 64
            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    version: u32,
    /// 바꾸는 순서.
    files: Vec<Entry>,
    /// `files`를 적은 JSON의 해시. 값이 하나라도 달라진 기록으로 파일을 되돌리지 않게 한다.
    files_sha256: String,
}

impl Journal {
    pub(super) fn new(files: Vec<Entry>) -> Self {
        Self {
            version: JOURNAL_VERSION,
            files_sha256: files_digest(&files),
            files,
        }
    }

    /// 기록을 디스크에 남긴다. 연 뒤의 실패에는 경로가 없다.
    pub(super) fn write(
        &self,
        home: &Path,
        opened: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), OpenError> {
        let path = journal_path(home);
        // 앞선 기록은 이미 처리했다. 이전 설정 파일의 원문이 들어가므로 소유자만 읽게 만든다.
        let file = NewFile::open(&path, Access::Owner).map_err(OpenError::at(&path))?;
        opened()
            .and_then(|()| Ok(serde_json::to_vec(self)?))
            .and_then(|bytes| file.publish(&bytes))
            .and_then(|()| sync_folder(home))
            .map_err(OpenError::refused)
    }

    fn is_valid(&self) -> bool {
        self.version == JOURNAL_VERSION
            && self.files_sha256 == files_digest(&self.files)
            && self.files.iter().all(Entry::is_valid)
            && self.has_known_files()
    }

    /// 가져오기가 쓰는 조합인가. 새 테마, `plugins.toml`, `config.toml`의 순서이고 `config.toml`은 언제나 있다.
    fn has_known_files(&self) -> bool {
        let order = |entry: &Entry| match entry.target {
            Target::Theme(_) => 0,
            Target::Plugins => 1,
            Target::Config => 2,
        };
        self.files.iter().map(order).is_sorted_by(|a, b| a < b)
            && self.files.last().map(order) == Some(2)
    }
}

fn files_digest(files: &[Entry]) -> String {
    digest(&serde_json::to_vec(files).expect("record entries are plain strings"))
}

/// 되돌린 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Restored {
    /// 이전 내용으로 되돌린 파일.
    pub(crate) restored: Vec<String>,
    /// 가져오기 뒤에 다른 쪽이 고쳐서 그대로 둔 파일.
    pub(crate) kept: Vec<String>,
}

/// 남은 기록을 처리한 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum Recovery {
    /// 끝나지 않은 가져오기를 되돌렸다.
    RolledBack(Restored),
    /// 기록을 해석할 수 없어 파일을 바꾸지 않고 기록만 옮겼다.
    Damaged { backup: String },
    /// 되돌리지 못했다. 기록이 남아 다음에 다시 시도한다.
    Failed { error: String },
}

impl Recovery {
    pub(super) fn log(&self) {
        match self {
            Self::RolledBack(files) => tracing::warn!(
                restored = ?files.restored,
                kept = ?files.kept,
                "an unfinished settings import was rolled back"
            ),
            Self::Damaged { backup } => tracing::warn!(
                backup,
                "the settings import record could not be read and was moved aside; no file was changed"
            ),
            Self::Failed { error } => tracing::error!(
                error,
                "an unfinished settings import could not be rolled back; settings are not saved \
                 until a later start or import rolls it back"
            ),
        }
    }

    /// 이벤트로 보관할 때 드는 문자열의 크기.
    pub(crate) fn text_bytes(&self) -> usize {
        match self {
            Self::RolledBack(files) => files
                .restored
                .iter()
                .chain(&files.kept)
                .map(String::len)
                .sum(),
            Self::Damaged { backup } => backup.len(),
            Self::Failed { error } => error.len(),
        }
    }
}

/// 되돌린 결과를 메인 루프에 앱 이벤트로 보낸다.
pub(crate) type Announce = std::sync::Arc<dyn Fn(Recovery) + Send + Sync>;

/// 파일마다의 쓰기 잠금. 항상 `config.toml`, `plugins.toml`, 테마 폴더의 순서로 잡는다.
pub(super) struct FileLocks {
    locks: Vec<WriteLock>,
}

impl FileLocks {
    /// 호출자가 기록 파일의 잠금을 쥐고 있어야 한다. 링크 때문에 둘이 같은 파일이면 같은 잠금을 두 번 기다리게
    /// 되므로 아무것도 잡지 않고 거절한다.
    pub(super) fn acquire(home: &Path) -> Result<Self, OpenError> {
        refuse_shared_files(&Self::files(home))?;
        let locks = vec![
            lock_file(&Target::Config.path(home))?,
            lock_file(&Target::Plugins.path(home))?,
        ];
        Ok(Self { locks })
    }

    /// 테마 폴더의 잠금도 잡는다. 폴더가 없으면 만든다.
    pub(super) fn add_themes(&mut self, home: &Path) -> Result<(), OpenError> {
        let folder = themes_dir(home);
        std::fs::create_dir_all(&folder).map_err(OpenError::at(&folder))?;
        let record = tasty_hub::theme_folder_record(&folder);
        let mut files = Self::files(home);
        files.push(record.clone());
        refuse_shared_files(&files)?;
        let lock = tasty_hub::lock_theme_folder(&folder).map_err(OpenError::at(&record))?;
        self.locks.push(lock);
        Ok(())
    }

    fn files(home: &Path) -> Vec<PathBuf> {
        vec![
            journal_path(home),
            Target::Config.path(home),
            Target::Plugins.path(home),
        ]
    }
}

fn lock_file(path: &Path) -> Result<WriteLock, OpenError> {
    file_replace::lock(path).map_err(OpenError::at(path))
}

fn refuse_shared_files(files: &[PathBuf]) -> Result<(), OpenError> {
    let mut seen: Vec<(PathBuf, &Path)> = Vec::new();
    for file in files {
        let target = file_replace::lock_target(file).map_err(OpenError::at(file))?;
        if let Some((_, other)) = seen.iter().find(|(known, _)| *known == target) {
            return Err(OpenError::refused(io::Error::other(format!(
                "{} and {} are the same file",
                other.display(),
                file.display()
            ))));
        }
        seen.push((target, file));
    }
    Ok(())
}

/// 기록 파일의 잠금. 진행 중인 가져오기와 되돌리기가 겹치지 않게 한다.
pub(super) fn lock_journal(home: &Path) -> io::Result<Option<WriteLock>> {
    file_replace::try_lock(&journal_path(home))
}

pub(super) fn journal_path(home: &Path) -> PathBuf {
    home.join_local(IMPORT_RECORD_FILE)
}

/// 기록을 지운다. 이 뒤로는 되돌리지 않는다.
pub(super) fn remove_journal(home: &Path) -> io::Result<()> {
    std::fs::remove_file(journal_path(home))?;
    // 지운 뒤의 폴더 동기화 실패는 되돌릴 이유가 되지 않는다. 기록은 이미 없다.
    if let Err(error) = sync_folder(home) {
        tracing::warn!(%error, "could not flush the settings import record removal");
    }
    Ok(())
}

/// 바꾼 순서의 역순으로 이전 내용을 되돌린다. 지금 내용이 이전 내용도 새 내용도 아닌 파일은 건드리지 않는다.
/// 호출자가 파일마다의 잠금을 쥐고 있어야 한다.
pub(super) fn restore(
    home: &Path,
    journal: &Journal,
    mut before_file: impl FnMut(&Target) -> io::Result<()>,
) -> io::Result<Restored> {
    let mut out = Restored::default();
    for entry in journal.files.iter().rev() {
        let path = entry.target.path(home);
        let current = read_if_present(&path)?;
        if current.as_deref() == entry.before.as_deref().map(str::as_bytes) {
            continue;
        }
        let is_new = current.is_some_and(|bytes| digest(&bytes) == entry.after_sha256);
        if !is_new {
            tracing::warn!(
                path = %path.display(),
                "the file changed after an unfinished settings import; it is left as it is"
            );
            out.kept.push(entry.target.name());
            continue;
        }
        before_file(&entry.target)?;
        let folder = real_folder(&path)?;
        match &entry.before {
            Some(before) => file_replace::replace_with(&path, before.as_bytes(), durable())?,
            None => file_replace::remove(&path)?,
        }
        sync_folder(&folder)?;
        out.restored.push(entry.target.name());
    }
    Ok(out)
}

/// 남은 기록이 있으면 되돌린다. 기록이 없거나 다른 프로세스가 가져오기를 진행하고 있으면 `None`이다.
pub(crate) fn recover(home: &Path) -> Option<Recovery> {
    if !journal_path(home).exists() {
        return None;
    }
    let _journal_lock = match lock_journal(home) {
        Ok(Some(lock)) => lock,
        Ok(None) => return None,
        Err(error) => return Some(failed(&error)),
    };
    recover_locked(home).unwrap_or_else(|error| Some(failed(&error)))
}

pub(super) fn failed(error: &io::Error) -> Recovery {
    Recovery::Failed {
        error: error.to_string(),
    }
}

/// 호출자가 기록 파일의 잠금을 쥐고 있을 때의 [`recover`].
pub(super) fn recover_locked(home: &Path) -> io::Result<Option<Recovery>> {
    let path = journal_path(home);
    let Some(bytes) = read_if_present(&path)? else {
        return Ok(None);
    };
    let journal = serde_json::from_slice::<Journal>(&bytes)
        .ok()
        .filter(Journal::is_valid);
    let Some(journal) = journal else {
        let backup = tasty_utils::path::preserve_corrupt_file(&path)?;
        return Ok(backup.map(|backup| Recovery::Damaged {
            backup: backup.display().to_string(),
        }));
    };
    let with_themes = journal
        .files
        .iter()
        .any(|entry| matches!(entry.target, Target::Theme(_)));
    let mut files = FileLocks::acquire(home)?;
    if with_themes {
        files.add_themes(home)?;
    }
    let restored = restore(home, &journal, |_| Ok(()))?;
    remove_journal(home)?;
    Ok(Some(Recovery::RolledBack(restored)))
}

static AT_STARTUP: OnceLock<Option<Recovery>> = OnceLock::new();

/// 기동 때 설정 파일을 읽기 전에 한 번 부른다. 결과는 로그에 남기고 [`at_startup`]이 돌려준다.
pub(crate) fn recover_at_startup() {
    let recovery = tasty_utils::path::tasty_home().and_then(|home| recover(&home));
    if let Some(recovery) = &recovery {
        recovery.log();
    }
    // 프로세스에서 한 번만 부른다. 이미 정해진 값이 있으면 처음 값을 남긴다.
    AT_STARTUP.get_or_init(|| recovery);
}

/// 이번 기동에서 남은 기록을 처리한 결과.
pub(crate) fn at_startup() -> Option<&'static Recovery> {
    AT_STARTUP.get().and_then(Option::as_ref)
}

pub(super) fn read_if_present(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// 새로 만드는 설정 파일은 Unix에서 소유자만 읽는다.
pub(super) fn durable() -> Options {
    Options {
        new_mode: Some(0o600),
        sync: true,
    }
}

/// 이름이 바뀌는 항목이 있는 폴더. 링크면 링크가 가리키는 실제 파일의 폴더다.
pub(super) fn real_folder(path: &Path) -> io::Result<PathBuf> {
    let target = file_replace::resolve_link(path)?;
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty());
    Ok(folder.unwrap_or(Path::new(".")).to_owned())
}

/// 폴더 항목의 변경(이름 바꾸기·지우기)을 디스크에 내린다. Unix 밖에서는 폴더를 열어 내릴 방법이 없어 건너뛴다.
pub(super) fn sync_folder(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(folder)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = folder; // Unix 밖에서는 쓰지 않는 인자다.
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            write!(out, "{byte:02x}").expect("writing to a String does not fail");
            out
        })
}
