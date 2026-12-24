// GUI App은 X11 이벤트 루프로만 시험에서 만들 수 있어 Linux에서만 잰다. headless App은 모든 OS에서 잰다.
#[cfg(any(target_os = "linux", not(feature = "gui")))]
mod app_tests;
mod job_tests;
mod record_tests;

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use tasty_host_plugin::file_persistence::ShortcutOverrides;
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::Settings;
use tasty_settings_share::NewTheme;
use tasty_utils::local_path::LocalPathExt as _;

use super::commit::{Commit, CommitError, Committed, FailedFile, Step};
use super::recovery::{self, Recovery, Target};
use crate::test_support::TastyHomeGuard;

const THEME: &str = "imported";
const PLUGINS: &str = "# mine\n[disabled]\nids = [\"com.example.off\"]\n";

/// 가져오기가 바꾸는 세 파일의 내용.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Files {
    config: Option<String>,
    plugins: Option<String>,
    theme: Option<String>,
}

fn read(path: &Path) -> Option<String> {
    recovery::read_if_present(path)
        .expect("read")
        .map(|bytes| String::from_utf8(bytes).expect("utf-8"))
}

fn files(home: &Path) -> Files {
    Files {
        config: read(&Target::Config.path(home)),
        plugins: read(&Target::Plugins.path(home)),
        theme: read(&Target::Theme(THEME.into()).path(home)),
    }
}

fn shortcuts(key: &str) -> ShortcutOverrides {
    let commands = BTreeMap::from([(
        "open".to_owned(),
        ShortcutOverride::Key {
            value: vec![key.to_owned()],
        },
    )]);
    BTreeMap::from([("com.example.a".to_owned(), commands)])
}

/// 저장한 설정과 플러그인 파일이 있는 홈.
fn seed(home: &Path) {
    Settings::load().save().expect("save");
    std::fs::write(Target::Plugins.path(home), PLUGINS).expect("plugins");
}

/// 지금 홈의 설정에서 언어, 플러그인 단축키, 새 테마를 바꾸는 가져오기.
fn commit(home: &Path) -> Commit {
    let mut settings = Settings::load();
    settings.general.language = "ko".to_owned();
    Commit {
        home: home.to_owned(),
        settings,
        shortcuts: Some((ShortcutOverrides::new(), shortcuts("F6"))),
        theme: Some(NewTheme {
            id: THEME.to_owned(),
            toml: "label = \"Imported\"\n".to_owned(),
        }),
        announce: None,
    }
}

fn all_steps() -> Vec<Step> {
    let targets = [Target::Theme(THEME.into()), Target::Plugins, Target::Config];
    let mut steps = vec![Step::Record, Step::RecordOpened];
    for target in targets {
        steps.push(Step::Before(target.clone()));
        steps.push(Step::After(target));
    }
    steps.push(Step::Finish);
    steps
}

fn fail_at(commit: &Commit, failing: impl Fn(&Step) -> bool) -> Result<Committed, CommitError> {
    commit.execute_with(&mut |step| {
        if failing(&step) {
            Err(io::Error::other(format!("injected at {step:?}")))
        } else {
            Ok(())
        }
    })
}

/// `at`에서 프로세스가 끝난 것처럼 되돌리기 없이 멈춘다.
fn interrupt_at(commit: &Commit, at: &Step) {
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        commit.execute_with(&mut |step| {
            assert_ne!(&step, at, "injected interruption");
            Ok(())
        })
    }));
    assert!(stopped.is_err(), "{at:?} was not reached");
}

#[test]
fn a_commit_replaces_every_file_and_leaves_no_record() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let commit = commit(home.path());
    let committed = commit.execute_with(&mut |_| Ok(())).expect("commit");

    let after = files(home.path());
    assert_eq!(after.config.as_ref(), Some(&committed.settings.contents));
    let plugins = after.plugins.expect("plugins");
    assert!(plugins.contains("# mine") && plugins.contains("com.example.off"));
    assert!(plugins.contains("F6"));
    assert_eq!(after.theme.as_deref(), Some("label = \"Imported\"\n"));
    assert_eq!(Settings::load().general.language, "ko");
    let config = committed.plugins.expect("plugin config");
    assert_eq!(config.shortcut_overrides(), &shortcuts("F6"));
    assert!(config.is_disabled("com.example.off"));
    assert!(!recovery::journal_path(home.path()).exists());
}

#[test]
fn a_failure_at_any_step_restores_the_previous_bytes() {
    for step in all_steps() {
        let home = TastyHomeGuard::new();
        seed(home.path());
        let before = files(home.path());
        let commit = commit(home.path());
        let error = fail_at(&commit, |at| *at == step).expect_err("injected failure");
        let CommitError::Unchanged { file, .. } = error else {
            panic!("{step:?}: {error:?}");
        };
        let written = match &step {
            Step::Before(target) | Step::After(target) => Some(FailedFile::Replaced(target.name())),
            _ => None,
        };
        assert_eq!(file, written, "{step:?}");
        assert_eq!(files(home.path()), before, "{step:?}");
        assert!(!recovery::journal_path(home.path()).exists(), "{step:?}");
        // 실패한 뒤에도 같은 설정의 일반 저장이 외부 변경으로 거절되지 않는다.
        commit.settings.save().expect("a normal save still works");
    }
}

#[test]
fn an_interruption_at_any_step_is_rolled_back_at_the_next_start() {
    for step in all_steps() {
        let home = TastyHomeGuard::new();
        seed(home.path());
        let before = files(home.path());
        interrupt_at(&commit(home.path()), &step);
        let recovery = recovery::recover(home.path());
        if matches!(step, Step::Record | Step::RecordOpened) {
            assert_eq!(recovery, None, "nothing was recorded yet");
        } else {
            assert!(
                matches!(&recovery, Some(Recovery::RolledBack(files)) if files.kept.is_empty()),
                "{step:?}: {recovery:?}"
            );
        }
        assert_eq!(files(home.path()), before, "{step:?}");
        assert_eq!(
            recovery::recover(home.path()),
            None,
            "the second start has nothing to do"
        );
        assert_eq!(files(home.path()), before, "{step:?}");
    }
}

#[test]
fn files_that_did_not_exist_are_removed_again() {
    let home = TastyHomeGuard::new();
    let none = Files {
        config: None,
        plugins: None,
        theme: None,
    };
    interrupt_at(&commit(home.path()), &Step::Finish);
    assert_ne!(files(home.path()), none);
    assert!(recovery::recover(home.path()).is_some());
    assert_eq!(files(home.path()), none);

    fail_at(&commit(home.path()), |at| *at == Step::Finish).expect_err("injected failure");
    assert_eq!(files(home.path()), none);
}

#[test]
fn a_file_edited_after_the_interruption_is_kept() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let before = files(home.path());
    interrupt_at(&commit(home.path()), &Step::Finish);
    let edited = "[general]\nlanguage = \"ja\"\n";
    std::fs::write(Target::Config.path(home.path()), edited).expect("edit");

    let Some(Recovery::RolledBack(result)) = recovery::recover(home.path()) else {
        panic!("a record was left");
    };
    assert_eq!(result.kept, ["config.toml"]);
    assert_eq!(result.restored, ["plugins.toml", "themes/imported.toml"]);
    let after = files(home.path());
    assert_eq!(after.config.as_deref(), Some(edited));
    assert_eq!((after.plugins, after.theme), (before.plugins, None));
}

#[test]
fn an_unreadable_record_changes_no_file() {
    let outside = r#"{"version":1,"files":[{"target":{"theme":"../config"},"before":null,"after_sha256":""}]}"#;
    for record in ["{", r#"{"version":99,"files":[]}"#, outside] {
        let home = TastyHomeGuard::new();
        seed(home.path());
        let before = files(home.path());
        std::fs::write(recovery::journal_path(home.path()), record).expect("record");
        let Some(Recovery::Damaged { backup }) = recovery::recover(home.path()) else {
            panic!("{record} was accepted");
        };
        assert_eq!(std::fs::read_to_string(backup).expect("backup"), record);
        assert_eq!(files(home.path()), before);
        assert_eq!(recovery::recover(home.path()), None);
    }
}

#[test]
fn a_failed_rollback_leaves_the_record_for_the_next_start() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let before = files(home.path());
    let error = fail_at(&commit(home.path()), |at| {
        matches!(at, Step::Finish | Step::Restore(Target::Plugins))
    })
    .expect_err("injected failure");
    assert!(matches!(error, CommitError::Unknown(_)), "{error:?}");
    assert!(recovery::journal_path(home.path()).exists());
    assert_ne!(files(home.path()), before);
    assert!(recovery::recover(home.path()).is_some());
    assert_eq!(files(home.path()), before);
}

#[test]
fn a_new_import_first_rolls_back_the_unfinished_one() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let next = commit(home.path());
    let before = files(home.path());
    interrupt_at(&next, &Step::After(Target::Plugins));
    assert_ne!(files(home.path()), before);
    fail_at(&next, |at| *at == Step::Record).expect_err("injected failure");
    assert_eq!(files(home.path()), before);
    next.execute_with(&mut |_| Ok(()))
        .expect("the next import works");
}

#[test]
fn a_running_import_is_not_rolled_back() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    commit(home.path())
        .execute_with(&mut |step| {
            if step == Step::Finish {
                assert_eq!(recovery::recover(home.path()), None);
            }
            Ok(())
        })
        .expect("commit");
    assert_eq!(Settings::load().general.language, "ko");
}

#[test]
fn outside_changes_stop_the_import_before_anything_changes() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 3] = [
        ("config", |home| {
            std::fs::write(Target::Config.path(home), "[general]\n").expect("write");
        }),
        ("plugins", |home| {
            let text = "[keybindings.\"com.example.b\".x]\nmode = \"none\"\n";
            std::fs::write(Target::Plugins.path(home), text).expect("write");
        }),
        ("theme", |home| {
            std::fs::create_dir_all(recovery::themes_dir(home)).expect("folder");
            std::fs::write(Target::Theme(THEME.into()).path(home), "label = \"Mine\"\n")
                .expect("write");
        }),
    ];
    for (name, change) in changes {
        let home = TastyHomeGuard::new();
        seed(home.path());
        let commit = commit(home.path());
        change(home.path());
        let changed = files(home.path());
        let error = commit.execute_with(&mut |_| Ok(())).expect_err(name);
        assert!(
            matches!(error, CommitError::Unchanged { .. }),
            "{name}: {error:?}"
        );
        assert_eq!(files(home.path()), changed, "{name}");
    }
}

#[test]
fn an_unparsable_original_is_copied_before_it_is_replaced() {
    let home = TastyHomeGuard::new();
    let config = Target::Config.path(home.path());
    std::fs::write(&config, "not toml [").expect("write");
    commit(home.path())
        .execute_with(&mut |_| Ok(()))
        .expect("commit");
    let backup = home.path().join_local("config.toml.bak");
    assert_eq!(
        std::fs::read_to_string(backup).expect("backup"),
        "not toml ["
    );
    assert_eq!(Settings::load().general.language, "ko");
}

#[cfg(unix)]
#[test]
fn a_linked_settings_file_stays_a_link() {
    let home = TastyHomeGuard::new();
    let real = tempfile::tempdir().expect("tempdir");
    let target = real.path().join_local("dotfiles.toml");
    std::fs::write(&target, "[general]\nlanguage = \"ja\"\n").expect("write");
    let config = Target::Config.path(home.path());
    std::os::unix::fs::symlink(&target, &config).expect("link");
    let before = files(home.path());

    interrupt_at(&commit(home.path()), &Step::Finish);
    assert!(
        std::fs::read_to_string(&target)
            .expect("target")
            .contains("ko")
    );
    assert!(recovery::recover(home.path()).is_some());
    assert_eq!(files(home.path()), before);

    commit(home.path())
        .execute_with(&mut |_| Ok(()))
        .expect("commit");
    assert!(
        std::fs::symlink_metadata(&config)
            .expect("meta")
            .is_symlink()
    );
    assert!(
        std::fs::read_to_string(&target)
            .expect("target")
            .contains("ko")
    );
}

#[cfg(unix)]
#[test]
fn the_record_is_readable_only_by_its_owner() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = TastyHomeGuard::new();
    seed(home.path());
    interrupt_at(&commit(home.path()), &Step::Finish);
    let record = std::fs::metadata(recovery::journal_path(home.path())).expect("record");
    assert_eq!(record.permissions().mode() & 0o777, 0o600);
}
