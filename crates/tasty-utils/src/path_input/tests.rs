use super::*;

fn lookup(name: &str) -> Lookup {
    let value = match name.to_ascii_uppercase().as_str() {
        "PROGRAMFILES" => r"C:\Program Files",
        "USERPROFILE" => r"C:\Users\홍길동",
        "PROGRAMFILES(X86)" => r"C:\Program Files (x86)",
        "FOLDER" => "한글 폴더",
        "20B" => "decoded",
        "NESTED" => r"%USERPROFILE%\x",
        "EMPTY" => "",
        "QUOTED" => r#""C:\a""#,
        "BAD" => return Lookup::NotUnicode,
        "INDIRECT" => "USERPROFILE",
        "PADDED" => " folder ",
        _ => return Lookup::Undefined,
    };
    Lookup::Value(value.to_owned())
}

const BASH: &str = r"C:\Program Files\Git\bin\bash.exe";
const COPIES: &[&str] = &[
    BASH,
    r#""C:\Program Files\Git\bin\bash.exe""#,
    r" C:\Program Files\Git\bin\bash.exe",
    "C:\\Program Files\\Git\\bin\\bash.exe \r\n",
    r#"  "C:\Program Files\Git\bin\bash.exe"  "#,
    r#"" C:\Program Files\Git\bin\bash.exe ""#,
];
const UNCHANGED: &[&str] = &[
    r"C:\MiXed  Case\A",
    r"'C:\a b'",
    r"C:\한글 폴더\파일.txt",
    "a\u{a0}b",
    r"\\server\share\a b",
    r"\\?\C:\긴 경로\a",
    "C:notes",
    r"rel\a b",
    r".\x",
    r"~\x",
    "/c/a",
    "bash.exe",
    r"C:\Program Files\x.exe --login",
];
const EMPTY: &[&str] = &["", " \t\r\n", "\"\"", " \"  \" "];
const EXPANSIONS: &[(&str, &str)] = &[
    (r"%ProgramFiles%\Git\bin\bash.exe", BASH),
    ("%programfiles%", r"C:\Program Files"),
    (r#""%USERPROFILE%\a b""#, r"C:\Users\홍길동\a b"),
    (r"%ProgramFiles(x86)%\x", r"C:\Program Files (x86)\x"),
    (r"%USERPROFILE%\%FOLDER%", r"C:\Users\홍길동\한글 폴더"),
    ("%FOLDER%%FOLDER%", "한글 폴더한글 폴더"),
    (r"100%\%FOLDER%\x", r"100%\한글 폴더\x"),
    (r"a\%PADDED%\b", r"a\ folder \b"),
];
const LITERALS: &[&str] = &[
    r"%UNDEFINED%\x",
    r"C:\data\100%\a",
    r"C:\a%b%c.txt",
    "100%",
    "%%",
    "%=x%",
    r"%a\b%",
    "%a/b%",
    "%a:b%",
];
const URLS: &[&str] = &["http://x/a%20b%20c", "file:///C:/%ProgramFiles%/x"];

fn check(raw: &str, expected: &str, expanded: bool) {
    let input = windows_rules(raw, &lookup).expect("one path");
    assert_eq!(input.text, expected, "{raw:?}");
    assert_eq!(input.expanded, expanded, "{raw:?}");
}

#[test]
fn outer_space_and_one_quote_pair_are_removed() {
    for raw in COPIES {
        check(raw, BASH, false);
    }
    check("\u{3000}\"a\u{a0}b\"\t", "a\u{a0}b", false);
}

#[test]
fn unchanged_inputs_stay_byte_for_byte() {
    for raw in UNCHANGED {
        check(raw, raw, false);
    }
}

#[test]
fn arguments_and_several_paths_are_rejected() {
    for raw in [
        r#""C:\Program Files\Git\bin\bash.exe" --login"#,
        r#""a" "b""#,
        r#"a"b"c"#,
    ] {
        assert_eq!(windows_rules(raw, &lookup), Err(PathInputError::NotOnePath));
    }
    for raw in [r#""C:\a"#, r#"C:\a""#, r#""a" "b"#] {
        assert_eq!(
            windows_rules(raw, &lookup),
            Err(PathInputError::UnclosedQuote)
        );
    }
    for raw in ["a\0b", "\"a\0\"", "\"\0"] {
        assert_eq!(windows_rules(raw, &lookup), Err(PathInputError::Invalid));
    }
}

#[test]
fn empty_forms_are_empty_text() {
    for raw in EMPTY {
        check(raw, "", false);
    }
}

#[test]
fn defined_variables_expand_once() {
    for (raw, expected) in EXPANSIONS {
        check(raw, expected, true);
    }
}

#[test]
fn undefined_and_literal_percent_stay() {
    for raw in LITERALS {
        check(raw, raw, false);
    }
}

#[test]
fn urls_are_not_expanded() {
    for raw in URLS {
        check(raw, raw, false);
    }
}

#[test]
fn unusable_values_are_errors_not_other_paths() {
    for (name, fault) in [
        ("EMPTY", VariableFault::Empty),
        ("BAD", VariableFault::NotUnicode),
        ("QUOTED", VariableFault::HasQuote),
        ("NESTED", VariableFault::HasPercent),
    ] {
        let error = windows_rules(&format!(r"%{name}%\a"), &lookup).unwrap_err();
        assert_eq!(
            error,
            PathInputError::Variable {
                name: name.into(),
                fault
            }
        );
        for message in [error.to_string(), format!("{error:?}")] {
            assert!(message.contains(name));
            assert!(!message.contains("C:"));
            assert!(!message.contains("USERPROFILE"));
        }
    }
}

#[test]
fn expansion_cannot_create_outer_space_or_a_new_variable() {
    for raw in [r"%PADDED%\x", r"x\%PADDED%", "%%INDIRECT%%"] {
        assert_eq!(windows_rules(raw, &lookup), Err(PathInputError::Invalid));
    }
}

#[test]
fn corrected_text_is_a_fixed_point() {
    for raw in [COPIES, UNCHANGED, EMPTY, LITERALS, URLS]
        .into_iter()
        .flatten()
        .copied()
        .chain(EXPANSIONS.iter().map(|&(raw, _)| raw))
    {
        let input = windows_rules(raw, &lookup).unwrap();
        check(&input.text, &input.text, false);
    }
}

#[cfg(windows)]
#[test]
fn the_process_environment_is_read_by_name() {
    let root = std::env::var("SystemRoot").expect("SystemRoot");
    let input = local_path_input(r"%SystemRoot%\x").unwrap();
    assert_eq!(input.text, format!(r"{root}\x"));
    assert!(input.expanded);
}

#[cfg(not(windows))]
#[test]
fn other_systems_return_the_input() {
    for raw in ["\"a b\"", " a ", "%HOME%/x", "a\"b", "a\0b"] {
        let input = local_path_input(raw).unwrap();
        assert_eq!(input.text, raw);
        assert!(!input.expanded);
    }
}
