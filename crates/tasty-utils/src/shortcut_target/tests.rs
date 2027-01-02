use super::*;
use crate::local_path::LocalPathExt as _;
use std::sync::Mutex;

#[test]
fn only_a_lnk_extension_in_any_case_is_a_shortcut_name() {
    for name in ["a.lnk", "한글 이름.LNK", "a.Lnk"] {
        assert!(is_shortcut_name(Path::new(name)));
    }
    for name in ["a.lnk.txt", ".lnk", "a.txt"] {
        assert!(!is_shortcut_name(Path::new(name)));
    }
}

fn shell_link_header() -> [u8; 76] {
    let mut bytes = [0; 76];
    bytes[..4].copy_from_slice(&76u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x00021401u32.to_le_bytes());
    bytes[12] = 0xc0;
    bytes[19] = 0x46;
    bytes
}

#[test]
fn header_check_separates_shell_links_from_plain_text() {
    let mut bytes = shell_link_header();
    assert!(is_shell_link_header(&bytes));
    assert!(!is_shell_link_header(&bytes[..75]));
    bytes[0] = 0;
    assert!(!is_shell_link_header(&bytes));
    bytes[0] = 76;
    bytes[19] = 0;
    assert!(!is_shell_link_header(&bytes));
    assert!(!is_shell_link_header(&[b'x'; 76]));
}

fn absolute(name: &str) -> PathBuf {
    let root = if cfg!(windows) { r"C:\test" } else { "/test" };
    Path::new(root).join_local(name)
}

#[test]
fn a_chain_ends_at_the_first_target_that_is_not_a_shortcut() {
    let first = absolute("start.lnk");
    let mut steps = [absolute("next.LNK"), absolute("file")].into_iter();
    assert_eq!(
        follow_chain(&first, |_| Ok(true), |_| Ok(steps.next().unwrap())),
        Ok(ShortcutTarget::Target(absolute("file")))
    );
    let folder = absolute("folder.lnk");
    assert_eq!(
        follow_chain(&first, |p| Ok(p != folder), |_| Ok(folder.clone())),
        Ok(ShortcutTarget::Target(folder))
    );
    assert_eq!(
        follow_chain(
            &first,
            |_| Ok(true),
            |p| {
                if p == first {
                    Ok(absolute("bad.lnk"))
                } else {
                    Err(ShortcutError::Corrupt)
                }
            }
        ),
        Err(ShortcutError::Corrupt)
    );
    assert_eq!(
        follow_chain(
            &first,
            |p| {
                if p == first {
                    Ok(true)
                } else {
                    Err(ShortcutError::LinkMissing)
                }
            },
            |_| Ok(absolute("lost.lnk"))
        ),
        Err(ShortcutError::TargetMissing(absolute("lost.lnk")))
    );
}

#[test]
fn a_cycle_is_a_loop_and_a_long_chain_stops_at_the_limit() {
    let start = absolute("start.lnk");
    assert_eq!(
        follow_chain(&start, |_| Ok(true), |_| Ok(absolute("START.LNK"))),
        Err(ShortcutError::Loop)
    );
    for count in [8, 9] {
        let mut reads = 0;
        let result = follow_chain(
            &start,
            |_| Ok(true),
            |_| {
                reads += 1;
                Ok(if reads == count {
                    absolute("end")
                } else {
                    absolute(&format!("{reads}.lnk"))
                })
            },
        );
        assert_eq!(reads, 8);
        if count == 8 {
            assert_eq!(result, Ok(ShortcutTarget::Target(absolute("end"))));
        } else {
            assert_eq!(result, Err(ShortcutError::TooManyLinks));
        }
    }
}

#[test]
fn a_relative_input_is_refused() {
    assert_eq!(
        follow_chain(Path::new("a.lnk"), |_| unreachable!(), |_| unreachable!()),
        Err(ShortcutError::NotAbsolute)
    );
}

#[cfg(not(windows))]
#[test]
fn other_platforms_do_not_read_the_file() {
    assert_eq!(
        shortcut_target(&absolute("x.lnk")),
        Ok(ShortcutTarget::NotShortcut)
    );
}

// 동시에 실행되는 시험이 서로의 작업 자리를 차지하지 않게 한다.
static REQUESTS: Mutex<()> = Mutex::new(());

#[test]
fn a_finished_read_wakes_once_and_returns_its_result() {
    let _guard = REQUESTS.lock().unwrap();
    let (wake, wakes) = channel();
    crate::loop_thread::mark();
    let mut read = read_shortcut_target(absolute("file"), move || wake.send(()).unwrap());
    wakes.recv().unwrap();
    assert_eq!(read.poll(), Some(Ok(ShortcutTarget::NotShortcut)));
    assert!(read.poll().is_none());
    assert!(wakes.recv().is_err());
}

#[test]
fn a_dropped_request_discards_the_result() {
    let _guard = REQUESTS.lock().unwrap();
    let (release, blocked) = channel();
    let (wake, wakes) = channel();
    let read = read_with(
        absolute("x.lnk"),
        move |_| {
            blocked.recv().unwrap();
            Ok(ShortcutTarget::NotShortcut)
        },
        move || wake.send(()).unwrap(),
    );
    drop(read);
    release.send(()).unwrap();
    wakes.recv().unwrap();
    assert_eq!(ACTIVE.load(Ordering::Relaxed), 0);
}

#[test]
fn a_panicking_worker_is_reported_as_lost() {
    let _guard = REQUESTS.lock().unwrap();
    let (wake, wakes) = channel();
    let mut read = read_with(
        absolute("x.lnk"),
        |_| panic!("worker failed"),
        move || wake.send(()).unwrap(),
    );
    wakes.recv().unwrap();
    assert_eq!(read.poll(), Some(Err(ShortcutError::WorkerLost)));
    assert_eq!(ACTIVE.load(Ordering::Relaxed), 0);
}

#[test]
fn requests_past_the_limit_are_refused_until_one_ends() {
    let _guard = REQUESTS.lock().unwrap();
    let mut pending = Vec::new();
    for _ in 0..4 {
        let (release, blocked) = channel();
        let (wake, wakes) = channel();
        let mut read = read_with(
            absolute("x.lnk"),
            move |_| {
                blocked.recv().unwrap();
                Ok(ShortcutTarget::NotShortcut)
            },
            move || wake.send(()).unwrap(),
        );
        assert!(read.poll().is_none());
        pending.push((release, wakes, read));
    }
    let mut refused = read_shortcut_target(absolute("file"), || {});
    assert_eq!(refused.poll(), Some(Err(ShortcutError::Busy)));

    let finish =
        |(release, wakes, mut read): (std::sync::mpsc::Sender<()>, Receiver<()>, ShortcutRead)| {
            release.send(()).unwrap();
            wakes.recv().unwrap();
            assert_eq!(read.poll(), Some(Ok(ShortcutTarget::NotShortcut)));
        };
    finish(pending.pop().unwrap());
    let (wake, wakes) = channel();
    let mut next = read_shortcut_target(absolute("file"), move || wake.send(()).unwrap());
    wakes.recv().unwrap();
    assert_eq!(next.poll(), Some(Ok(ShortcutTarget::NotShortcut)));
    pending.into_iter().for_each(finish);
}

#[cfg(windows)]
mod windows_platform {
    use super::*;
    use crate::shortcut_target::windows::{read_one, write_link};
    use std::fs;
    use std::io::{self, Write as _};
    use std::os::windows::ffi::OsStrExt;
    use tempfile::TempDir;

    fn sandbox() -> TempDir {
        tempfile::Builder::new()
            .prefix("바로가기 시험 ")
            .tempdir()
            .unwrap()
    }

    fn make_link(link: &Path, target: &Path) {
        write_link(link, target, "", link.parent().unwrap(), target);
    }

    fn check(link: &Path, expected: &Path) {
        assert_eq!(
            shortcut_target(link),
            Ok(ShortcutTarget::Target(expected.to_owned()))
        );
    }

    #[test]
    fn file_and_folder_shortcuts_return_their_targets() {
        let temp = sandbox();
        let file = temp.path().join_local("빈 파일.txt");
        let folder = temp.path().join_local("새 폴더");
        fs::write(&file, []).unwrap();
        fs::create_dir(&folder).unwrap();
        for (name, target) in [("파일.lnk", file), ("폴더.lnk", folder)] {
            let link = temp.path().join_local(name);
            make_link(&link, &target);
            check(&link, &target);
        }
    }

    #[test]
    fn an_uppercase_extension_is_read() {
        let temp = sandbox();
        let target = temp.path().join_local("대상");
        fs::write(&target, []).unwrap();
        let link = temp.path().join_local("링크.LNK");
        make_link(&link, &target);
        check(&link, &target);
    }

    #[test]
    fn arguments_working_folder_and_icon_stay_out_of_the_target() {
        let temp = sandbox();
        let target = temp.path().join_local("git-bash.exe");
        let icon = temp.path().join_local("다른 아이콘.ico");
        let link = temp.path().join_local("Git Bash.lnk");
        fs::write(&target, []).unwrap();
        fs::write(&icon, []).unwrap();
        write_link(&link, &target, "--cd-to-home", temp.path(), &icon);
        check(&link, &target);
    }

    #[test]
    fn a_moved_shortcut_finds_its_target_beside_it() {
        let temp = sandbox();
        let before = temp.path().join_local("원래 폴더");
        let after = temp.path().join_local("옮긴 폴더");
        fs::create_dir(&before).unwrap();
        let target = before.join_local("대상");
        fs::write(&target, []).unwrap();
        make_link(&before.join_local("상대.lnk"), &target);
        fs::rename(before, &after).unwrap();
        let link = after.join_local("상대.lnk");
        let saved = fs::read(&link).unwrap();
        check(&link, &after.join_local("대상"));
        assert_eq!(fs::read(&link).unwrap(), saved);
    }

    #[test]
    fn a_shortcut_with_only_a_relative_path_finds_its_target_beside_it() {
        let temp = sandbox();
        let target = temp.path().join_local("대상 파일.txt");
        let link = temp.path().join_local("상대 경로만.lnk");
        fs::write(&target, []).unwrap();

        let mut bytes = shell_link_header().to_vec();
        bytes[0x14] = 0x08 | 0x80; // HasRelativePath | IsUnicode
        let relative: Vec<u16> = r".\대상 파일.txt".encode_utf16().collect();
        bytes.extend(u16::try_from(relative.len()).unwrap().to_le_bytes());
        bytes.extend(relative.into_iter().flat_map(u16::to_le_bytes));
        bytes.extend(0u32.to_le_bytes()); // TerminalBlock
        fs::write(&link, bytes).unwrap();

        check(&link, &target);
        fs::remove_file(&target).unwrap();
        assert!(shortcut_target(&link).is_err());
    }

    #[test]
    fn a_deleted_target_is_reported_with_its_path() {
        let temp = sandbox();
        let target = temp.path().join_local("지울 파일");
        let link = temp.path().join_local("링크.lnk");
        assert_eq!(shortcut_target(&link), Err(ShortcutError::LinkMissing));
        fs::write(&target, []).unwrap();
        make_link(&link, &target);
        fs::remove_file(&target).unwrap();
        assert_eq!(
            shortcut_target(&link),
            Err(ShortcutError::TargetMissing(target))
        );
    }

    #[test]
    fn plain_text_in_a_lnk_file_is_corrupt() {
        let temp = sandbox();
        let link = temp.path().join_local("가짜.lnk");
        for text in ["plain text", &"x".repeat(76)] {
            fs::write(&link, text).unwrap();
            assert_eq!(shortcut_target(&link), Err(ShortcutError::Corrupt));
        }
    }

    #[test]
    fn a_plain_file_and_filesystem_links_are_not_shortcuts() {
        let temp = sandbox();
        let file = temp.path().join_local("일반 파일.txt");
        let folder = temp.path().join_local("폴더.lnk");
        let symlink = temp.path().join_local("x.lnk");
        fs::write(&file, []).unwrap();
        fs::create_dir(&folder).unwrap();
        for path in [&file, &folder] {
            assert_eq!(shortcut_target(path), Ok(ShortcutTarget::NotShortcut));
        }
        match std::os::windows::fs::symlink_file(&file, &symlink) {
            Ok(()) => assert_eq!(shortcut_target(&symlink), Ok(ShortcutTarget::NotShortcut)),
            Err(e) if e.kind() == ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) => {
                writeln!(io::stderr(), "skipping symlink without creation privilege")
                    .expect("write stderr");
            }
            Err(e) => panic!("creating symlink failed: {e}"),
        }
    }

    // Shell은 .lnk를 저장할 때 중간 링크를 없애거나 저장을 거부한다. 시험 폴더의
    // 일반 파일로 먼저 저장한 뒤 ANSI·UTF-16 파일명을 길이와 오프셋 변화 없이 바꾼다.
    fn make_intermediate_link(link: &Path, next: &Path) {
        let placeholder = next.with_extension("dat");
        fs::write(&placeholder, []).unwrap();
        make_link(link, &placeholder);
        fs::remove_file(&placeholder).unwrap();

        let old = placeholder.file_name().unwrap().to_str().unwrap();
        let new = next.file_name().unwrap().to_str().unwrap();
        assert!(old.is_ascii() && new.is_ascii());
        let wide = |text: &str| {
            text.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let (old_wide, new_wide) = (wide(old), wide(new));
        let mut bytes = fs::read(link).unwrap();
        let mut replaced = false;
        for (from, to) in [
            (old.as_bytes(), new.as_bytes()),
            (old_wide.as_slice(), new_wide.as_slice()),
        ] {
            assert_eq!(from.len(), to.len());
            for start in 0..=bytes.len() - from.len() {
                let part = &mut bytes[start..start + from.len()];
                if part.eq_ignore_ascii_case(from) {
                    part.copy_from_slice(to);
                    replaced = true;
                }
            }
        }
        assert!(replaced);
        // ShellLinkHeader.LinkFlags에도 다른 바로가기를 가리킬 수 있다고 기록한다.
        let allow = ::windows::Win32::UI::Shell::SLDF_ALLOW_LINK_TO_LINK.0 as u32;
        let flags = u32::from_le_bytes(bytes[0x14..0x18].try_into().unwrap()) | allow;
        bytes[0x14..0x18].copy_from_slice(&flags.to_le_bytes());
        fs::write(link, bytes).unwrap();
        let saved = fs::read(link).unwrap();
        let stored = u32::from_le_bytes(saved[0x14..0x18].try_into().unwrap());
        assert_eq!(stored & allow, allow);
    }

    #[test]
    fn chained_shortcuts_reach_the_last_target_and_a_cycle_is_a_loop() {
        let temp = sandbox();
        let target = temp.path().join_local("마지막 파일");
        let first = temp.path().join_local("hop1.lnk");
        let second = temp.path().join_local("hop2.lnk");
        fs::write(&target, []).unwrap();
        make_link(&second, &target);
        make_intermediate_link(&first, &second);
        assert_eq!(read_one(&first).unwrap(), second);
        check(&first, &target);
        fs::remove_file(&second).unwrap();
        make_intermediate_link(&second, &first);
        assert_eq!(read_one(&second).unwrap(), first);
        assert_eq!(shortcut_target(&first), Err(ShortcutError::Loop));
    }

    #[test]
    fn reading_leaves_the_shortcut_and_target_unchanged() {
        let temp = sandbox();
        let target = temp.path().join_local("문서.txt");
        let link = temp.path().join_local("읽기 전용.lnk");
        fs::write(&target, "보존할 내용").unwrap();
        make_link(&link, &target);
        let snapshot = |path: &Path| {
            (
                fs::read(path).unwrap(),
                fs::metadata(path).unwrap().modified().unwrap(),
            )
        };
        let before = (snapshot(&link), snapshot(&target));
        check(&link, &target);
        assert_eq!((snapshot(&link), snapshot(&target)), before);
    }

    #[test]
    fn a_long_shortcut_path_is_read_whole_or_refused() {
        let temp = sandbox();
        let target = temp.path().join_local("대상");
        let link = temp.path().join_local("짧은.lnk");
        fs::write(&target, []).unwrap();
        make_link(&link, &target);
        let folder = temp
            .path()
            .join_local("가".repeat(150))
            .join_local("나".repeat(120));
        fs::create_dir_all(&folder).unwrap();
        let long = folder.join_local("긴 경로.lnk");
        assert!(long.as_os_str().encode_wide().count() > 260);
        fs::rename(link, &long).unwrap();
        match shortcut_target(&long) {
            Err(ShortcutError::TooLong) => {}
            result => assert_eq!(result, Ok(ShortcutTarget::Target(target))),
        }
    }

    #[test]
    #[ignore = "reads the installed Git Bash Start Menu shortcut for comparison with Properties"]
    fn start_menu_git_bash_shortcut_reads_without_arguments() {
        let mut found = false;
        for variable in ["ProgramData", "APPDATA"] {
            let Some(base) = std::env::var_os(variable) else {
                continue;
            };
            let link = PathBuf::from(base)
                .join_local(r"Microsoft\Windows\Start Menu\Programs\Git\Git Bash.lnk");
            if !link.try_exists().unwrap() {
                continue;
            }
            found = true;
            let ShortcutTarget::Target(path) = shortcut_target(&link).unwrap() else {
                panic!("expected a Shell link");
            };
            writeln!(
                io::stdout(),
                "{variable} Git Bash target: {}",
                path.display()
            )
            .expect("write stdout");
            assert!(path.try_exists().unwrap());
            assert!(!path.to_string_lossy().contains("--cd-to-home"));
        }
        if !found {
            writeln!(
                io::stderr(),
                "skipping because no Git Bash shortcut was found"
            )
            .expect("write stderr");
        }
    }
}
