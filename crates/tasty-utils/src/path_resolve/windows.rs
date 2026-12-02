//! Windows 경로 규칙. 문자열만 다루므로 다른 OS의 시험에서도 같은 결과를 확인할 수 있다.
//!
//! - 드라이브+루트(`C:\a`, `C:/a`), UNC(`\\srv\share`), verbatim(`\\?\…`)은 절대 경로다.
//!   verbatim은 벗긴 형태로 돌려준다.
//! - MSYS 드라이브 형식 `/c`, `/c/a`는 `C:\`, `C:\a`로 바꾼다.
//! - 드라이브 없는 루트(`\a`, `/a`)와 드라이브 상대(`C:a`)는 거부한다. 앞은 MSYS 마운트를 다른 파일로
//!   잘못 풀 수 있고, 뒤는 드라이브별 현재 폴더라는 고정할 수 없는 상태에 기대기 때문이다.
//! - 구분자는 `\`로 통일하고 `.`만 지운다. `..`와 대소문자는 그대로 둔다.

use super::PathResolveError;

/// 입력을 풀 기준. 호출자가 실행 폴더(또는 명시 기준)에서 만든다.
pub(super) struct Base<'a> {
    /// 일반 상대 입력의 기준 폴더. 없으면 원인 문구.
    pub(super) dir: Result<&'a str, &'a str>,
}

/// `raw`를 `base` 기준 절대 경로 문자열로 푼다.
pub(super) fn resolve(raw: &str, base: &Base<'_>) -> Result<String, PathResolveError> {
    let path = match msys_drive(raw) {
        Some(converted) => converted,
        None => strip_verbatim(&raw.replace('/', "\\")),
    };
    if path.starts_with(r"\\") {
        return Ok(normalize(&path));
    }
    if has_drive(&path) {
        return if path[2..].starts_with('\\') {
            Ok(normalize(&path))
        } else {
            Err(PathResolveError::DriveRelative)
        };
    }
    if path.starts_with('\\') {
        return Err(PathResolveError::RootRelative);
    }
    match base.dir {
        Ok(base) => Ok(normalize(&format!(
            "{}\\{path}",
            strip_verbatim(&base.replace('/', "\\"))
        ))),
        Err(why) => Err(PathResolveError::LaunchDirUnavailable(why.to_owned())),
    }
}

/// PATH 항목이 드라이브별 현재 폴더(`C:tools`)나 현재 드라이브(`\tools`)에 기대는지.
/// 이런 항목은 고정 기준으로 풀 수 없어 건너뛴다. 절대·일반 상대 항목은 `false`다.
pub(super) fn path_entry_depends_on_drive_state(entry: &str) -> bool {
    let entry = entry.replace('/', "\\");
    if entry.starts_with(r"\\") {
        return false;
    }
    if has_drive(&entry) {
        return !entry[2..].starts_with('\\');
    }
    entry.starts_with('\\')
}

/// 한 PATH 폴더에서 차례로 볼 파일 이름. portable-pty 0.9 `search_path`와 같다: 원래 이름 다음
/// `PATHEXT`(`;` 구분, 없으면 `.EXE`)의 각 확장자로 바꾼 이름이다. 바꾸므로 `a.exe`에 `.CMD`면 `a.CMD`다.
pub(super) fn candidate_names(name: &str, pathext: Option<&str>) -> Vec<String> {
    let mut names = vec![name.to_owned()];
    for ext in pathext.unwrap_or(".EXE").split(';') {
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        if ext.is_empty() {
            continue;
        }
        let stem = match name.rfind('.') {
            Some(dot) if dot > 0 => &name[..dot],
            _ => name,
        };
        names.push(format!("{stem}.{ext}"));
    }
    names
}

/// `/c`, `/c/…`, `/c\…`(한 글자 드라이브)를 `C:\…`로 바꾼다. 그 밖에는 `None`.
fn msys_drive(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'/' || !bytes[1].is_ascii_alphabetic() {
        return None;
    }
    let rest = &raw[2..];
    if !(rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\')) {
        return None;
    }
    let drive = (bytes[1] as char).to_ascii_uppercase();
    Some(format!(
        "{drive}:\\{}",
        rest.trim_start_matches(['/', '\\']).replace('/', "\\")
    ))
}

pub(super) fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return rest.to_owned();
    }
    path.to_owned()
}

/// 드라이브 `X:`의 루트(`X:\`). 현재 폴더 기록이 없는 드라이브의 `X:`가 가리키는 곳이다.
pub(super) fn drive_root(letter: char) -> String {
    format!("{letter}:\\")
}

/// 프로세스 환경의 숨은 변수 `=X:` 값 하나를 `letter` 드라이브의 표 칸 문자열로 바꾼다. 값이 없거나,
/// 드라이브 문자가 `letter`와 다르거나, 드라이브 절대 경로(`X:\…`, `X:/…`)가 아니면 루트(`X:\`)다.
/// 드라이브 절대 경로면 verbatim을 벗기고 구분자를 `\`로 통일한 뒤 `.`과 빈 칸만 지운다.
pub(super) fn drive_dir_from_record(letter: char, record: Option<&str>) -> String {
    let Some(value) = record else {
        return drive_root(letter);
    };
    let value = strip_verbatim(value).replace('/', "\\");
    let mut chars = value.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(drive), Some(':'), Some('\\')) if drive.eq_ignore_ascii_case(&letter) => {
            normalize(&value)
        }
        _ => drive_root(letter),
    }
}

fn has_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// 절대 경로 문자열의 접두(드라이브 또는 `\\server\share`) 뒤 세그먼트에서 빈 칸과 `.`을 지운다.
fn normalize(path: &str) -> String {
    let (prefix, rest) = if let Some(unc) = path.strip_prefix(r"\\") {
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next().unwrap_or_default();
        let share = parts.next();
        let rest = parts.next().unwrap_or_default();
        let prefix = match share {
            Some(share) => format!(r"\\{server}\{share}"),
            None => format!(r"\\{server}"),
        };
        (prefix, rest)
    } else {
        (path[..2].to_owned(), &path[2..])
    };
    let segments: Vec<&str> = rest
        .split('\\')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    format!("{prefix}\\{}", segments.join("\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Base<'static> = Base {
        dir: Ok(r"D:\launch\dir"),
    };

    fn ok(raw: &str) -> String {
        resolve(raw, &BASE).unwrap_or_else(|e| panic!("{raw}: {e}"))
    }

    #[test]
    fn absolute_forms_keep_their_location() {
        assert_eq!(ok(r"C:\a"), r"C:\a");
        assert_eq!(ok(r"C:/a\b"), r"C:\a\b");
        assert_eq!(ok(r"C:\a\.\b\..\c"), r"C:\a\b\..\c");
        assert_eq!(ok(r"\\srv\share\a"), r"\\srv\share\a");
        assert_eq!(ok(r"\\?\C:\a"), r"C:\a");
        assert_eq!(ok(r"\\?\UNC\srv\share"), r"\\srv\share\");
        assert_eq!(ok(r"\\?\UNC\srv\share\a"), r"\\srv\share\a");
    }

    #[test]
    fn msys_drive_form_becomes_a_drive_path() {
        assert_eq!(ok("/c/a"), r"C:\a");
        assert_eq!(ok("/C"), r"C:\");
        assert_eq!(ok("/d/x/y"), r"D:\x\y");
    }

    #[test]
    fn rooted_and_drive_relative_inputs_are_rejected() {
        assert_eq!(resolve(r"\a", &BASE), Err(PathResolveError::RootRelative));
        assert_eq!(
            resolve("/usr/bin/bash", &BASE),
            Err(PathResolveError::RootRelative)
        );
        assert_eq!(resolve("C:a", &BASE), Err(PathResolveError::DriveRelative));
        assert_eq!(resolve("C:", &BASE), Err(PathResolveError::DriveRelative));
    }

    #[test]
    fn relative_inputs_join_the_base() {
        assert_eq!(ok("a.md"), r"D:\launch\dir\a.md");
        assert_eq!(ok(r".\sh"), r"D:\launch\dir\sh");
        assert_eq!(ok("../y/x"), r"D:\launch\dir\..\y\x");
        assert_eq!(ok("."), r"D:\launch\dir");
        assert_eq!(ok(".."), r"D:\launch\dir\..");
    }

    #[test]
    fn path_entries_that_depend_on_drive_state_are_flagged() {
        for entry in ["C:tools", "C:", r"\tools", "/tools"] {
            assert!(path_entry_depends_on_drive_state(entry), "{entry}");
        }
        for entry in [
            r"C:\tools",
            "C:/tools",
            r"\\srv\share",
            "rel",
            r"rel\bin",
            "",
        ] {
            assert!(!path_entry_depends_on_drive_state(entry), "{entry}");
        }
    }

    #[test]
    fn candidates_follow_portable_pty_search_order() {
        assert_eq!(candidate_names("bash", None), ["bash", "bash.EXE"]);
        assert_eq!(
            candidate_names("bash", Some(".COM;.EXE;.BAT;.CMD")),
            ["bash", "bash.COM", "bash.EXE", "bash.BAT", "bash.CMD"]
        );
        // 확장자는 덧붙이지 않고 바꾼다.
        assert_eq!(
            candidate_names("bash.exe", Some(".CMD;;.EXE")),
            ["bash.exe", "bash.CMD", "bash.EXE"]
        );
    }

    #[test]
    fn a_relative_input_without_a_base_is_an_error() {
        assert_eq!(
            resolve("a", &Base { dir: Err("gone") }),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(
            resolve(r"C:\a", &Base { dir: Err("gone") }),
            Ok(r"C:\a".into())
        );
    }
}
