//! 가져오기 하나의 파일 교체. file writer 스레드가 실행한다.
//!
//! 새 테마 파일, `plugins.toml`, `config.toml`의 순서로 바꾼다. 도중에 실패하면 이미 바꾼 파일을 되돌리고,
//! 프로세스가 끝나면 다음 기동이 복구 기록([`super::recovery`])으로 되돌린다.

use std::io;
use std::path::{Path, PathBuf};

use tasty_host_plugin::PluginsConfig;
use tasty_host_plugin::file_persistence::{PreparedShortcuts, ShortcutOverrides};
use tasty_settings::{PreparedSettings, Settings};
use tasty_settings_share::NewTheme;
use tasty_utils::file_replace::{self, Access};

use super::recovery::{self, Announce, Entry, FileLocks, Journal, Recovery, Target};

/// 바꿀 내용. 메인 스레드가 만든 값만 담는다.
pub(crate) struct Commit {
    pub(crate) home: PathBuf,
    pub(crate) settings: Settings,
    /// 바꿀 플러그인 단축키(접수 때 값, 새 값). 바뀌지 않으면 `None`이다.
    pub(crate) shortcuts: Option<(ShortcutOverrides, ShortcutOverrides)>,
    pub(crate) theme: Option<NewTheme>,
    pub(crate) announce: Option<Announce>,
}

/// 모든 파일을 바꾼 결과. 메인 스레드가 메모리에 옮긴다.
#[derive(Debug)]
pub(crate) struct Committed {
    pub(crate) settings: PreparedSettings,
    pub(crate) plugins: Option<PluginsConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommitError {
    /// 파일은 모두 가져오기 전 그대로다.
    Unchanged(String),
    /// 되돌리지 못한 파일이 있을 수 있다. 복구 기록이 남아 다음 기동이 되돌린다.
    Unknown(String),
}

impl CommitError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::Unchanged(message) | Self::Unknown(message) => message,
        }
    }
}

/// 실행 중의 지점. 시험이 실패나 중단을 넣는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// 복구 기록을 쓰기 직전.
    Record,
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

impl Commit {
    pub(crate) fn execute(&self) -> Result<Committed, CommitError> {
        self.execute_with(&mut |_| Ok(()))
    }

    pub(super) fn execute_with(&self, hook: Hook<'_>) -> Result<Committed, CommitError> {
        let unchanged = |error: io::Error| CommitError::Unchanged(error.to_string());
        std::fs::create_dir_all(&self.home).map_err(unchanged)?;
        let _journal_lock = recovery::lock_journal(&self.home)
            .and_then(|lock| lock.ok_or_else(|| io::Error::other("another import is running")))
            .map_err(unchanged)?;
        self.clear_unfinished()?;
        let _files = FileLocks::acquire(&self.home, self.theme.is_some()).map_err(unchanged)?;
        let prepared = self.prepare()?;
        let journal = prepared.journal();
        hook(Step::Record).map_err(unchanged)?;
        if let Err(error) = journal.write(&self.home) {
            // 이름을 바꾼 뒤에 실패했으면 기록이 남아 있을 수 있다. 아직 바꾼 파일이 없으므로 지우기만 한다.
            return Err(self.undo(&journal, &error, hook));
        }
        let result = prepared
            .replace_all(&self.home, hook)
            .and_then(|()| hook(Step::Finish))
            .and_then(|()| recovery::remove_journal(&self.home));
        match result {
            Ok(()) => Ok(Committed {
                settings: prepared.settings,
                plugins: prepared.plugins.map(|plugins| plugins.config),
            }),
            Err(error) => Err(self.undo(&journal, &error, hook)),
        }
    }

    /// 앞선 가져오기가 되돌리지 못한 기록이 있으면 먼저 되돌린다. 남은 채로 새 기록을 쓰면 이전 내용을 잃는다.
    fn clear_unfinished(&self) -> Result<(), CommitError> {
        match recovery::recover_locked(&self.home) {
            Ok(None) => Ok(()),
            Ok(Some(recovery)) => {
                self.announce(recovery);
                Ok(())
            }
            Err(error) => {
                let message = format!("an earlier import could not be rolled back: {error}");
                self.announce(recovery::failed(&error));
                Err(CommitError::Unknown(message))
            }
        }
    }

    fn announce(&self, recovery: Recovery) {
        recovery.log();
        if let Some(announce) = &self.announce {
            announce(recovery);
        }
    }

    fn prepare(&self) -> Result<Prepared<'_>, CommitError> {
        let config = Target::Config.path(&self.home);
        let settings = self
            .settings
            .prepare_replacement(&config)
            .map_err(|error| CommitError::Unchanged(format!("{error:#}")))?;
        let plugins = self
            .shortcuts
            .as_ref()
            .map(|(expected, next)| {
                tasty_host_plugin::file_persistence::prepare_shortcuts(
                    &Target::Plugins.path(&self.home),
                    expected,
                    next,
                )
            })
            .transpose()
            .map_err(|error| CommitError::Unchanged(error.to_string()))?;
        if let Some(theme) = &self.theme {
            refuse_existing(&Target::Theme(theme.id.clone()).path(&self.home))
                .map_err(|error| CommitError::Unchanged(error.to_string()))?;
        }
        if settings.unparsable {
            let backup = tasty_utils::path::copy_corrupt_file(&config)
                .map_err(|error| CommitError::Unchanged(error.to_string()))?;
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

    fn undo(&self, journal: &Journal, cause: &io::Error, hook: Hook<'_>) -> CommitError {
        let undone = recovery::restore(&self.home, journal, |target| {
            hook(Step::Restore(target.clone()))
        })
        .and_then(|_| match recovery::remove_journal(&self.home) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        });
        match undone {
            Ok(()) => CommitError::Unchanged(cause.to_string()),
            Err(error) => {
                tracing::error!(%cause, "a settings import failed");
                self.announce(recovery::failed(&error));
                CommitError::Unknown(format!("{cause}; the files could not be restored: {error}"))
            }
        }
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

    fn replace_all(&self, home: &Path, hook: Hook<'_>) -> io::Result<()> {
        for (target, _, contents) in self.files() {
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
            hook(Step::After(target))?;
        }
        Ok(())
    }
}
