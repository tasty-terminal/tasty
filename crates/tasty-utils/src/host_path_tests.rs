//! 원격 경로 문법 시험. 문자열 연산이라 어느 OS에서 돌려도 두 문법을 같은 결과로 잰다.
//! 기대값은 문자열로 비교한다. `PathBuf` 비교는 Windows에서 `/`와 `\`를 같게 봐 회귀를 놓친다.

use super::{PathSyntax, RemotePath};

const P: PathSyntax = PathSyntax::Posix;
const W: PathSyntax = PathSyntax::Windows;

fn rp(syntax: PathSyntax, raw: &str) -> RemotePath {
    RemotePath::new(syntax, raw)
}

#[test]
fn the_shape_guess_reads_drive_unc_and_backslash_as_windows_and_root_or_tilde_as_posix() {
    let table: &[(&str, PathSyntax)] = &[
        ("C:/Users", W),
        (r"C:\", W),
        (r"\\server", W),
        (r"\\server\share\dir", W),
        (r"x\y", W),
        ("/", P),
        ("~", P),
        ("~/docs", P),
        ("/home/u", P),
        (r"/home/a\b", P),
        ("docs", P),
        ("", P),
    ];
    for (raw, want) in table {
        assert_eq!(PathSyntax::guess(raw), *want, "{raw:?}");
    }
}

#[test]
fn the_wire_value_reads_back_and_an_unknown_value_is_none() {
    for syntax in [P, W] {
        assert_eq!(PathSyntax::from_wire(syntax.wire()), Some(syntax));
    }
    assert_eq!(P.wire(), "posix");
    assert_eq!(W.wire(), "windows");
    assert_eq!(PathSyntax::from_wire("vms"), None);
    assert_eq!(PathSyntax::from_wire(""), None);
}

#[test]
fn the_local_syntax_follows_the_build_os() {
    assert_eq!(PathSyntax::local(), if cfg!(windows) { W } else { P });
}

#[test]
fn a_name_joins_with_the_remote_separator_not_the_local_one() {
    let table: &[(PathSyntax, &str, &str, &str)] = &[
        (
            P,
            "/home/user/workspace/project",
            "tasty",
            "/home/user/workspace/project/tasty",
        ),
        (P, "/", "etc", "/etc"),
        (P, "/srv/", "a", "/srv/a"),
        (P, r"/srv/a\", "b", r"/srv/a\/b"),
        (P, "", "a", "a"),
        (W, r"C:\Users\u", "d", r"C:\Users\u\d"),
        (W, r"C:\", "x", r"C:\x"),
        (W, r"\\h\s\", "x", r"\\h\s\x"),
        (W, "C:/Users/me", "x", r"C:/Users/me\x"),
        (W, "C:/Users/", "x", "C:/Users/x"),
    ];
    for (syntax, dir, name, want) in table {
        assert_eq!(
            rp(*syntax, dir).join(name).wire(),
            *want,
            "{dir:?} + {name:?}"
        );
        assert_eq!(rp(*syntax, dir).join(name).syntax(), *syntax);
    }
}

#[test]
fn the_home_takes_the_rest_with_its_own_separator() {
    assert_eq!(rp(P, "/home/u").under_home("").wire(), "/home/u");
    assert_eq!(rp(P, "/home/u").under_home("docs").wire(), "/home/u/docs");
    assert_eq!(
        rp(W, r"C:\Users\u").under_home("docs").wire(),
        r"C:\Users\u\docs"
    );
}

#[test]
fn only_a_bare_tilde_or_one_before_a_separator_of_the_syntax_is_the_home() {
    assert_eq!(P.home_relative("~"), Some(""));
    assert_eq!(P.home_relative("~/docs"), Some("docs"));
    assert_eq!(P.home_relative(r"~\docs"), None);
    assert_eq!(W.home_relative(r"~\docs"), Some("docs"));
    assert_eq!(W.home_relative("~/docs"), Some("docs"));
    assert_eq!(P.home_relative("~other"), None);
    assert_eq!(W.home_relative("docs"), None);
}

#[test]
fn the_parent_follows_the_remote_syntax_and_stops_at_the_root() {
    let table: &[(PathSyntax, &str, Option<&str>)] = &[
        (P, "/srv/a/notes.md", Some("/srv/a")),
        (P, "/a", Some("/")),
        (P, "/", None),
        (P, r"/srv/a\b", Some("/srv")),
        (P, "notes.md", None),
        (W, r"C:\Users\u\a.txt", Some(r"C:\Users\u")),
        (W, r"C:\a", Some(r"C:\")),
        (W, r"C:\", None),
        (W, r"C:\a\b\", Some(r"C:\a")),
        (W, "C:/a/b", Some(r"C:\a")),
        (W, r"\\host\share\a.txt", Some(r"\\host\share\")),
        (W, r"\\host\share\", None),
    ];
    for (syntax, raw, want) in table {
        let got = rp(*syntax, raw).parent();
        assert_eq!(got.as_ref().map(RemotePath::wire), *want, "{raw:?}");
    }
}

#[test]
fn the_last_name_is_read_by_the_remote_syntax() {
    let table: &[(PathSyntax, &str, Option<&str>)] = &[
        (P, "/srv/a/notes.md", Some("notes.md")),
        (P, r"/srv/a\b", Some(r"a\b")),
        (P, "/srv/a/", Some("a")),
        (P, "/", None),
        (W, r"C:\Users\u\a.txt", Some("a.txt")),
        (W, "C:/Users/u", Some("u")),
        (W, r"C:\", None),
        (W, r"\\host\share\", None),
        (W, r"\\host\share\d", Some("d")),
    ];
    for (syntax, raw, want) in table {
        assert_eq!(rp(*syntax, raw).file_name(), *want, "{raw:?}");
    }
}

#[test]
fn dots_are_resolved_lexically_with_the_syntax_separator() {
    let table: &[(PathSyntax, &str, &str)] = &[
        (P, "/srv/a/./b/../c", "/srv/a/c"),
        (P, "/srv/../../..", "/"),
        (P, "/srv//a/", "/srv/a"),
        (P, r"/srv/a\b/..", "/srv"),
        (P, "/srv/a b/한글/..", "/srv/a b"),
        (P, "a/../..", ".."),
        (P, ".", "."),
        (W, r"C:\Users\u\..\x", r"C:\Users\x"),
        (W, r"C:\..", r"C:\"),
        (W, "C:/Users/u/./docs", r"C:\Users\u\docs"),
        (W, r"C:\Users\u\a/b", r"C:\Users\u\a\b"),
        (W, r"\\host\share\dir\..\..", r"\\host\share\"),
        (W, r"\dir\..\x", r"\x"),
    ];
    for (syntax, raw, want) in table {
        assert_eq!(rp(*syntax, raw).normalize().wire(), *want, "{raw:?}");
    }
}

#[test]
fn an_absolute_path_is_one_that_does_not_need_the_current_folder() {
    let table: &[(PathSyntax, &str, bool)] = &[
        (P, "/", true),
        (P, "/srv", true),
        (P, "~", false),
        (P, r"\srv", false),
        (P, "docs", false),
        (W, r"C:\", true),
        (W, "C:/Users", true),
        (W, r"\\server\share", true),
        (W, r"\dir", true),
        (W, "C:docs", false),
        (W, "docs", false),
    ];
    for (syntax, raw, want) in table {
        assert_eq!(rp(*syntax, raw).is_absolute(), *want, "{raw:?}");
    }
}

#[test]
fn starts_with_compares_whole_parts_and_ignores_case_only_on_windows() {
    assert!(rp(P, "/srv/a/b").starts_with(&rp(P, "/srv/a")));
    assert!(rp(P, "/srv/a").starts_with(&rp(P, "/srv/a/")));
    assert!(!rp(P, "/srv/ab").starts_with(&rp(P, "/srv/a")));
    assert!(!rp(P, "/Srv/a").starts_with(&rp(P, "/srv")));
    assert!(rp(W, r"C:\Users\U\docs").starts_with(&rp(W, r"c:\users\u")));
    assert!(rp(W, "C:/Users/u").starts_with(&rp(W, r"C:\")));
    assert!(!rp(W, r"C:\Users\uu").starts_with(&rp(W, r"C:\Users\u")));
    assert!(!rp(W, r"D:\Users").starts_with(&rp(W, r"C:\")));
    assert!(!rp(P, "/srv").starts_with(&rp(W, "/srv")));
}

#[test]
fn drive_relative_paths_do_not_gain_a_root() {
    assert_eq!(rp(W, "C:").join("docs").wire(), "C:docs");
    assert_eq!(rp(W, "C:docs").parent(), Some(rp(W, "C:")));
    assert_eq!(rp(W, "C:docs").normalize().wire(), "C:docs");
    assert_eq!(rp(W, "C:docs/../../next").normalize().wire(), r"C:..\next");
    assert_eq!(rp(W, "C:/../../next").normalize().wire(), r"C:\next");
    assert!(!rp(W, "C:docs").starts_with(&rp(W, r"C:\")));
    assert_eq!(rp(P, "C:").join("docs").wire(), "C:/docs");
}
