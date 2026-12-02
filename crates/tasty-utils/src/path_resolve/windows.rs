//! Windows 경로 규칙. 문자열만 다루므로 다른 OS의 시험에서도 같은 결과를 확인할 수 있다.
//! 규칙은 docs/concepts/path-resolution.md "Windows" 절에 있다. 기준 폴더·루트·드라이브 폴더는
//! 호출자가 [`Base`]로 준다.

use super::PathResolveError;

/// 입력을 풀 기준. 호출자가 실행 폴더(또는 명시 기준)에서 만든다.
pub(super) struct Base<'a> {
    /// 일반 상대 입력의 기준 폴더. 없으면 원인 문구.
    pub(super) dir: Result<&'a str, &'a str>,
    /// 루트 상대 입력의 기준 루트(`D:` 또는 `\\srv\share`). 없으면 원인 문구.
    pub(super) root: Result<&'a str, &'a str>,
    /// 드라이브 상대 입력의 기준: 드라이브 문자(대문자)를 받아 그 드라이브의 고정 폴더를 돌려준다.
    pub(super) drive: &'a dyn Fn(char) -> Result<String, PathResolveError>,
}

/// `raw`를 `base` 기준 절대 경로 문자열로 푼다.
pub(super) fn resolve(raw: &str, base: &Base<'_>) -> Result<String, PathResolveError> {
    let path = converted(raw);
    if let Some(resolved) = anchored(&path, base) {
        return resolved;
    }
    match base.dir {
        Ok(dir) => Ok(join(dir, &path)),
        Err(why) => Err(PathResolveError::LaunchDirUnavailable(why.to_owned())),
    }
}

/// PATH 항목 중 드라이브·루트에 붙는 꼴(절대, UNC, 드라이브 상대, 루트 상대, 한 글자 MSYS 드라이브)을
/// [`resolve`]와 같은 규칙으로 푼다. 일반 상대·빈 항목(`~` 포함)은 `None`이라 호출자가 기준에 붙인다.
pub(super) fn path_entry(entry: &str, base: &Base<'_>) -> Option<Result<String, PathResolveError>> {
    anchored(&converted(entry), base)
}

/// 한 글자 MSYS 드라이브 형식을 바꾸고, 아니면 구분자를 `\`로 통일하고 verbatim을 벗긴다.
fn converted(raw: &str) -> String {
    match msys_drive(raw) {
        Some(converted) => converted,
        None => strip_verbatim(&raw.replace('/', "\\")),
    }
}

/// 드라이브·루트에 붙는 입력을 푼다. 일반 상대 입력이면 `None`.
fn anchored(path: &str, base: &Base<'_>) -> Option<Result<String, PathResolveError>> {
    if path.starts_with(r"\\") {
        return Some(Ok(normalize(path)));
    }
    if has_drive(path) {
        let rest = &path[2..];
        if rest.starts_with('\\') {
            return Some(Ok(normalize(path)));
        }
        let letter = (path.as_bytes()[0] as char).to_ascii_uppercase();
        return Some((base.drive)(letter).map(|dir| join(&dir, rest)));
    }
    let rest = path.strip_prefix('\\')?;
    Some(match base.root {
        Ok(root) => Ok(join(root, rest)),
        Err(why) => Err(PathResolveError::LaunchDirUnavailable(why.to_owned())),
    })
}

/// 기준 폴더 `dir` 아래에 `rest`를 붙여 정규화한다.
fn join(dir: &str, rest: &str) -> String {
    normalize(&format!(
        "{}\\{rest}",
        strip_verbatim(&dir.replace('/', "\\"))
    ))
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

/// verbatim 접두를 벗긴다. 드라이브(`\\?\C:\…`)와 UNC(`\\?\UNC\…`)만 벗긴다. 그 밖의 verbatim
/// (`\\?\Volume{…}\…`)은 벗기면 일반 상대 이름이 되어 기준 폴더에 붙으므로 그대로 둔다.
pub(super) fn strip_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\")
        && has_drive(rest)
    {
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

/// `X:`로 시작하는지(드라이브 접두).
pub(super) fn has_drive(path: &str) -> bool {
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

    /// 고정 표: `C:`는 `C:\work`, 실행 폴더의 드라이브 `D:`는 실행 폴더, `F:`는 모름, 나머지는 OS가 기록 없는
    /// 드라이브에 돌려주는 루트(성공 칸).
    fn drives(letter: char) -> Result<String, PathResolveError> {
        match letter {
            'C' => Ok(r"C:\work".into()),
            'D' => Ok(r"D:\launch\dir".into()),
            'F' => Err(PathResolveError::DriveDirUnavailable {
                drive: 'F',
                why: "unreadable".into(),
            }),
            _ => Ok(format!("{letter}:\\")),
        }
    }

    fn base() -> Base<'static> {
        Base {
            dir: Ok(r"D:\launch\dir"),
            root: Ok("D:"),
            drive: &drives,
        }
    }

    fn ok(raw: &str) -> String {
        resolve(raw, &base()).unwrap_or_else(|e| panic!("{raw}: {e}"))
    }

    /// 실행 폴더가 없을 때의 기준. 호출자는 드라이브 상대도 같은 원인으로 실패시킨다.
    fn gone() -> Base<'static> {
        Base {
            dir: Err("gone"),
            root: Err("gone"),
            drive: &|_| Err(PathResolveError::LaunchDirUnavailable("gone".into())),
        }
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
        // 드라이브·UNC가 아닌 verbatim은 벗기지 않는다. 벗기면 기준 폴더 아래 상대 이름이 된다.
        assert_eq!(ok(r"\\?\Volume{0}\dir\a"), r"\\?\Volume{0}\dir\a");
        let volume = Base {
            dir: Ok(r"\\?\Volume{0}\dir"),
            root: Err("no root"),
            ..base()
        };
        assert_eq!(resolve("a", &volume), Ok(r"\\?\Volume{0}\dir\a".into()));
    }

    #[test]
    fn msys_drive_form_becomes_a_drive_path() {
        assert_eq!(ok("/c/a"), r"C:\a");
        assert_eq!(ok("/C"), r"C:\");
        assert_eq!(ok("/d/x/y"), r"D:\x\y");
        assert_eq!(ok("/a"), r"A:\");
    }

    #[test]
    fn rooted_inputs_use_the_base_root() {
        assert_eq!(ok(r"\a"), r"D:\a");
        assert_eq!(ok(r"\a\b"), r"D:\a\b");
        assert_eq!(ok("/ab"), r"D:\ab");
        // MSYS 경로도 다른 루트 상대와 같이 기준 루트 아래다(Git 설치 위치로 옮기지 않는다).
        assert_eq!(ok("/usr/bin/bash"), r"D:\usr\bin\bash");
        assert_eq!(ok(r"\a\.\b\..\c"), r"D:\a\b\..\c");
        assert_eq!(ok(r"\"), r"D:\");
        let unc = Base {
            root: Ok(r"\\srv\share"),
            ..base()
        };
        assert_eq!(resolve(r"\a", &unc), Ok(r"\\srv\share\a".into()));
        assert_eq!(resolve("/", &unc), Ok(r"\\srv\share\".into()));
    }

    #[test]
    fn drive_relative_inputs_use_the_fixed_drive_folder() {
        assert_eq!(ok("C:a"), r"C:\work\a");
        assert_eq!(ok("c:a"), r"C:\work\a");
        assert_eq!(ok("C:"), r"C:\work");
        assert_eq!(ok(r"C:a\.\b\..\c"), r"C:\work\a\b\..\c");
        assert_eq!(ok("C:a/b"), r"C:\work\a\b");
        // 기준 폴더의 드라이브는 기준 폴더다.
        assert_eq!(ok("D:x"), r"D:\launch\dir\x");
        // OS가 루트를 돌려준 칸은 루트 아래다.
        assert_eq!(ok("E:a"), r"E:\a");
        assert_eq!(ok("E:"), r"E:\");
        assert_eq!(
            resolve("F:a", &base()),
            Err(PathResolveError::DriveDirUnavailable {
                drive: 'F',
                why: "unreadable".into()
            })
        );
    }

    #[test]
    fn relative_inputs_join_the_base() {
        assert_eq!(ok("a.md"), r"D:\launch\dir\a.md");
        assert_eq!(ok(r".\sh"), r"D:\launch\dir\sh");
        assert_eq!(ok("../y/x"), r"D:\launch\dir\..\y\x");
        assert_eq!(ok("."), r"D:\launch\dir");
        assert_eq!(ok(".."), r"D:\launch\dir\..");
    }

    /// PATH의 드라이브 상대·루트 상대 항목은 명령 입력과 같은 규칙으로 풀고, 일반 상대·빈·`~` 항목은
    /// 호출자가 기준에 붙이도록 남긴다.
    #[test]
    fn path_entries_bound_to_a_drive_or_root_resolve_like_inputs() {
        let entry = |raw: &str| path_entry(raw, &base());
        assert_eq!(entry("C:tools"), Some(Ok(r"C:\work\tools".into())));
        assert_eq!(entry("C:"), Some(Ok(r"C:\work".into())));
        assert_eq!(entry(r"\tools"), Some(Ok(r"D:\tools".into())));
        assert_eq!(entry("/tools"), Some(Ok(r"D:\tools".into())));
        assert_eq!(entry(r"C:\tools"), Some(Ok(r"C:\tools".into())));
        assert_eq!(entry(r"\\srv\share"), Some(Ok(r"\\srv\share\".into())));
        // 한 글자 첫 성분은 명령 입력과 같이 드라이브다.
        assert_eq!(entry("/c/tools"), Some(Ok(r"C:\tools".into())));
        assert_eq!(entry("/a"), Some(Ok(r"A:\".into())));
        assert!(matches!(
            entry("F:tools"),
            Some(Err(PathResolveError::DriveDirUnavailable {
                drive: 'F',
                ..
            }))
        ));
        for plain in ["rel", r"rel\bin", "", "~", r"~\bin"] {
            assert_eq!(entry(plain), None, "{plain}");
        }
        assert_eq!(
            path_entry(r"\tools", &gone()),
            Some(Err(PathResolveError::LaunchDirUnavailable("gone".into())))
        );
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
            resolve("a", &gone()),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(
            resolve("C:a", &gone()),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(
            resolve(r"\a", &gone()),
            Err(PathResolveError::LaunchDirUnavailable("gone".into()))
        );
        assert_eq!(resolve(r"C:\a", &gone()), Ok(r"C:\a".into()));
    }
}
