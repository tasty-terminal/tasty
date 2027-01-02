use super::*;
use crate::path_input::local_path_input;
use std::ffi::OsString;

/// 이 스레드의 실행 폴더와 홈을 바꾸고 drop에서 되돌린다.
struct Scope;

impl Scope {
    fn new(launch: LaunchDir, home: Option<PathBuf>) -> Self {
        push_launch_dir_override(launch);
        push_os_home_override(home);
        Scope
    }

    fn known(dir: &Path) -> Self {
        Self::new(
            LaunchDir::Known(dir.to_path_buf()),
            Some(dir.join_local("home")),
        )
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        pop_os_home_override();
        pop_launch_dir_override();
    }
}

#[test]
fn empty_nul_and_url_inputs_are_errors() {
    let _s = Scope::known(Path::new(if cfg!(windows) { r"D:\d" } else { "/d" }));
    assert_eq!(resolve_path(""), Err(PathResolveError::Empty));
    assert_eq!(resolve_path("a\0b"), Err(PathResolveError::Invalid));
    assert_eq!(
        resolve_path("http://x"),
        Err(PathResolveError::NotLocalPath)
    );
    assert_eq!(
        resolve_path("file:///x"),
        Err(PathResolveError::NotLocalPath)
    );
    assert_eq!(resolve_command(""), Err(PathResolveError::Empty));
    assert_eq!(
        resolve_command("http://x"),
        Err(PathResolveError::NotLocalPath)
    );
}

#[test]
fn bare_name_rule_is_lexical() {
    for name in ["zsh", "bash.exe", "my-sh", "a.md", "~name"] {
        assert!(is_bare_name(name), "{name}");
    }
    for path in ["", "~", ".", "..", "a/b", "./zsh", "/bin/zsh", "~/x"] {
        assert!(!is_bare_name(path), "{path}");
    }
    // `\`와 드라이브 접두는 Windows에서만 구분자다.
    assert_eq!(is_bare_name(r"a\b"), !cfg!(windows));
    assert_eq!(is_bare_name("C:zsh"), !cfg!(windows));
}

/// 드라이브 표 칸은 `=X:` 값이 그 드라이브의 절대 경로면 그 폴더(verbatim을 벗기고 구분자를 `\`로)이고,
/// 값이 없으면 루트다.
#[test]
fn a_drive_cell_keeps_the_recorded_folder_or_the_root() {
    let cell = |letter, value: Option<&str>| drive_cell(letter, value.map(OsString::from));
    assert_eq!(cell('C', Some(r"C:\work")), Ok(r"C:\work".to_owned()));
    assert_eq!(cell('C', Some(r"c:\work\")), Ok(r"c:\work".to_owned()));
    assert_eq!(cell('C', Some("C:/work/./a")), Ok(r"C:\work\a".to_owned()));
    assert_eq!(cell('C', Some(r"\\?\C:\work")), Ok(r"C:\work".to_owned()));
    assert_eq!(cell('E', Some(r"E:\")), Ok(r"E:\".to_owned()));
    assert_eq!(cell('E', None), Ok(r"E:\".to_owned()));
}

/// 드라이브 문자가 다르거나 드라이브 절대 경로가 아닌 `=X:` 값은 그 드라이브의 루트로 둔다.
#[test]
fn an_odd_drive_record_is_the_drive_root() {
    let cell = |letter, value: &str| drive_cell(letter, Some(OsString::from(value)));
    for value in [
        r"D:\work",
        "work",
        r"\work",
        "C:",
        "C:work",
        r"\\srv\share\a",
        "",
    ] {
        assert_eq!(cell('C', value), Ok(r"C:\".to_owned()), "{value:?}");
    }
}

/// 유니코드로 표현할 수 없는 값은 손실 변환하지 않고 모름으로 둔다.
#[cfg(unix)]
#[test]
fn a_drive_cell_without_unicode_is_unknown() {
    use std::os::unix::ffi::OsStrExt;
    let value = OsStr::from_bytes(b"C:\\w\xff").to_owned();
    assert!(drive_cell('C', Some(value)).is_err());
}

/// 표는 드라이브 문자의 대소문자를 가리지 않고, 시험용 표의 나머지 칸은 루트다.
#[test]
fn the_drive_table_ignores_letter_case() {
    let dirs = DriveDirs::from_pairs(&[('C', r"C:\work")]);
    assert_eq!(dirs.get('C'), Ok(r"C:\work".to_owned()));
    assert_eq!(dirs.get('c'), Ok(r"C:\work".to_owned()));
    assert_eq!(dirs.get('E'), Ok(r"E:\".to_owned()));
    assert!(dirs.get('1').is_err());
}

/// 플러그인 프로세스는 호스트의 드라이브별 현재 폴더를 받지 않으므로 모든 칸이 모름이다.
#[test]
fn a_plugin_process_knows_no_drive_folder() {
    let dirs = drive_dirs_from_env();
    for letter in 'A'..='Z' {
        assert!(dirs.get(letter).is_err(), "{letter}");
    }
}

#[cfg(unix)]
mod unix {
    use super::*;

    fn d() -> PathBuf {
        PathBuf::from("/launch/d")
    }

    #[test]
    fn quotes_and_spaces_stay_file_name_characters() {
        let _s = Scope::known(&d());
        for raw in ["\"a b\"", " a ", "%HOME%/x"] {
            let input = local_path_input(raw).unwrap();
            assert_eq!(input.text, raw);
            assert_eq!(resolve_path(&input.text), Ok(d().join_local(raw)));
        }
    }

    #[test]
    fn relative_inputs_are_anchored_at_the_launch_dir() {
        let _s = Scope::known(&d());
        assert_eq!(resolve_path("./x"), Ok(d().join_local("x")));
        assert_eq!(
            resolve_path("../y/x"),
            Ok(PathBuf::from("/launch/d/../y/x"))
        );
        assert_eq!(resolve_path("rel/x"), Ok(d().join_local("rel/x")));
        assert_eq!(resolve_path("."), Ok(d()));
        assert_eq!(resolve_path(".."), Ok(PathBuf::from("/launch/d/..")));
    }

    /// 파일 경로는 구분자가 없어도 PATH를 보지 않고 실행 폴더 기준이다.
    #[test]
    fn a_bare_file_name_is_a_launch_dir_path_not_a_path_search() {
        let _s = Scope::known(&d());
        assert_eq!(resolve_path("a.md"), Ok(d().join_local("a.md")));
        assert_eq!(
            resolve_command("a.md"),
            Ok(CommandTarget::Search("a.md".into()))
        );
    }

    #[test]
    fn absolute_inputs_only_lose_dot_segments() {
        let _s = Scope::known(&d());
        assert_eq!(resolve_path("/a/b"), Ok(PathBuf::from("/a/b")));
        assert_eq!(resolve_path("/a/./b//c"), Ok(PathBuf::from("/a/b/c")));
        assert_eq!(resolve_path("/a/../b"), Ok(PathBuf::from("/a/../b")));
    }

    #[test]
    fn tilde_expands_to_the_fixed_home_only_in_its_bare_forms() {
        let _s = Scope::new(LaunchDir::Known(d()), Some(PathBuf::from("/home/u")));
        assert_eq!(resolve_path("~"), Ok(PathBuf::from("/home/u")));
        assert_eq!(resolve_path("~/x"), Ok(PathBuf::from("/home/u/x")));
        assert_eq!(resolve_path("~user"), Ok(d().join_local("~user")));
        assert_eq!(resolve_path(r"~\x"), Ok(d().join_local(r"~\x")));
        assert_eq!(
            resolve_command("~"),
            Ok(CommandTarget::Path(PathBuf::from("/home/u")))
        );
        assert_eq!(
            resolve_command("~name"),
            Ok(CommandTarget::Search("~name".into()))
        );
    }

    /// OS에 그대로 넘기는 경로는 `~`를 펴지 않고 실행 폴더 아래 이름으로 본다. 그 밖은 `resolve_path`와 같다.
    #[test]
    fn an_os_path_keeps_its_tilde_as_a_name() {
        let _s = Scope::new(LaunchDir::Known(d()), Some(PathBuf::from("/home/u")));
        assert_eq!(resolve_os_path("~"), Ok(d().join_local("~")));
        assert_eq!(resolve_os_path("~/x"), Ok(d().join_local("~/x")));
        assert_eq!(resolve_os_path("./x"), Ok(d().join_local("x")));
        assert_eq!(resolve_os_path("/a/./b"), Ok(PathBuf::from("/a/b")));
        assert_eq!(resolve_os_path(""), Err(PathResolveError::Empty));
    }

    /// `~` 뒤 구분자가 여럿이어도 홈 기준을 잃지 않는다.
    #[test]
    fn repeated_separators_after_tilde_stay_under_home() {
        let _s = Scope::new(LaunchDir::Known(d()), Some(PathBuf::from("/home/u")));
        assert_eq!(
            resolve_path("~//bin/sh"),
            Ok(PathBuf::from("/home/u/bin/sh"))
        );
        assert_eq!(resolve_path("~///"), Ok(PathBuf::from("/home/u")));
        assert_eq!(
            resolve_command("~//bin/sh"),
            Ok(CommandTarget::Path(PathBuf::from("/home/u/bin/sh")))
        );
    }

    /// 상대 홈은 고정 기준이 아니므로 `~` 해석에 쓰지 않는다.
    #[test]
    fn a_relative_home_is_not_used_for_tilde() {
        let _s = Scope::new(LaunchDir::Known(d()), Some(PathBuf::from("relhome")));
        assert_eq!(resolve_path("~/sh"), Err(PathResolveError::HomeUnavailable));
        assert_eq!(resolve_path("~"), Err(PathResolveError::HomeUnavailable));
    }

    /// UTF-8이 아닌 실행 폴더 이름도 바이트 그대로 고정하고 기준으로 쓴다.
    #[test]
    fn a_non_utf8_launch_dir_is_kept_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt;
        let dir = PathBuf::from(OsStr::from_bytes(b"/launch/\xff-dir"));
        assert_eq!(
            launch_dir_from_cwd(Ok(dir.clone())),
            LaunchDir::Known(dir.clone())
        );
        let _s = Scope::known(&dir);
        assert_eq!(resolve_path("./sh"), Ok(dir.join_local("sh")));
    }

    /// `canonical`도 실제 경로를 바이트 그대로 돌려준다.
    /// macOS APFS는 UTF-8이 아닌 이름의 폴더를 만들지 못하므로 Linux에서만 돈다.
    #[cfg(target_os = "linux")]
    #[test]
    // reason: 표준 라이브러리와 바이트 단위로 대조하는 시험
    #[allow(
        clippy::disallowed_methods,
        reason = "표준 라이브러리와 바이트 단위로 대조하는 시험"
    )]
    fn canonical_keeps_a_non_utf8_real_path() {
        use std::os::unix::ffi::OsStrExt;
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join(OsStr::from_bytes(b"\xfe-real"));
        std::fs::create_dir(&dir).expect("dir");
        assert_eq!(
            canonical(&dir).expect("canonical"),
            std::fs::canonicalize(&dir).expect("std canonicalize")
        );
    }

    #[test]
    fn tilde_without_a_home_is_an_error() {
        let _s = Scope::new(LaunchDir::Known(d()), None);
        assert_eq!(resolve_path("~/x"), Err(PathResolveError::HomeUnavailable));
    }

    #[test]
    fn an_unavailable_launch_dir_rejects_only_relative_inputs() {
        let _s = Scope::new(
            LaunchDir::Unavailable("gone".into()),
            Some(PathBuf::from("/home/u")),
        );
        assert_eq!(
            resolve_path("a"),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(resolve_path("/a"), Ok(PathBuf::from("/a")));
        assert_eq!(resolve_path("~/a"), Ok(PathBuf::from("/home/u/a")));
        assert_eq!(
            resolve_command("./sh"),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(
            resolve_command("sh"),
            Ok(CommandTarget::Search("sh".into()))
        );
    }

    #[test]
    fn commands_with_a_separator_resolve_at_the_launch_dir() {
        let _s = Scope::known(&d());
        assert_eq!(
            resolve_command("zsh"),
            Ok(CommandTarget::Search("zsh".into()))
        );
        assert_eq!(
            resolve_command("./sh"),
            Ok(CommandTarget::Path(d().join_local("sh")))
        );
        assert_eq!(
            resolve_command("rel/sh"),
            Ok(CommandTarget::Path(d().join_local("rel/sh")))
        );
        assert_eq!(resolve_command("."), Ok(CommandTarget::Path(d())));
        assert_eq!(
            resolve_command(r"a\b"),
            Ok(CommandTarget::Search(r"a\b".into()))
        );
    }

    #[test]
    fn a_relative_base_is_first_anchored_at_the_launch_dir() {
        let _s = Scope::known(&d());
        assert_eq!(
            resolve_path_against("x.md", Path::new("docs")),
            Ok(d().join_local("docs/x.md"))
        );
        assert_eq!(
            resolve_path_against("x.md", Path::new("/abs")),
            Ok(PathBuf::from("/abs/x.md"))
        );
    }

    fn exec(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, "#!/bin/sh\n").expect("write");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    fn join(dirs: &[&Path]) -> std::ffi::OsString {
        std::env::join_paths(dirs).expect("join")
    }

    #[test]
    fn a_bare_name_is_found_on_path_not_in_the_launch_dir() {
        let root = tempfile::tempdir().expect("tempdir");
        let launch = root.path().join_local("launch");
        let opt = root.path().join_local("opt");
        exec(&launch.join_local("zsh"));
        exec(&opt.join_local("zsh"));
        let _s = Scope::known(&launch);
        let target = resolve_command("zsh").expect("classify");
        let path = join(&[&opt, Path::new("/usr/bin")]);
        assert_eq!(locate_command_in(&target, &path), Ok(opt.join_local("zsh")));
    }

    #[test]
    fn a_name_missing_from_path_is_not_taken_from_the_launch_dir() {
        let root = tempfile::tempdir().expect("tempdir");
        let launch = root.path().join_local("launch");
        exec(&launch.join_local("tasty-no-such-shell"));
        let _s = Scope::known(&launch);
        let target = resolve_command("tasty-no-such-shell").expect("classify");
        let path = join(&[&root.path().join_local("empty")]);
        assert_eq!(
            locate_command_in(&target, &path),
            Err(LocateError::NotFoundInPath("tasty-no-such-shell".into()))
        );
    }

    #[test]
    fn relative_and_empty_path_entries_are_anchored_at_the_launch_dir() {
        let root = tempfile::tempdir().expect("tempdir");
        let launch = root.path().join_local("launch");
        exec(&launch.join_local("rel/sh"));
        exec(&launch.join_local("only-here"));
        let _s = Scope::known(&launch);
        let sh = resolve_command("sh").expect("classify");
        assert_eq!(
            locate_command_in(&sh, OsStr::new("rel")),
            Ok(launch.join_local("rel/sh"))
        );
        let here = resolve_command("only-here").expect("classify");
        assert_eq!(
            locate_command_in(&here, OsStr::new("/nonexistent-tasty-dir:")),
            Ok(launch.join_local("only-here"))
        );
        // 기준을 명시하는 판은 실행 폴더 대신 그 기준을 쓴다.
        assert_eq!(
            locate_command_in_against(&sh, OsStr::new("rel"), &launch),
            Ok(launch.join_local("rel/sh"))
        );
    }

    #[test]
    fn directories_and_non_executable_files_are_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("tempdir");
        let a = root.path().join_local("a");
        let b = root.path().join_local("b");
        let c = root.path().join_local("c");
        std::fs::create_dir_all(a.join_local("sh")).expect("dir");
        std::fs::create_dir_all(&b).expect("dir");
        std::fs::write(b.join_local("sh"), "").expect("write");
        std::fs::set_permissions(b.join_local("sh"), std::fs::Permissions::from_mode(0o644))
            .expect("chmod");
        exec(&c.join_local("sh"));
        let _s = Scope::known(root.path());
        let target = CommandTarget::Search("sh".into());
        assert_eq!(
            locate_command_in(&target, &join(&[&a, &b, &c])),
            Ok(c.join_local("sh"))
        );
    }

    #[test]
    fn a_path_target_is_returned_without_searching() {
        let target = CommandTarget::Path(PathBuf::from("/nonexistent/sh"));
        assert_eq!(
            locate_command_in(&target, OsStr::new("/usr/bin")),
            Ok(PathBuf::from("/nonexistent/sh"))
        );
    }
}

/// 고정값(override 없음)은 스레드와 파일시스템 변화에 관계없이 같은 결과를 낸다.
#[test]
fn the_fixed_launch_dir_gives_the_same_result_everywhere() {
    let root = tempfile::tempdir().expect("tempdir");
    let first = resolve_path("rel/x");
    let threads: Vec<_> = (0..2)
        .map(|_| std::thread::spawn(|| resolve_path("rel/x")))
        .collect();
    for t in threads {
        assert_eq!(t.join().expect("thread"), first);
    }
    // 절대화 결과는 대상 파일이 생기거나 지워져도 바뀌지 않는다.
    let target = root.path().join_local("made");
    let raw = target.to_str().expect("utf-8 temp path").to_owned();
    let before = resolve_path(&raw);
    std::fs::write(&target, "").expect("write");
    let during = resolve_path(&raw);
    std::fs::remove_file(&target).expect("remove");
    assert_eq!(before, during);
    assert_eq!(before, resolve_path(&raw));
    assert_eq!(resolve_path("~"), resolve_path("~"));
}

#[test]
fn the_plugin_launch_dir_comes_only_from_an_absolute_env_value() {
    assert!(matches!(
        launch_dir_from_env(None),
        LaunchDir::Unavailable(_)
    ));
    assert!(matches!(
        launch_dir_from_env(Some(OsStr::new(""))),
        LaunchDir::Unavailable(_)
    ));
    assert!(matches!(
        launch_dir_from_env(Some(OsStr::new("rel"))),
        LaunchDir::Unavailable(_)
    ));
    let abs = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        launch_dir_from_env(Some(abs.path().as_os_str())),
        LaunchDir::Known(abs.path().to_path_buf())
    );
}

#[cfg(windows)]
mod windows_platform {
    use super::*;

    /// 이 스레드의 드라이브별 현재 폴더 표를 바꾸고 drop에서 되돌린다.
    struct Drives;

    impl Drives {
        fn new(pairs: &[(char, &str)]) -> Self {
            Self::set(DriveDirs::from_pairs(pairs))
        }

        fn set(dirs: DriveDirs) -> Self {
            push_drive_dirs_override(dirs);
            Drives
        }
    }

    /// 이름이 `=`로 시작하는 환경 변수(드라이브별 현재 폴더 `=X:` 등) 전체.
    fn hidden_records() -> Vec<(OsString, OsString)> {
        let mut records: Vec<_> = std::env::vars_os()
            .filter(|(name, _)| name.to_string_lossy().starts_with('='))
            .collect();
        records.sort();
        records
    }

    /// 드라이브 표를 읽어도 프로세스 환경의 `=X:` 변수가 생기거나 바뀌지 않는다.
    #[test]
    fn reading_the_drive_table_leaves_the_environment_alone() {
        let before = hidden_records();
        // 표 값이 아니라 읽는 동작이 환경을 바꾸는지만 본다.
        drop(drive_dirs_from_process());
        assert_eq!(hidden_records(), before);
    }

    /// 이름으로 읽은 `=X:` 값이 환경 블록 전체에서 읽은 값과 같다. `=`로 시작하는 이름도 이름 조회로 읽힌다.
    #[test]
    fn the_hidden_drive_records_are_read_by_name() {
        let records = hidden_records();
        for letter in 'A'..='Z' {
            let name = format!("={letter}:");
            let listed = records
                .iter()
                .find(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case(&name))
                .map(|(_, value)| value.clone());
            assert_eq!(std::env::var_os(&name), listed, "{name}");
        }
    }

    /// `dirs` 아래 폴더마다 bash.exe를 둔다.
    fn bash_in(root: &Path, dirs: &[&str]) {
        for sub in dirs {
            std::fs::create_dir_all(root.join_local(sub)).expect("mkdir");
            std::fs::write(root.join_local(sub).join_local("bash.exe"), "").expect("write");
        }
    }

    /// 경로의 드라이브 문자. 임시 폴더가 드라이브 경로라는 전제를 함께 확인한다.
    fn drive_of(path: &Path) -> char {
        let text = path.to_str().expect("unicode tempdir");
        assert!(text.as_bytes()[1] == b':', "{text}");
        text.chars().next().expect("drive")
    }

    /// `letter`가 아닌 드라이브 문자 하나.
    fn other_drive(letter: char) -> char {
        if letter.eq_ignore_ascii_case(&'Q') {
            'R'
        } else {
            'Q'
        }
    }

    fn search(path: &[PathBuf]) -> Result<PathBuf, LocateError> {
        let target = resolve_command("bash.exe").expect("classify");
        locate_command_in(&target, &std::env::join_paths(path).expect("join"))
    }

    impl Drop for Drives {
        fn drop(&mut self) {
            pop_drive_dirs_override();
        }
    }

    #[test]
    fn corrected_copies_resolve_to_the_same_target() {
        let _s = Scope::known(Path::new(r"D:\launch"));
        let _d = Drives::new(&[('C', r"C:\work")]);
        for path in [
            r"C:\Program Files\Git\bin\bash.exe",
            "C:notes",
            r"rel\한글 폴더\a",
            r"\\server\share\a b",
            r"\\?\C:\긴 경로\a",
        ] {
            let target = resolve_path(path).unwrap();
            for raw in [
                path.to_owned(),
                format!("\"{path}\""),
                format!(" {path} \r\n"),
            ] {
                let input = local_path_input(&raw).unwrap();
                assert_eq!(resolve_path(&input.text), Ok(target.clone()));
                assert_eq!(
                    resolve_command(&input.text),
                    Ok(CommandTarget::Path(target.clone()))
                );
            }
        }
    }

    #[test]
    fn windows_inputs_follow_the_rule_table() {
        let _s = Scope::new(
            LaunchDir::Known(PathBuf::from(r"D:\launch")),
            Some(PathBuf::from(r"C:\Users\u")),
        );
        let _d = Drives::new(&[('C', r"C:\work")]);
        assert_eq!(resolve_path(r"C:\a"), Ok(PathBuf::from(r"C:\a")));
        assert_eq!(resolve_path(r"C:/a\b"), Ok(PathBuf::from(r"C:\a\b")));
        assert_eq!(
            resolve_path(r"\\srv\share\a"),
            Ok(PathBuf::from(r"\\srv\share\a"))
        );
        assert_eq!(resolve_path(r"\\?\C:\a"), Ok(PathBuf::from(r"C:\a")));
        assert_eq!(resolve_path("/c/a"), Ok(PathBuf::from(r"C:\a")));
        assert_eq!(resolve_path(r"\a"), Ok(PathBuf::from(r"D:\a")));
        assert_eq!(resolve_path("C:a"), Ok(PathBuf::from(r"C:\work\a")));
        assert_eq!(
            resolve_path(r"rel\x"),
            Ok(PathBuf::from(r"D:\launch\rel\x"))
        );
        assert_eq!(resolve_path(r"~\x"), Ok(PathBuf::from(r"C:\Users\u\x")));
        assert_eq!(
            resolve_command(r"a\b"),
            Ok(CommandTarget::Path(PathBuf::from(r"D:\launch\a\b")))
        );
        assert_eq!(
            resolve_command("C:zsh"),
            Ok(CommandTarget::Path(PathBuf::from(r"C:\work\zsh")))
        );
    }

    /// 드라이브 상대는 실행 폴더의 드라이브면 실행 폴더, 다른 드라이브면 고정 표 기준이다. 실행 폴더가
    /// 없으면 현재 드라이브를 가를 수 없어 모두 실패한다.
    #[test]
    fn drive_relative_inputs_follow_the_launch_dir_and_the_table() {
        let _d = Drives::new(&[('C', r"C:\work"), ('D', r"D:\stale")]);
        {
            let _s = Scope::known(Path::new(r"D:\launch"));
            assert_eq!(resolve_path("D:x"), Ok(PathBuf::from(r"D:\launch\x")));
            assert_eq!(resolve_path("d:x"), Ok(PathBuf::from(r"D:\launch\x")));
            assert_eq!(resolve_path("C:"), Ok(PathBuf::from(r"C:\work")));
            assert_eq!(resolve_path("E:a"), Ok(PathBuf::from(r"E:\a")));
        }
        {
            let _s = Scope::new(LaunchDir::Unavailable("gone".into()), None);
            assert_eq!(
                resolve_path("C:a"),
                Err(PathResolveError::LaunchDirUnavailable("gone".into()))
            );
        }
    }

    /// 루트 상대는 실행 폴더 첫 성분의 드라이브·UNC 접두(verbatim 포함) 아래다. 루트를 꺼낼 수 없는
    /// 접두나 실행 폴더가 없으면 실패한다.
    #[test]
    fn rooted_inputs_follow_the_launch_dir_root() {
        for (launch, expected) in [
            (r"D:\launch", r"D:\a\b"),
            (r"d:\launch", r"d:\a\b"),
            (r"\\?\D:\launch", r"D:\a\b"),
            (r"\\srv\share\dir", r"\\srv\share\a\b"),
            (r"\\?\UNC\srv\share\dir", r"\\srv\share\a\b"),
        ] {
            let _s = Scope::known(Path::new(launch));
            assert_eq!(
                resolve_path(r"\a\b"),
                Ok(PathBuf::from(expected)),
                "{launch}"
            );
            // `/a/b`는 한 글자 MSYS 드라이브(`A:\b`)라 루트 상대의 `/` 꼴은 섞인 구분자로 본다.
            assert_eq!(
                resolve_path(r"\a/b"),
                Ok(PathBuf::from(expected)),
                "{launch}"
            );
        }
        {
            let _s = Scope::known(Path::new(r"\\.\pipe\x"));
            assert!(matches!(
                resolve_path(r"\a"),
                Err(PathResolveError::LaunchDirUnavailable(_))
            ));
        }
        {
            let _s = Scope::new(LaunchDir::Unavailable("gone".into()), None);
            assert_eq!(
                resolve_path(r"\a"),
                Err(PathResolveError::LaunchDirUnavailable("gone".into()))
            );
        }
    }

    /// 명시 기준의 루트도 그 기준의 접두다.
    #[test]
    fn rooted_inputs_follow_an_explicit_base_root() {
        let _s = Scope::known(Path::new(r"D:\launch"));
        assert_eq!(
            resolve_path_against(r"\a", Path::new(r"E:\base")),
            Ok(PathBuf::from(r"E:\a"))
        );
        assert_eq!(
            resolve_path_against(r"\a", Path::new(r"\\srv\share\dir")),
            Ok(PathBuf::from(r"\\srv\share\a"))
        );
        assert_eq!(
            resolve_command_against(r"\bin\bash.exe", Path::new(r"E:\base")),
            Ok(CommandTarget::Path(PathBuf::from(r"E:\bin\bash.exe")))
        );
    }

    /// 명시 기준은 자기 드라이브의 현재 폴더를 대신하고, 다른 드라이브는 실행 폴더·고정 표 기준이다.
    /// 상대 기준은 먼저 실행 폴더 기준으로 풀고, 유니코드가 아닌 기준은 지금처럼 `Invalid`다.
    #[test]
    fn explicit_bases_replace_only_their_own_drive() {
        use std::os::windows::ffi::OsStringExt;
        let _s = Scope::known(Path::new(r"D:\launch"));
        let _d = Drives::new(&[('C', r"C:\work")]);
        let base = Path::new(r"E:\base");
        assert_eq!(
            resolve_path_against("E:x", base),
            Ok(PathBuf::from(r"E:\base\x"))
        );
        assert_eq!(
            resolve_path_against("C:x", base),
            Ok(PathBuf::from(r"C:\work\x"))
        );
        assert_eq!(
            resolve_path_against("D:x", base),
            Ok(PathBuf::from(r"D:\launch\x"))
        );
        assert_eq!(
            resolve_command_against("E:zsh", base),
            Ok(CommandTarget::Path(PathBuf::from(r"E:\base\zsh")))
        );
        assert_eq!(
            resolve_path_against("D:x", Path::new("rel")),
            Ok(PathBuf::from(r"D:\launch\rel\x"))
        );
        let wide: Vec<u16> = r"E:\base".encode_utf16().chain([0xD800]).collect();
        let odd = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        assert_eq!(
            resolve_path_against("E:x", &odd),
            Err(PathResolveError::Invalid)
        );
    }

    #[test]
    fn repeated_separators_after_tilde_stay_under_home_on_windows() {
        let _s = Scope::new(
            LaunchDir::Known(PathBuf::from(r"D:\launch")),
            Some(PathBuf::from(r"C:\Users\u")),
        );
        assert_eq!(
            resolve_path(r"~\\bin\bash.exe"),
            Ok(PathBuf::from(r"C:\Users\u\bin\bash.exe"))
        );
    }

    /// `root` 아래 `own`과 `next` 두 폴더에 bash.exe를 두고 PATH를 `[entry, root\\next]`로 찾는다.
    fn search_with_entry(root: &Path, entry: &str) -> PathBuf {
        for sub in ["own", "next"] {
            std::fs::create_dir_all(root.join_local(sub)).expect("mkdir");
            std::fs::write(root.join_local(sub).join_local("bash.exe"), "").expect("write");
        }
        let target = resolve_command("bash.exe").expect("classify");
        let path =
            std::env::join_paths([PathBuf::from(entry), root.join_local("next")]).expect("join");
        locate_command_in(&target, &path).expect("found")
    }

    /// 드라이브 상대 PATH 항목(`C:own`)은 고정한 드라이브 폴더 아래에서 찾고 뒤 항목보다 앞선다.
    #[test]
    fn a_drive_relative_path_entry_is_searched() {
        let root = tempfile::tempdir().expect("tempdir");
        let _s = Scope::known(root.path());
        let text = root.path().to_str().expect("unicode tempdir");
        let found = search_with_entry(root.path(), &format!("{}own", &text[..2]));
        assert!(found.is_absolute());
        assert_eq!(found, root.path().join_local("own").join_local("bash.exe"));
    }

    /// 루트 상대 PATH 항목(`\\…\\own`)은 실행 폴더의 루트 아래에서 찾고 뒤 항목보다 앞선다.
    #[test]
    fn a_rooted_path_entry_is_searched() {
        let root = tempfile::tempdir().expect("tempdir");
        let _s = Scope::known(root.path());
        let text = root.path().join_local("own");
        let text = text.to_str().expect("unicode tempdir");
        assert!(text.as_bytes()[1] == b':', "{text}");
        let found = search_with_entry(root.path(), &text[2..]);
        assert!(found.is_absolute());
        assert_eq!(found, root.path().join_local("own").join_local("bash.exe"));
    }

    /// 드라이브·UNC가 아닌 verbatim 명시 기준(`\\?\Volume{…}\dir`)은 루트를 꺼낼 수 없다. 루트 상대 입력과
    /// PATH 항목은 실행 폴더의 루트로 대신하지 않고 실패·건너뛴다. 일반 상대는 그 기준 아래다.
    #[test]
    fn an_explicit_verbatim_volume_base_has_no_root() {
        let root = tempfile::tempdir().expect("tempdir");
        for sub in ["own", "next"] {
            std::fs::create_dir_all(root.path().join_local(sub)).expect("mkdir");
            std::fs::write(root.path().join_local(sub).join_local("bash.exe"), "").expect("write");
        }
        let _s = Scope::known(root.path());
        let base = Path::new(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\dir");
        let no_root = |r: Result<PathBuf, PathResolveError>| matches!(r, Err(PathResolveError::LaunchDirUnavailable(why)) if why.contains("no drive or share root"));
        assert!(no_root(resolve_path_against(r"\x", base)));
        assert!(matches!(
            resolve_command_against(r"\bin\bash.exe", base),
            Err(PathResolveError::LaunchDirUnavailable(_))
        ));
        assert_eq!(resolve_path_against("x", base), Ok(base.join_local("x")));
        let own = root.path().join_local("own");
        let own = own.to_str().expect("unicode tempdir");
        assert!(own.as_bytes()[1] == b':', "{own}");
        let path = std::env::join_paths([PathBuf::from(&own[2..]), root.path().join_local("next")])
            .expect("join");
        let target = resolve_command("bash.exe").expect("classify");
        assert_eq!(
            locate_command_in_against(&target, &path, base).expect("found"),
            root.path().join_local("next").join_local("bash.exe")
        );
    }

    /// 유니코드가 아닌 명시 기준은 기준 없음으로 바뀐다. 상대·드라이브 상대·루트 상대 PATH 항목은 건너뛰고
    /// 절대 항목과 이미 풀린 `Path` 대상은 그대로 처리한다.
    #[test]
    fn locating_against_a_base_without_unicode_keeps_absolute_entries() {
        use std::os::windows::ffi::OsStringExt;
        let root = tempfile::tempdir().expect("tempdir");
        for sub in ["other", "abs"] {
            std::fs::create_dir_all(root.path().join_local(sub)).expect("mkdir");
            std::fs::write(root.path().join_local(sub).join_local("bash.exe"), "").expect("write");
        }
        let _s = Scope::known(&root.path().join_local("other"));
        let wide: Vec<u16> = r"E:\base".encode_utf16().chain([0xD800]).collect();
        let odd = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        let other = root.path().join_local("other");
        let other = other.to_str().expect("unicode tempdir");
        let abs = root.path().join_local("abs");
        let path = std::env::join_paths([
            PathBuf::from(&other[..2]),
            PathBuf::from(&other[2..]),
            PathBuf::from(""),
            abs.clone(),
        ])
        .expect("join");
        let expected = abs.join_local("bash.exe");
        let target = resolve_command("bash.exe").expect("classify");
        assert_eq!(
            locate_command_in_against(&target, &path, &odd).expect("found"),
            expected
        );
        let direct = CommandTarget::Path(expected.clone());
        assert_eq!(
            locate_command_in_against(&direct, &path, &odd).expect("found"),
            expected
        );
    }

    /// 다른 드라이브의 드라이브 상대 PATH 항목은 고정 표의 그 칸에서 찾는다. 칸이 모름이면 그 항목만
    /// 건너뛰고 실행 폴더로 대신하지 않는다.
    #[test]
    fn a_path_entry_on_another_drive_follows_its_table_cell() {
        let root = tempfile::tempdir().expect("tempdir");
        bash_in(root.path(), &["own", "next", r"launch\own"]);
        let _s = Scope::known(&root.path().join_local("launch"));
        let other = other_drive(drive_of(root.path()));
        let root_text = root.path().to_str().expect("unicode tempdir");
        let entry = PathBuf::from(format!("{other}:own"));
        let next = root.path().join_local("next");
        {
            let _d = Drives::new(&[(other, root_text)]);
            assert_eq!(
                search(&[entry.clone(), next.clone()]),
                Ok(root.path().join_local("own").join_local("bash.exe"))
            );
        }
        {
            let _d = Drives::set(DriveDirs::from_pairs(&[]).with_unknown(other, "unreadable"));
            assert_eq!(
                search(&[entry, next.clone()]),
                Ok(next.join_local("bash.exe"))
            );
        }
    }

    /// 유효한 명시 기준은 상대 PATH 항목의 기준이고 실행 폴더를 쓰지 않는다.
    #[test]
    fn locating_against_a_valid_base_uses_that_base() {
        let root = tempfile::tempdir().expect("tempdir");
        bash_in(root.path(), &[r"launch\rel", r"base\rel"]);
        let _s = Scope::known(&root.path().join_local("launch"));
        let target = resolve_command("bash.exe").expect("classify");
        assert_eq!(
            locate_command_in_against(&target, OsStr::new("rel"), &root.path().join_local("base")),
            Ok(root
                .path()
                .join_local("base")
                .join_local("rel")
                .join_local("bash.exe"))
        );
    }

    /// 명시 기준은 PATH의 드라이브 상대(자기 드라이브)와 루트 상대 항목의 기준도 된다. 실행 폴더가 없어도
    /// 그 항목을 찾고 뒤 항목보다 앞선다.
    #[test]
    fn an_explicit_base_anchors_drive_relative_and_rooted_entries() {
        let root = tempfile::tempdir().expect("tempdir");
        bash_in(root.path(), &[r"base\own", "rooted", "next"]);
        let _s = Scope::new(LaunchDir::Unavailable("gone".into()), None);
        let base = root.path().join_local("base");
        let drive = drive_of(&base);
        let target = resolve_command("bash.exe").expect("classify");
        let next = root.path().join_local("next");
        let drive_relative =
            std::env::join_paths([PathBuf::from(format!("{drive}:own")), next.clone()])
                .expect("join");
        assert_eq!(
            locate_command_in_against(&target, &drive_relative, &base),
            Ok(base.join_local("own").join_local("bash.exe"))
        );
        let rooted = root.path().join_local("rooted");
        let rooted = rooted.to_str().expect("unicode tempdir");
        let rooted =
            std::env::join_paths([PathBuf::from(&rooted[2..]), next.clone()]).expect("join");
        assert_eq!(
            locate_command_in_against(&target, &rooted, &base),
            Ok(root.path().join_local("rooted").join_local("bash.exe"))
        );
    }

    /// 유니코드가 아닌 실행 폴더에서도 일반 상대·빈 PATH 항목은 그 폴더에 붙여 찾는다.
    #[test]
    fn a_launch_dir_without_unicode_still_searches_plain_and_empty_entries() {
        use std::os::windows::ffi::OsStringExt;
        let root = tempfile::tempdir().expect("tempdir");
        let name: Vec<u16> = "odd".encode_utf16().chain([0xD800]).collect();
        let odd = root.path().join_local(std::ffi::OsString::from_wide(&name));
        bash_in(&odd, &["", "rel"]);
        let _s = Scope::known(&odd);
        let empty = root.path().join_local("empty");
        std::fs::create_dir_all(&empty).expect("mkdir");
        assert_eq!(
            search(&[PathBuf::from("rel"), empty.clone()]),
            Ok(odd.join_local("rel").join_local("bash.exe"))
        );
        let target = resolve_command("bash.exe").expect("classify");
        let path = std::ffi::OsString::from(format!(";{}", empty.display()));
        assert_eq!(
            locate_command_in(&target, &path),
            Ok(odd.join_local("bash.exe"))
        );
    }

    /// PATH 항목 `~`는 홈으로 펴지 않고 기준 아래 이름이 `~`인 폴더다.
    #[test]
    fn a_tilde_path_entry_is_the_folder_named_tilde() {
        let root = tempfile::tempdir().expect("tempdir");
        bash_in(root.path(), &[r"launch\~", "home"]);
        let _s = Scope::new(
            LaunchDir::Known(root.path().join_local("launch")),
            Some(root.path().join_local("home")),
        );
        assert_eq!(
            search(&[PathBuf::from("~")]),
            Ok(root
                .path()
                .join_local("launch")
                .join_local("~")
                .join_local("bash.exe"))
        );
    }

    /// UNC 실행 폴더의 서버·공유 이름이 유니코드가 아니면 루트를 꺼낼 수 없어 루트 상대 입력은 실패한다.
    #[test]
    fn a_rooted_input_needs_a_unicode_share_root() {
        use std::os::windows::ffi::OsStringExt;
        let wide: Vec<u16> = r"\\srv"
            .encode_utf16()
            .chain([0xD800])
            .chain(r"\share\dir".encode_utf16())
            .collect();
        let _s = Scope::known(&PathBuf::from(std::ffi::OsString::from_wide(&wide)));
        assert!(matches!(
            resolve_path(r"\a"),
            Err(PathResolveError::LaunchDirUnavailable(why)) if why.contains("root is not valid Unicode")
        ));
    }

    /// 유니코드로 표현할 수 없는 실행 폴더는 손실 변환하지 않는다. 상대 입력은 실패하고 절대 입력과
    /// 이름은 그대로 해석한다.
    #[test]
    fn a_launch_dir_without_unicode_rejects_only_relative_inputs() {
        use std::os::windows::ffi::OsStringExt;
        let wide: Vec<u16> = r"D:\launch".encode_utf16().chain([0xD800]).collect();
        let dir = PathBuf::from(std::ffi::OsString::from_wide(&wide));
        assert!(dir.to_str().is_none());
        let _s = Scope::known(&dir);
        let _d = Drives::new(&[('Y', r"Y:\work")]);
        assert!(matches!(
            resolve_path(r".\bin\bash.exe"),
            Err(PathResolveError::LaunchDirUnavailable(_))
        ));
        // 실행 드라이브의 드라이브 상대는 실행 폴더가 필요해 실패하고, 다른 드라이브는 표로 풀린다.
        assert!(matches!(
            resolve_path("D:a"),
            Err(PathResolveError::LaunchDirUnavailable(_))
        ));
        assert_eq!(resolve_path("Y:a"), Ok(PathBuf::from(r"Y:\work\a")));
        // 루트 상대는 실행 폴더의 이름이 아니라 접두만 쓰므로 풀린다.
        assert_eq!(resolve_path(r"\a"), Ok(PathBuf::from(r"D:\a")));
        assert!(matches!(
            resolve_command(r".\bin\bash.exe"),
            Err(PathResolveError::LaunchDirUnavailable(_))
        ));
        assert_eq!(resolve_path(r"C:\a"), Ok(PathBuf::from(r"C:\a")));
        assert_eq!(
            resolve_command("bash"),
            Ok(CommandTarget::Search("bash".into()))
        );
    }

    #[test]
    fn a_bare_name_gets_executable_extensions_on_path() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(root.path().join_local("bash.exe"), "").expect("write");
        let _s = Scope::known(root.path());
        let target = resolve_command("bash").expect("classify");
        let found = locate_command_in(&target, root.path().as_os_str()).expect("found");
        // 후보 이름은 PATHEXT 표기(보통 대문자 .EXE)를 따르고 NTFS는 대소문자를 가리지 않으므로
        // 파일 이름은 대소문자를 무시해 비교한다.
        assert_eq!(found.parent(), Some(root.path()));
        let name = found
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf-8 name");
        assert!(name.eq_ignore_ascii_case("bash.exe"), "{name}");
    }
}

#[test]
fn fixed_os_home_and_display_use_the_same_override() {
    let root = tempfile::tempdir().unwrap();
    let _scope = Scope::known(root.path());
    let home = root.path().join_local("home");
    assert_eq!(crate::path::os_home_dir().as_ref(), Some(&home));
    assert_eq!(resolve_path("~").unwrap(), home);
    assert_eq!(crate::path::tilde_abbreviate(&home), "~/");
}

#[cfg(unix)]
#[test]
fn absolute_native_keeps_parent_traversal_after_a_link() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let _scope = Scope::known(root.path());
    let dir = root.path().join_local("target");
    let nested = dir.join_local("nested");
    std::fs::create_dir_all(&nested).unwrap();
    symlink(&nested, root.path().join_local("link")).unwrap();
    let path = absolute_native("link/..").unwrap();
    assert_eq!(path, root.path().join_local("link/.."));
    assert_eq!(
        canonical_native(path).unwrap(),
        canonical_native(dir).unwrap()
    );
    assert!(absolute_native("").is_err());
}
