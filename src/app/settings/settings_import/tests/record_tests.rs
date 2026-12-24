//! 복구 기록의 검증, 되돌리지 못한 동안의 저장 거절, 파일마다의 잠금과 게시.

use std::sync::{Arc, Mutex};

use tasty_host_plugin::PluginsConfig;
use tasty_host_plugin::file_persistence::ConfigUpdate;

use super::*;
use crate::app::settings::settings_import::recovery::{Entry, Journal};

/// 끝나기 직전에 멈춘 가져오기와 그때의 파일.
fn unfinished(home: &Path) -> Files {
    seed(home);
    interrupt_at(&commit(home), &Step::Finish);
    files(home)
}

fn damaged(home: &Path, what: &str) {
    let recovery = recovery::recover(home);
    assert!(
        matches!(recovery, Some(Recovery::Damaged { .. })),
        "{what}: {recovery:?}"
    );
}

/// 기록의 값이 하나라도 빠지거나 달라졌으면 아무 파일도 바꾸지 않는다.
#[test]
fn a_record_that_lost_or_changed_a_value_changes_no_file() {
    type Damage = fn(&mut serde_json::Value);
    let cases: [(&str, Damage); 5] = [
        ("no previous content", |record| {
            let config = record["files"][2].as_object_mut().expect("config");
            assert!(config.remove("before").is_some());
        }),
        ("other previous content", |record| {
            record["files"][2]["before"] = "language = \"xx\"\n".into();
        }),
        ("no hash", |record| {
            record["files"][1]["after_sha256"] = "".into();
        }),
        ("a missing file", |record| {
            record["files"].as_array_mut().expect("files").remove(0);
        }),
        ("an unknown field", |record| {
            record["files"][0]["later"] = 1.into();
        }),
    ];
    for (what, damage) in cases {
        let home = TastyHomeGuard::new();
        let left = unfinished(home.path());
        let path = recovery::journal_path(home.path());
        let text = std::fs::read(&path).expect("record");
        let mut record = serde_json::from_slice(&text).expect("json");
        damage(&mut record);
        std::fs::write(&path, record.to_string()).expect("write");
        damaged(home.path(), what);
        assert_eq!(files(home.path()), left, "{what}");
    }
}

/// 온전히 적혔어도 가져오기가 만들지 않는 조합이면 읽지 않는다.
#[test]
fn a_record_with_an_impossible_list_of_files_is_not_used() {
    let config = || Entry::new(Target::Config, None, "after");
    let plugins = || Entry::new(Target::Plugins, None, "after");
    let theme = |before: Option<&str>| {
        Entry::new(Target::Theme(THEME.into()), before.map(str::to_owned), "a")
    };
    for (what, files) in [
        ("nothing", vec![]),
        ("no config", vec![theme(None), plugins()]),
        ("twice", vec![config(), config()]),
        ("another order", vec![config(), plugins()]),
        ("a replaced theme", vec![theme(Some("mine")), config()]),
        (
            "outside the folder",
            vec![
                Entry::new(Target::Theme("../config".into()), None, "a"),
                config(),
            ],
        ),
    ] {
        let home = TastyHomeGuard::new();
        Journal::new(files)
            .write(home.path(), || Ok(()))
            .expect("record");
        damaged(home.path(), what);
    }
    let home = TastyHomeGuard::new();
    let known = Journal::new(vec![theme(None), plugins(), config()]);
    known.write(home.path(), || Ok(())).expect("record");
    let recovery = recovery::recover(home.path());
    assert!(matches!(recovery, Some(Recovery::RolledBack(_))));
}

/// 기동 때 되돌리지 못했으면 그 뒤에 읽은 설정으로도 저장하지 않는다. 저장하면 다음 복구가 `config.toml`만 남기고
/// `plugins.toml`을 되돌린다.
#[test]
fn nothing_is_saved_between_a_failed_rollback_and_the_next_one() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let before = files(home.path());
    interrupt_at(&commit(home.path()), &Step::Finish);
    let lock = home.path().join_local("plugins.toml.lock");
    std::fs::remove_file(&lock).expect("lock file");
    std::fs::create_dir(&lock).expect("folder in its place");
    let recovery = recovery::recover(home.path());
    assert!(
        matches!(recovery, Some(Recovery::Failed { .. })),
        "{recovery:?}"
    );
    std::fs::remove_dir(&lock).expect("folder");

    let left = files(home.path());
    let mut settings = Settings::load();
    settings.remote_transfer.max_mb = 91;
    let error = settings.save().expect_err("refused").to_string();
    assert!(error.contains("rolled back"), "{error}");
    let config = PluginsConfig::load();
    let mut next = config.clone();
    next.set_shortcut_override("com.example.b", "x", ShortcutOverride::None);
    let update = ConfigUpdate::between(&config, &next).expect("update");
    let error = update.execute().expect_err("refused").to_string();
    assert!(error.contains("rolled back"), "{error}");
    assert_eq!(files(home.path()), left);

    let Some(Recovery::RolledBack(result)) = recovery::recover(home.path()) else {
        panic!("the record is still there");
    };
    assert!(result.kept.is_empty(), "{result:?}");
    assert_eq!(files(home.path()), before);
    let mut settings = Settings::load();
    settings.remote_transfer.max_mb = 91;
    settings.save().expect("saves work again");
}

/// 두 이름이 같은 파일이면 같은 잠금을 두 번 기다리지 않고 거절한다.
#[cfg(unix)]
#[test]
fn files_that_share_a_lock_are_refused() {
    use std::sync::mpsc;
    use std::time::Duration;

    let home = TastyHomeGuard::new();
    Settings::load().save().expect("save");
    std::os::unix::fs::symlink("config.toml", Target::Plugins.path(home.path())).expect("link");
    let mut commit = commit(home.path());
    commit.shortcuts = None;
    let before = files(home.path());
    let (sender, result) = mpsc::channel();
    std::thread::spawn(move || {
        // 시험이 먼저 끝났으면 받는 쪽이 없다.
        let _closed = sender.send(commit.execute_with(&mut |_| Ok(())).map(|_| ()));
    });
    let error = result
        .recv_timeout(Duration::from_secs(5))
        .expect("the import does not wait for itself")
        .expect_err("refused");
    assert!(
        matches!(&error, CommitError::Unchanged { message: m, .. } if m.contains("the same file"))
    );
    assert_eq!(files(home.path()), before);
    assert!(!recovery::journal_path(home.path()).exists());
}

/// 마지막 검사 뒤에 생긴 테마 파일도 덮지 않고, 되돌릴 때 지우지도 않는다.
#[test]
fn a_theme_file_that_appears_at_the_last_moment_is_kept() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let theme = Target::Theme(THEME.into());
    let path = theme.path(home.path());
    let mut before = files(home.path());
    let error = commit(home.path())
        .execute_with(&mut |step| {
            if step == Step::Before(theme.clone()) {
                std::fs::write(&path, "label = \"Mine\"\n")?;
            }
            Ok(())
        })
        .expect_err("the name is taken");
    assert!(matches!(error, CommitError::Unchanged { .. }), "{error:?}");
    before.theme = Some("label = \"Mine\"\n".to_owned());
    assert_eq!(files(home.path()), before);
}

/// 이름이 바뀌는 곳은 링크가 있는 폴더가 아니라 실제 파일의 폴더다.
#[cfg(unix)]
#[test]
fn the_folder_to_flush_is_the_one_that_holds_the_real_file() {
    let home = TastyHomeGuard::new();
    let real = tempfile::tempdir().expect("tempdir");
    let target = real.path().join_local("dotfiles.toml");
    std::fs::write(&target, "").expect("write");
    let config = Target::Config.path(home.path());
    std::os::unix::fs::symlink(&target, &config).expect("link");
    assert_eq!(recovery::real_folder(&config).expect("folder"), real.path());
    let plain = Target::Plugins.path(home.path());
    assert_eq!(recovery::real_folder(&plain).expect("folder"), home.path());
}

/// 실행 중에 앞선 기록을 처리했거나 이번 것을 되돌리지 못했으면 알린다.
#[test]
fn a_rollback_during_a_run_is_announced() {
    let home = TastyHomeGuard::new();
    seed(home.path());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut commit = commit(home.path());
    let sink = seen.clone();
    commit.announce = Some(Arc::new(move |recovery| {
        sink.lock().expect("sink").push(recovery);
    }));
    fail_at(&commit, |at| {
        matches!(at, Step::Finish | Step::Restore(Target::Plugins))
    })
    .expect_err("injected failure");
    commit
        .execute_with(&mut |_| Ok(()))
        .expect("the next import works");
    let seen = seen.lock().expect("sink");
    assert!(
        matches!(
            seen.as_slice(),
            [Recovery::Failed { .. }, Recovery::RolledBack(_)]
        ),
        "{seen:?}"
    );
}
