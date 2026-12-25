//! 가져오기 하나의 파일 교체. file writer 스레드가 실행한다.
//!
//! 순서는 잠금과 앞선 기록의 복구([`ImportLocks::acquire`]), 계획, 교체([`Commit::execute`])다. 복구가 파일을 바꾸면 계획도
//! 달라지므로 계획은 복구한 뒤에 만든다.
//!
//! 새 테마 파일, `plugins.toml`, `config.toml`의 순서로 바꾼다. 도중에 실패하면 이미 바꾼 파일을 되돌리고,
//! 프로세스가 끝나면 다음 기동이 복구 기록([`super::recovery`])으로 되돌린다.

use std::io;
use std::path::{Path, PathBuf};

use tasty_host_plugin::PluginsConfig;
use tasty_host_plugin::file_persistence::{PreparedShortcuts, ShortcutOverrides};
use tasty_settings::{PreparedSettings, Settings};
use tasty_settings_share::NewTheme;
use tasty_utils::file_replace::{self, Access, WriteLock};

use super::recovery::{self, Announce, Entry, FileLocks, Journal, Recovery, Target};

/// 바꿀 내용. 메인 스레드가 만든 값만 담는다.
pub(crate) struct Commit {
    pub(crate) home: PathBuf,
    pub(crate) settings: Settings,
    /// 바꿀 플러그인 단축키(파일에 있어야 하는 값, 새 값). 바뀌지 않으면 `None`이다.
    pub(crate) shortcuts: Option<(ShortcutOverrides, ShortcutOverrides)>,
    pub(crate) theme: Option<NewTheme>,
    pub(crate) announce: Option<Announce>,
}

/// 모든 파일을 바꾼 결과. 메인 스레드가 메모리에 옮긴다.
pub(crate) struct Committed {
    pub(crate) settings: PreparedSettings,
    pub(crate) plugins: Option<PluginsConfig>,
}

/// 설정값은 뺀다.
impl std::fmt::Debug for Committed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Committed").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommitError {
    /// 파일은 모두 가져오기 전 그대로다.
    Unchanged {
        message: String,
        /// 실패한 파일. 파일 때문이 아니면 `None`이다.
        file: Option<FailedFile>,
    },
    /// 되돌리지 못한 파일이 있을 수 있다. 복구 기록이 남아 다음 기동이 되돌린다.
    Unknown(String),
}

/// 가져오기를 막은 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FailedFile {
    /// 바꾸다가 실패해 모든 변경을 되돌렸다. 화면에 보일 이름이다.
    Replaced(String),
    /// 바꾸기 전에 열거나 잠그지 못했다. 연 뒤에 쓰지 못한 것은 넣지 않는다.
    NotOpened(PathBuf),
}

/// 파일 하나를 열거나 잠그는 일의 실패. 입출력 오류가 아니라 스스로 거절한 것이면 `path`가 없다.
#[derive(Debug)]
pub(super) struct OpenError {
    pub(super) path: Option<PathBuf>,
    pub(super) error: io::Error,
}

impl OpenError {
    pub(super) fn at(path: &Path) -> impl FnOnce(io::Error) -> Self {
        |error| Self {
            path: Some(path.to_owned()),
            error,
        }
    }

    pub(super) fn refused(error: io::Error) -> Self {
        Self { path: None, error }
    }
}

impl From<OpenError> for io::Error {
    fn from(error: OpenError) -> Self {
        error.error
    }
}

impl From<OpenError> for CommitError {
    /// 되돌릴 것이 없을 때의 실패.
    fn from(OpenError { path, error }: OpenError) -> Self {
        Self::Unchanged {
            message: error.to_string(),
            file: path.map(FailedFile::NotOpened),
        }
    }
}

impl CommitError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unchanged { message, .. } | Self::Unknown(message) => message,
        }
    }

    fn before_writing(message: impl ToString) -> Self {
        Self::Unchanged {
            message: message.to_string(),
            file: None,
        }
    }
}

/// 실행 중의 지점. 시험이 실패나 중단을 넣는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// 복구 기록의 파일을 열기 직전.
    Record,
    /// 복구 기록의 파일을 연 직후.
    RecordOpened,
    /// 파일을 바꾸기 직전.
    Before(Target),
    /// 파일을 바꾼 직후.
    After(Target),
    /// 복구 기록을 지우기 직전.
    Finish,
    /// 파일을 되돌리기 직전.
    Restore(Target),
}

type Hook<'a> = &'a mut dyn FnMut(Step) -> io::Result<()>;

/// 가져오기 하나가 끝날 때까지 쥐는 잠금.
pub(super) struct ImportLocks {
    files: FileLocks,
    _journal: WriteLock,
}

impl ImportLocks {
    /// 기록과 설정 파일들을 잠그고 앞선 가져오기가 되돌리지 못한 기록을 먼저 되돌린다. 남은 채로 새 기록을 쓰면 이전
    /// 내용을 잃는다.
    pub(super) fn acquire(home: &Path, announce: Option<&Announce>) -> Result<Self, CommitError> {
        std::fs::create_dir_all(home).map_err(CommitError::before_writing)?;
        let record = recovery::journal_path(home);
        let journal = recovery::lock_journal(home)
            .map_err(OpenError::at(&record))?
            .ok_or_else(|| CommitError::before_writing("another import is running"))?;
        match recovery::recover_locked(home) {
            Ok(None) => {}
            Ok(Some(recovery)) => announce_recovery(announce, recovery),
            Err(error) => {
                let message = format!("an earlier import could not be rolled back: {error}");
                announce_recovery(announce, recovery::failed(&error));
                return Err(CommitError::Unknown(message));
            }
        }
        Ok(Self {
            files: FileLocks::acquire(home)?,
            _journal: journal,
        })
    }

    /// 새 테마 파일을 만들 때 테마 폴더도 잠근다.
    pub(super) fn add_themes(&mut self, home: &Path) -> Result<(), CommitError> {
        Ok(self.files.add_themes(home)?)
    }
}

fn announce_recovery(announce: Option<&Announce>, recovery: Recovery) {
    recovery.log();
    if let Some(announce) = announce {
        announce(recovery);
    }
}

impl Commit {
    /// 파일을 바꾼다. `locks`를 쥔 뒤에 만든 계획이어야 한다.
    pub(super) fn execute(&self, locks: ImportLocks) -> Result<Committed, CommitError> {
        self.replace(locks, &mut |_| Ok(()))
    }

    /// 잠금부터 교체까지 한다.
    #[cfg(test)]
    pub(super) fn execute_with(&self, hook: Hook<'_>) -> Result<Committed, CommitError> {
        let mut locks = ImportLocks::acquire(&self.home, self.announce.as_ref())?;
        if self.theme.is_some() {
            locks.add_themes(&self.home)?;
        }
        self.replace(locks, hook)
    }

    fn replace(&self, _locks: ImportLocks, hook: Hook<'_>) -> Result<Committed, CommitError> {
        let prepared = self.prepare()?;
        let journal = prepared.journal();
        hook(Step::Record).map_err(CommitError::before_writing)?;
        if let Err(OpenError { path, error }) =
            journal.write(&self.home, || hook(Step::RecordOpened))
        {
            // 이름을 바꾼 뒤에 실패했으면 기록이 남아 있을 수 있다. 아직 바꾼 파일이 없으므로 지우기만 한다.
            return Err(self.undo(&journal, &error, path.map(FailedFile::NotOpened), hook));
        }
        let result = prepared.replace_all(&self.home, hook).and_then(|()| {
            hook(Step::Finish)
                .and_then(|()| recovery::remove_journal(&self.home))
                .map_err(|error| (None, error))
        });
        match result {
            Ok(()) => Ok(Committed {
                settings: prepared.settings,
                plugins: prepared.plugins.map(|plugins| plugins.config),
            }),
            Err((file, error)) => {
                let file = file.map(|target: Target| FailedFile::Replaced(target.name()));
                Err(self.undo(&journal, &error, file, hook))
            }
        }
    }

    fn prepare(&self) -> Result<Prepared<'_>, CommitError> {
        let config = Target::Config.path(&self.home);
        let settings = self
            .settings
            .prepare_replacement(&config)
            .map_err(|error| CommitError::Unchanged {
                message: format!("{error:#}"),
                file: error
                    .is::<io::Error>()
                    .then(|| FailedFile::NotOpened(config.clone())),
            })?;
        let plugins = self
            .shortcuts
            .as_ref()
            .map(|(expected, next)| {
                let path = Target::Plugins.path(&self.home);
                tasty_host_plugin::file_persistence::prepare_shortcuts(&path, expected, next)
                    .map_err(|error| refused_or_unopened(&path, error))
            })
            .transpose()?;
        if let Some(theme) = &self.theme {
            let path = Target::Theme(theme.id.clone()).path(&self.home);
            refuse_existing(&path).map_err(|error| refused_or_unopened(&path, error))?;
        }
        if settings.unparsable {
            let backup = tasty_utils::path::copy_corrupt_file(&config)
                .map_err(CommitError::before_writing)?;
            tracing::warn!(
                backup = %backup.display(),
                "the settings file could not be parsed; it was copied before the import replaces it"
            );
        }
        Ok(Prepared {
            theme: self.theme.as_ref(),
            plugins,
            settings,
        })
    }

    fn undo(
        &self,
        journal: &Journal,
        cause: &io::Error,
        file: Option<FailedFile>,
        hook: Hook<'_>,
    ) -> CommitError {
        let undone = recovery::restore(&self.home, journal, |target| {
            hook(Step::Restore(target.clone()))
        })
        .and_then(|_| match recovery::remove_journal(&self.home) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        });
        match undone {
            Ok(()) => CommitError::Unchanged {
                message: cause.to_string(),
                file,
            },
            Err(error) => {
                tracing::error!(%cause, "a settings import failed");
                announce_recovery(self.announce.as_ref(), recovery::failed(&error));
                CommitError::Unknown(format!("{cause}; the files could not be restored: {error}"))
            }
        }
    }
}

/// 파일을 읽지 못한 오류와, 읽은 내용이나 이미 있는 파일 때문에 스스로 거절한 것(`Other`, `AlreadyExists`)을 가른다.
fn refused_or_unopened(path: &Path, error: io::Error) -> OpenError {
    match error.kind() {
        io::ErrorKind::Other | io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidData => {
            OpenError::refused(error)
        }
        _ => OpenError::at(path)(error),
    }
}

/// 새 테마 파일의 자리에 접수 뒤 다른 파일이 생겼으면 아무것도 바꾸기 전에 거절한다. 이 뒤에 생긴 파일은 파일을
/// 만드는 연산이 거절한다.
fn refuse_existing(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} appeared while importing", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

struct Prepared<'a> {
    theme: Option<&'a NewTheme>,
    plugins: Option<PreparedShortcuts>,
    settings: PreparedSettings,
}

impl Prepared<'_> {
    /// 바꾸는 순서대로 (파일, 이전 내용, 새 내용).
    fn files(&self) -> Vec<(Target, Option<&String>, &str)> {
        let theme = self
            .theme
            .map(|theme| (Target::Theme(theme.id.clone()), None, theme.toml.as_str()));
        let plugins = self.plugins.as_ref().map(|plugins| {
            (
                Target::Plugins,
                plugins.before.as_ref(),
                plugins.contents.as_str(),
            )
        });
        let config = (
            Target::Config,
            self.settings.before.as_ref(),
            self.settings.contents.as_str(),
        );
        theme.into_iter().chain(plugins).chain([config]).collect()
    }

    fn journal(&self) -> Journal {
        Journal::new(
            self.files()
                .into_iter()
                .map(|(target, before, after)| Entry::new(target, before.cloned(), after))
                .collect(),
        )
    }

    /// 실패하면 그때 쓰던 파일을 함께 돌려준다.
    fn replace_all(&self, home: &Path, hook: Hook<'_>) -> Result<(), (Option<Target>, io::Error)> {
        for (target, _, contents) in self.files() {
            replace_one(home, &target, contents, hook).map_err(|error| (Some(target), error))?;
        }
        Ok(())
    }
}

fn replace_one(home: &Path, target: &Target, contents: &str, hook: Hook<'_>) -> io::Result<()> {
    let path = target.path(home);
    hook(Step::Before(target.clone()))?;
    let folder = recovery::real_folder(&path)?;
    match target {
        // 잠금에 참여하지 않는 쪽이 만든 파일도 덮지 않는다.
        Target::Theme(_) => {
            file_replace::create_new(&path, contents.as_bytes(), Access::Owner)?;
        }
        Target::Config | Target::Plugins => {
            file_replace::replace_with(&path, contents.as_bytes(), recovery::durable())?;
        }
    }
    recovery::sync_folder(&folder)?;
    hook(Step::After(target.clone()))
}
