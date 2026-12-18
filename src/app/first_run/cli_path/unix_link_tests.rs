use super::*;
use std::os::unix::fs::PermissionsExt;

fn executable(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    env: LinkEnv,
}

/// 설치 폴더 `install/`에 진입점, 홈 `home/`, PATH에는 아무것도 없는 폴더 하나.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = tasty_utils::path_resolve::canonical_native(dir.path()).unwrap();
    let entry = root.join_local("install").join_local("tasty");
    executable(&entry);
    let empty = root.join_local("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let home = root.join_local("home");
    std::fs::create_dir_all(&home).unwrap();
    let env = LinkEnv {
        entry_point: entry,
        host_path: Some(empty.into_os_string()),
        cwd: root.clone(),
        rc: Some(RcTarget {
            path: home.join_local(".bashrc"),
            syntax: RcSyntax::Posix,
        }),
        home,
    };
    Fixture {
        _dir: dir,
        root,
        env,
    }
}

fn rc_text(env: &LinkEnv) -> String {
    std::fs::read_to_string(&env.rc.as_ref().unwrap().path).unwrap_or_default()
}

#[test]
fn nothing_registered_is_unregistered() {
    let f = fixture();
    assert_eq!(f.env.detect(), CliPathStatus::Unregistered);
}

/// V-f2c: Tasty 터미널 셸이 받는 PATH(실행 파일 폴더를 앞에 붙인 값)가 아니라 호스트 PATH로 판정한다.
/// 진입점 폴더가 호스트 PATH에 없으면 미등록이다.
#[test]
fn the_entry_folder_outside_the_host_path_is_unregistered() {
    let f = fixture();
    let injected = tasty_utils::process::path_prepending_self_dir(f.env.host_path.clone());
    assert_ne!(injected, f.env.host_path, "the shell path differs");
    assert_eq!(f.env.detect(), CliPathStatus::Unregistered);
}

#[test]
fn the_entry_point_first_on_the_host_path_is_already_on_path() {
    let mut f = fixture();
    f.env.host_path = Some(f.root.join_local("install").into_os_string());
    assert_eq!(f.env.detect(), CliPathStatus::AlreadyOnPath);
}

/// V-f2d: tar에서 `tasty.bin`이 아니라 런처 `tasty`를 기준 진입점으로 쓴다.
#[test]
fn the_tar_launcher_on_the_path_is_already_on_path() {
    let mut f = fixture();
    let install = f.root.join_local("install");
    executable(&install.join_local("tasty.bin"));
    f.env.entry_point = super::super::entry_point_of(&install.join_local("tasty.bin"), None, None);
    f.env.host_path = Some(install.into_os_string());
    assert_eq!(f.env.detect(), CliPathStatus::AlreadyOnPath);
}

#[test]
fn another_tasty_first_is_reported_with_its_path() {
    let mut f = fixture();
    let other = f.root.join_local("other").join_local("tasty");
    executable(&other);
    f.env.host_path = Some(
        std::env::join_paths([f.root.join_local("other"), f.root.join_local("install")]).unwrap(),
    );
    assert_eq!(f.env.detect(), CliPathStatus::OtherFirst(other));
}

#[test]
fn register_links_without_touching_the_rc_when_not_consented() {
    let f = fixture();
    let (effects, status) = f.env.register(PathConsent::NotGranted);
    assert_eq!(effects, [ExternalEffect::CliPathLinked]);
    assert_eq!(status, CliPathStatus::LinkedNotOnPath);
    assert_eq!(
        std::fs::read_link(f.env.link_path()).unwrap(),
        f.env.entry_point
    );
    assert!(!f.env.rc.as_ref().unwrap().path.exists());
}

#[test]
fn register_with_consent_appends_one_line_and_keeps_the_rc() {
    let f = fixture();
    let rc = &f.env.rc.as_ref().unwrap().path;
    std::fs::write(rc, "alias ll='ls -l'").unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert_eq!(
        effects,
        [
            ExternalEffect::CliPathLinked,
            ExternalEffect::RcLineAppended(rc.clone())
        ]
    );
    assert_eq!(status, CliPathStatus::RcLineUnobserved(rc.clone()));
    assert_eq!(
        rc_text(&f.env),
        format!("alias ll='ls -l'\n{}\n", RcSyntax::Posix.path_line())
    );
}

/// V-f2: 두 번 등록해도 링크와 rc 줄은 하나다.
#[test]
fn registering_twice_changes_nothing_the_second_time() {
    let f = fixture();
    f.env.register(PathConsent::Granted);
    let before = rc_text(&f.env);
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(rc_text(&f.env), before);
    assert_eq!(before.matches(RC_LINE_TAG).count(), 1);
    assert!(matches!(status, CliPathStatus::RcLineUnobserved(_)));
}

/// 링크 폴더가 이미 PATH에 있으면 rc를 건드리지 않는다.
#[test]
fn a_link_folder_on_the_path_needs_no_rc_line() {
    let mut f = fixture();
    f.env.host_path = Some(
        f.env
            .home
            .join_local(".local")
            .join_local("bin")
            .into_os_string(),
    );
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert_eq!(effects, [ExternalEffect::CliPathLinked]);
    assert_eq!(status, CliPathStatus::AlreadyOnPath);
    assert!(!f.env.rc.as_ref().unwrap().path.exists());
}

/// V-f2b: 링크가 아닌 파일은 덮지 않는다.
#[test]
fn a_plain_file_in_place_of_the_link_is_a_conflict() {
    let f = fixture();
    executable(&f.env.link_path());
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert!(effects.is_empty());
    assert_eq!(status, CliPathStatus::Conflict(f.env.link_path()));
    assert_eq!(f.env.detect(), CliPathStatus::Conflict(f.env.link_path()));
    assert_eq!(
        std::fs::read_to_string(f.env.link_path()).unwrap(),
        "#!/bin/sh\n"
    );
    assert!(!f.env.rc.as_ref().unwrap().path.exists());
}

/// V-f2b: 다른 대상 링크는 덮지 않는다.
#[test]
fn a_link_to_another_target_is_a_conflict() {
    let f = fixture();
    let other = f.root.join_local("other").join_local("tasty");
    executable(&other);
    std::fs::create_dir_all(f.env.link_path().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&other, f.env.link_path()).unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert!(effects.is_empty());
    assert_eq!(status, CliPathStatus::Conflict(f.env.link_path()));
    assert_eq!(std::fs::read_link(f.env.link_path()).unwrap(), other);
}

#[test]
fn a_dangling_link_is_broken_and_left_alone() {
    let f = fixture();
    std::fs::create_dir_all(f.env.link_path().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(f.root.join_local("gone"), f.env.link_path()).unwrap();
    assert_eq!(f.env.detect(), CliPathStatus::BrokenLink);
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert!(effects.is_empty());
    assert_eq!(status, CliPathStatus::BrokenLink);
    assert_eq!(
        std::fs::read_link(f.env.link_path()).unwrap(),
        f.root.join_local("gone")
    );
}

#[test]
fn an_unsupported_shell_gets_no_rc_line() {
    let mut f = fixture();
    f.env.rc = None;
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert_eq!(effects, [ExternalEffect::CliPathLinked]);
    assert_eq!(status, CliPathStatus::LinkedNotOnPath);
}

#[test]
fn rc_files_follow_the_shell() {
    let home = Path::new("/home/u");
    let none = RcEnv::default();
    let bash = rc_target_for("/bin/bash", home, &none).unwrap();
    // macOS는 있는 로그인 프로필을 고르는데 `/home/u`에는 아무것도 없다.
    let expected_bash = if cfg!(target_os = "macos") {
        ".bash_profile"
    } else {
        ".bashrc"
    };
    assert_eq!(bash.path, home.join_local(expected_bash));
    assert_eq!(
        rc_target_for("/usr/bin/zsh", home, &none).unwrap().path,
        home.join_local(".zshrc")
    );
    let custom = RcEnv {
        zdotdir: Some("/cfg/zsh".into()),
        xdg_config_home: Some("/cfg".into()),
    };
    assert_eq!(
        rc_target_for("zsh", home, &custom).unwrap().path,
        Path::new("/cfg/zsh/.zshrc")
    );
    let fish = rc_target_for("/usr/bin/fish", home, &custom).unwrap();
    assert_eq!(fish.path, Path::new("/cfg/fish/config.fish"));
    assert_eq!(fish.syntax, RcSyntax::Fish);
    assert_eq!(
        rc_target_for("fish", home, &none).unwrap().path,
        home.join_local(".config/fish/config.fish")
    );
    let relative = RcEnv {
        zdotdir: Some("rel".into()),
        xdg_config_home: None,
    };
    assert_eq!(
        rc_target_for("zsh", home, &relative).unwrap().path,
        home.join_local(".zshrc")
    );
    assert_eq!(rc_target_for("/bin/sh", home, &none), None);
    assert_eq!(rc_target_for("/usr/bin/nu", home, &none), None);
}

/// 각 셸이 Tasty가 더한 줄을 실제로 읽어 링크 폴더를 PATH 앞에 둔다. 설치된 셸만 확인한다.
#[test]
fn each_shell_reads_the_appended_line() {
    let dir = tempfile::tempdir().unwrap();
    let home = tasty_utils::path_resolve::canonical_native(dir.path()).unwrap();
    let expect = format!("{}/.local/bin:", home.display());
    let mut ran = 0;
    for (shell, syntax, print) in [
        ("bash", RcSyntax::Posix, "printf %s \"$PATH\""),
        ("zsh", RcSyntax::Posix, "printf %s \"$PATH\""),
        ("fish", RcSyntax::Fish, "printf %s (string join : $PATH)"),
    ] {
        let Ok(found) = tasty_utils::execution::ExecutionContext::capture(shell) else {
            continue;
        };
        let rc = home.join_local(format!("{shell}.rc"));
        std::fs::write(&rc, format!("{}\n", syntax.path_line())).unwrap();
        let script = format!(". '{}'; {print}", rc.display());
        let out = std::process::Command::new(&found.executable)
            .arg("-c")
            .arg(&script)
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            // 시험 머신 사용자의 rc를 읽지 않게 한다.
            .env_remove("ZDOTDIR")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("BASH_ENV")
            .env_remove("ENV")
            .output()
            .unwrap();
        let path = String::from_utf8_lossy(&out.stdout);
        assert!(path.starts_with(&expect), "{shell}: {path}");
        ran += 1;
    }
    assert!(
        ran > 0,
        "bash or zsh is on every supported Unix test machine"
    );
}

#[test]
fn the_process_rc_env_reads_only_absolute_values() {
    let env = RcEnv::from_process();
    let home = Path::new("/home/u");
    let zsh = rc_target_for("zsh", home, &env).unwrap();
    assert!(zsh.path.is_absolute(), "{}", zsh.path.display());
}

/// 권한 시험은 root에서 권한 비트가 무시되므로 건너뛴다.
fn running_as_root() -> bool {
    // SAFETY: geteuid takes no arguments and only reads the process credentials.
    unsafe { libc::geteuid() == 0 }
}

/// bash 로그인 프로필은 있는 첫 파일이고, 셋 다 없을 때만 `.bash_profile`이다.
#[test]
fn the_bash_login_profile_is_the_first_existing_one() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    assert_eq!(bash_login_profile(home), home.join_local(".bash_profile"));
    std::fs::write(home.join_local(".profile"), "").unwrap();
    assert_eq!(bash_login_profile(home), home.join_local(".profile"));
    std::fs::write(home.join_local(".bash_login"), "").unwrap();
    assert_eq!(bash_login_profile(home), home.join_local(".bash_login"));
    std::fs::write(home.join_local(".bash_profile"), "").unwrap();
    assert_eq!(bash_login_profile(home), home.join_local(".bash_profile"));
}

/// `.profile`만 쓰던 홈에서는 `.profile`에 덧붙이고 `.bash_profile`을 만들지 않는다.
#[test]
fn registering_into_a_profile_only_home_keeps_using_the_profile() {
    let mut f = fixture();
    let profile = f.env.home.join_local(".profile");
    std::fs::write(&profile, "umask 022\n").unwrap();
    f.env.rc = Some(RcTarget {
        path: bash_login_profile(&f.env.home),
        syntax: RcSyntax::Posix,
    });
    let (effects, status) = f.env.register(PathConsent::Granted);
    assert_eq!(
        effects,
        [
            ExternalEffect::CliPathLinked,
            ExternalEffect::RcLineAppended(profile.clone())
        ]
    );
    assert_eq!(status, CliPathStatus::RcLineUnobserved(profile.clone()));
    assert_eq!(
        std::fs::read_to_string(&profile).unwrap(),
        format!("umask 022\n{}\n", RcSyntax::Posix.path_line())
    );
    assert!(!f.env.home.join_local(".bash_profile").exists());
}

/// 프로필이 하나도 없으면 `.bash_profile`을 만들어 덧붙인다.
#[test]
fn registering_into_a_home_without_profiles_creates_the_bash_profile() {
    let mut f = fixture();
    f.env.rc = Some(RcTarget {
        path: bash_login_profile(&f.env.home),
        syntax: RcSyntax::Posix,
    });
    f.env.register(PathConsent::Granted);
    assert_eq!(
        std::fs::read_to_string(f.env.home.join_local(".bash_profile")).unwrap(),
        format!("{}\n", RcSyntax::Posix.path_line())
    );
}

/// UTF-8이 아닌 바이트가 든 rc에서도 같은 줄을 알아보고 두 번째 등록에서 더하지 않는다.
#[test]
fn a_non_utf8_rc_gets_the_line_once() {
    let f = fixture();
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    std::fs::write(&rc, b"# caf\xe9\n").unwrap();
    let (first, _) = f.env.register(PathConsent::Granted);
    assert_eq!(
        first,
        [
            ExternalEffect::CliPathLinked,
            ExternalEffect::RcLineAppended(rc.clone())
        ]
    );
    let (second, status) = f.env.register(PathConsent::Granted);
    assert!(second.is_empty(), "{second:?}");
    assert_eq!(status, CliPathStatus::RcLineUnobserved(rc.clone()));
    let bytes = std::fs::read(&rc).unwrap();
    let tag = RC_LINE_TAG.as_bytes();
    assert_eq!(bytes.windows(tag.len()).filter(|w| *w == tag).count(), 1);
}

/// 읽을 수 없는 rc에는 덧붙이지 않고 경로가 든 실패를 돌려준다.
#[test]
fn an_unreadable_rc_fails_without_appending() {
    if running_as_root() {
        return;
    }
    let f = fixture();
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    std::fs::write(&rc, "alias ll='ls -l'\n").unwrap();
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o200)).unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    let detected = f.env.detect();
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(effects, [ExternalEffect::CliPathLinked]);
    let rc_text = rc.display().to_string();
    assert!(
        matches!(&status, CliPathStatus::Failed(reason) if reason.contains(&rc_text)),
        "{status:?}"
    );
    assert!(
        matches!(&detected, CliPathStatus::Failed(reason) if reason.contains(&rc_text)),
        "{detected:?}"
    );
    assert_eq!(std::fs::read_to_string(&rc).unwrap(), "alias ll='ls -l'\n");
}

/// 등록 줄이 이미 든 읽기 전용 rc는 다시 동의 등록해도 실패가 아니다. 쓰지 않으므로 상태는
/// detect()와 같고 rc는 바이트 그대로다.
#[test]
fn a_read_only_rc_with_the_line_registers_again_without_failing() {
    if running_as_root() {
        return;
    }
    let f = fixture();
    f.env.register(PathConsent::NotGranted);
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    let before = format!("alias ll='ls -l'\n{}\n", RcSyntax::Posix.path_line());
    std::fs::write(&rc, &before).unwrap();
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o444)).unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    let detected = f.env.detect();
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(status, CliPathStatus::RcLineUnobserved(rc.clone()));
    assert_eq!(status, detected);
    assert_eq!(std::fs::read(&rc).unwrap(), before.as_bytes());
}

/// 등록 줄이 없는 읽기 전용 rc는 덧붙일 수 없어 경로가 든 실패다.
#[test]
fn a_read_only_rc_without_the_line_fails() {
    if running_as_root() {
        return;
    }
    let f = fixture();
    f.env.register(PathConsent::NotGranted);
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    std::fs::write(&rc, "alias ll='ls -l'\n").unwrap();
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o444)).unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(effects.is_empty(), "{effects:?}");
    let rc_text = rc.display().to_string();
    assert!(
        matches!(&status, CliPathStatus::Failed(reason) if reason.contains(&rc_text)),
        "{status:?}"
    );
    assert_eq!(std::fs::read_to_string(&rc).unwrap(), "alias ll='ls -l'\n");
}

/// 링크 대상을 조회하다 난 오류(없음이 아님)는 대상 없는 링크가 아니라 경로가 든 실패다.
#[test]
fn a_link_target_lookup_error_is_a_failure_not_a_broken_link() {
    if running_as_root() {
        return;
    }
    let f = fixture();
    let locked = f.root.join_local("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::create_dir_all(f.env.link_path().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(locked.join_local("tasty"), f.env.link_path()).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let detected = f.env.detect();
    let (effects, registered) = f.env.register(PathConsent::Granted);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link_text = f.env.link_path().display().to_string();
    for status in [&detected, &registered] {
        assert!(
            matches!(status, CliPathStatus::Failed(reason) if reason.contains(&link_text)),
            "{status:?}"
        );
    }
    assert!(effects.is_empty());
}

/// V-f2: 같은 셸 홈의 rc에 두 인스턴스가 동시에 등록해도 줄은 하나다. 링크는 미리 있고 rc 줄만 없는
/// 상태에서 두 스레드가 함께 출발한다. 겹치는 순서가 매번 달라지도록 여러 번 되풀이한다.
#[test]
fn concurrent_registrations_append_the_rc_line_once() {
    for round in 0..50 {
        let f = fixture();
        f.env.register(PathConsent::NotGranted);
        let rc = f.env.rc.as_ref().unwrap().path.clone();
        std::fs::write(&rc, "alias ll='ls -l'").unwrap();
        let start = std::sync::Barrier::new(2);
        let appended: usize = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..2)
                .map(|_| {
                    let env = f.env.clone();
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        env.register(PathConsent::Granted)
                    })
                })
                .collect();
            runs.into_iter()
                .map(|run| {
                    let (effects, status) = run.join().unwrap();
                    assert_eq!(status, CliPathStatus::RcLineUnobserved(rc.clone()));
                    effects.len()
                })
                .sum()
        });
        assert_eq!(appended, 1, "round {round}");
        assert_eq!(
            rc_text(&f.env),
            format!("alias ll='ls -l'\n{}\n", RcSyntax::Posix.path_line()),
            "round {round}"
        );
    }
}

/// 다른 등록이 rc 잠금을 쥔 채 놓지 않으면 덧붙이지 않고 rc 경로가 든 실패를 돌려준다.
#[test]
fn a_held_rc_lock_fails_without_appending() {
    let f = fixture();
    f.env.register(PathConsent::NotGranted);
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    std::fs::write(&rc, "alias ll='ls -l'\n").unwrap();
    let holder = std::fs::OpenOptions::new().read(true).open(&rc).unwrap();
    holder.lock().unwrap();
    let (effects, status) = f.env.register(PathConsent::Granted);
    drop(holder);
    assert!(effects.is_empty(), "{effects:?}");
    let rc_text_path = rc.display().to_string();
    assert!(
        matches!(&status, CliPathStatus::Failed(reason) if reason.contains(&rc_text_path)),
        "{status:?}"
    );
    assert_eq!(rc_text(&f.env), "alias ll='ls -l'\n");
}

/// 잠금이 곧 풀리면 기다렸다가 한 번 덧붙인다.
#[test]
fn a_briefly_held_rc_lock_is_waited_for() {
    let f = fixture();
    f.env.register(PathConsent::NotGranted);
    let rc = f.env.rc.as_ref().unwrap().path.clone();
    let holder = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&rc)
        .unwrap();
    holder.lock().unwrap();
    let release = std::thread::spawn(move || {
        tasty_utils::time::sleep(std::time::Duration::from_millis(200));
        drop(holder);
    });
    let (effects, status) = f.env.register(PathConsent::Granted);
    release.join().unwrap();
    assert_eq!(effects, [ExternalEffect::RcLineAppended(rc.clone())]);
    assert_eq!(status, CliPathStatus::RcLineUnobserved(rc));
    assert_eq!(
        rc_text(&f.env),
        format!("{}\n", RcSyntax::Posix.path_line())
    );
}
