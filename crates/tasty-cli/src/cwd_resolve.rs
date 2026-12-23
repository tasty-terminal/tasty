//! path 인자 정규화 + 검증. 호스트는 absolute + valid 만 받는다는 contract
//! (`path_kind = "directory"` / `"file"` 공통, `tasty-plugin-manifest::types::CliArg`).
//!
//! `--cwd` / `--directory`(`path_kind = "directory"`) 같이 디렉토리를 가리키는
//! 인자와 `--profile-file`(`path_kind = "file"`) 같이 파일을 가리키는 인자 모두
//! CLI process 의 cwd 기준으로 absolute path 로 변환된다 — 호스트(GUI)의 cwd 와
//! 무관하게, 사용자가 명령을 친 디렉토리 기준으로 해석된다.
//!
//! 검증 실패는 `bail!` — 호출자가 stderr 출력 + exit 1.

use std::path::Path;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

/// raw 값을 호출자 cwd 기준 absolute path 로 정규화(symlink 해석 포함). 존재 여부·
/// 종류(dir/file) 검증은 호출자가 이어서 한다 — `normalize_cwd_arg`/`normalize_file_arg`
/// 공통 1 단계.
///
/// `not_accessible_key` 는 실패 문구의 번역 키다 — 대상 종류(cwd/파일)를 부르는 말이
/// 언어마다 달라, 영어 라벨을 인자로 끼워 넣으면 번역문 안에 영어가 남는다.
fn canonicalize_from_cwd(raw: &str, not_accessible_key: &str) -> Result<PathBuf> {
    let base = tasty_utils::path_resolve::resolve_path(raw)
        .with_context(|| tasty_i18n::t_fmt(not_accessible_key, raw))?;
    tasty_utils::path_resolve::canonical_native(&base)
        .with_context(|| tasty_i18n::t_fmt(not_accessible_key, raw))
}

/// canonicalize 는 Windows 에서 `\\?\` verbatim 경로를 돌려준다. 정규화된 경로는
/// PTY working_dir / 외부 프로세스 인자로 전달되는데, 일부 도구가 `\\?\` 를 file URL
/// 로 변환하지 못해 깨진다. 외부 전달 전에 일반 경로로 되돌린다(비-Windows 는 no-op
/// — `tasty_utils::path::strip_verbatim_prefix` 참조).
fn strip_verbatim(p: &Path) -> String {
    tasty_utils::path::strip_verbatim_prefix(&p.to_string_lossy())
}

/// raw 값을 호출자 cwd 기준 absolute path 로 정규화 + 디렉토리 존재 검증.
///
/// - 절대경로 → `canonicalize()` (symlink 해석) 후 dir 검증.
/// - 상대경로 → 실행 폴더 기준으로 해석하고 canonicalize 후 dir 검증.
/// - 비존재 / file / 권한 부족 → `Err`.
pub fn normalize_cwd_arg(raw: &str) -> Result<String> {
    if raw.is_empty() {
        bail!("{}", tasty_i18n::t("cli.cwd_resolve.cwd_empty"));
    }
    let canon = canonicalize_from_cwd(raw, "cli.cwd_resolve.cwd_not_accessible")?;
    let meta = canon.metadata().with_context(|| {
        tasty_i18n::t_fmt(
            "cli.cwd_resolve.cwd_metadata_failed",
            &canon.display().to_string(),
        )
    })?;
    if !meta.is_dir() {
        bail!(
            "{}",
            tasty_i18n::t_fmt(
                "cli.cwd_resolve.cwd_not_directory",
                &canon.display().to_string()
            )
        );
    }
    Ok(strip_verbatim(&canon))
}

/// raw 값을 호출자 cwd 기준 absolute path 로 정규화 + **파일** 존재 검증
/// (`path_kind = "file"`, `normalize_cwd_arg` 의 파일 버전 — 디렉토리면 거부).
/// 파일 *내용* 검증(JSON 파싱 등)은 하지 않는다 — 그건 그 내용을 아는 plugin 핸들러
/// 몫이다(예: claude 세션 프로필의 JSON 유효성은 공식 claude 플러그인이 검증).
pub fn normalize_file_arg(raw: &str) -> Result<String> {
    if raw.is_empty() {
        bail!("{}", tasty_i18n::t("cli.cwd_resolve.path_empty"));
    }
    let canon = canonicalize_from_cwd(raw, "cli.cwd_resolve.file_not_accessible")?;
    let meta = canon.metadata().with_context(|| {
        tasty_i18n::t_fmt(
            "cli.cwd_resolve.file_metadata_failed",
            &canon.display().to_string(),
        )
    })?;
    if !meta.is_file() {
        bail!(
            "{}",
            tasty_i18n::t_fmt(
                "cli.cwd_resolve.file_not_regular",
                &canon.display().to_string()
            )
        );
    }
    Ok(strip_verbatim(&canon))
}

/// raw 값을 경로 유틸(`path_resolve::resolve_path`, docs/concepts/path-resolution.md)로 이 CLI 의 실행
/// 폴더 기준 절대 경로로 바꾼다. 결과는 어휘적 경로라 링크를 따라가지 않는다(canonicalize 없음). `~`·`~/x`는
/// 홈으로 편다. Windows 의 드라이브 상대 경로(`C:record.json`)와 루트 상대 경로(`\record.json`)도 같은 유틸
/// 규칙(문서 "Windows" 절)으로 풀어 그 파일을 가리킨다.
/// 경로 끝이 링크인지·권한이 맞는지는 이 경로를 읽는 쪽(연결 레코드 reader 의 링크 거절)이 판정한다.
/// 없는 경로와 디렉토리는 [`normalize_file_arg`] 와 같은 문구로 여기서 거절한다. 링크는 그대로 넘긴다.
/// 풀린 경로가 UTF-8이 아니면(실행 폴더나 홈 이름) 같은 문구로 거절한다.
pub fn absolute_file_arg_no_follow(raw: &str) -> Result<String> {
    let path = resolve_absolute(raw)?;
    let meta = path
        .symlink_metadata()
        .with_context(|| tasty_i18n::t_fmt("cli.cwd_resolve.file_not_accessible", raw))?;
    if meta.is_dir() {
        bail!(
            "{}",
            tasty_i18n::t_fmt(
                "cli.cwd_resolve.file_not_regular",
                &path.display().to_string()
            )
        );
    }
    path_text(&path, raw)
}

/// [`absolute_file_arg_no_follow`]와 같은 규칙으로 푼 절대 경로. 새로 만들 파일도 받으므로 있는지는 보지 않는다.
pub fn absolute_path_arg(raw: &str) -> Result<String> {
    path_text(&resolve_absolute(raw)?, raw)
}

fn resolve_absolute(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() {
        bail!("{}", tasty_i18n::t("cli.cwd_resolve.path_empty"));
    }
    tasty_utils::path_resolve::resolve_path(raw).map_err(|error| {
        let message = match error {
            tasty_utils::path_resolve::PathResolveError::LaunchDirUnavailable(_) => {
                tasty_i18n::t("cli.cwd_resolve.current_dir_failed").to_string()
            }
            _ => tasty_i18n::t_fmt("cli.cwd_resolve.file_not_accessible", raw),
        };
        anyhow::Error::new(error).context(message)
    })
}

fn path_text(path: &Path, raw: &str) -> Result<String> {
    // 요청은 문자열로 가므로 UTF-8이 아닌 경로는 바꿔 보내지 않고 거절한다. 바뀐 문자열은 다른 파일을 가리킨다.
    match path.to_str() {
        Some(text) => Ok(text.to_owned()),
        None => bail!(
            "{}",
            tasty_i18n::t_fmt("cli.cwd_resolve.file_not_accessible", raw)
        ),
    }
}

/// `scheme://` 로 시작하는 값인지. RFC 3986 scheme(영문자로 시작, 영숫자·`+`·`-`·`.`) 뒤에 `://`가 와야
/// 한다. Windows 드라이브 경로(`C:\a`)는 `://`가 없어 URL로 보지 않는다.
fn has_url_scheme(raw: &str) -> bool {
    let Some((scheme, _)) = raw.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// URL 또는 파일 경로를 받는 인자(`path_kind = "url_or_file"`). `scheme://` 로 시작하면 그대로 두고,
/// 그 밖의 값은 [`normalize_file_arg`] 처럼 호출자 cwd 기준 절대 경로로 바꾸고 파일인지 검사한다.
pub fn normalize_url_or_file_arg(raw: &str) -> Result<String> {
    if has_url_scheme(raw) {
        return Ok(raw.to_string());
    }
    normalize_file_arg(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cwd_test::CwdGuard;
    use tasty_utils::local_path::LocalPathExt as _;

    #[test]
    fn absolute_existing_directory_is_returned_canonicalized() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let out = normalize_cwd_arg(tmp.path().to_str().unwrap()).expect("ok");
        // canonicalize 는 symlink 해석 → 정확 비교 대신 dir 존재 + dir 인지만 확인.
        assert!(Path::new(&out).is_absolute());
        assert!(Path::new(&out).is_dir());
    }

    /// 이 스레드의 경로 유틸 실행 폴더·홈을 바꾸고 drop에서 되돌린다.
    struct LaunchAt;

    impl LaunchAt {
        fn new(dir: &Path, home: &Path) -> Self {
            use tasty_utils::path_resolve::{
                LaunchDir, push_launch_dir_override, push_os_home_override,
            };
            push_launch_dir_override(LaunchDir::Known(dir.to_path_buf()));
            push_os_home_override(Some(home.to_path_buf()));
            LaunchAt
        }
    }

    impl Drop for LaunchAt {
        fn drop(&mut self) {
            tasty_utils::path_resolve::pop_os_home_override();
            tasty_utils::path_resolve::pop_launch_dir_override();
        }
    }

    /// Given 실행 폴더 `<tmp>\launch`와 그 안의 레코드, 그리고 `<tmp>` 바로 아래의 다른 레코드, When 실행
    /// 드라이브의 드라이브 상대 경로와 드라이브 없는 루트 상대 경로를 주면, Then 앞은 실행 폴더 아래 파일,
    /// 뒤는 실행 드라이브 루트에서 내려간 파일의 절대 경로다.
    #[cfg(windows)]
    #[test]
    fn a_drive_relative_or_rooted_record_resolves_to_the_file_it_names() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let launch = tmp.path().join_local("launch");
        std::fs::create_dir(&launch).unwrap();
        std::fs::write(launch.join_local("record.json"), b"{}").unwrap();
        std::fs::write(tmp.path().join_local("rooted.json"), b"{}").unwrap();
        let text = tmp.path().to_str().expect("unicode tempdir");
        assert!(
            text.as_bytes()[1] == b':' && text.as_bytes()[2] == b'\\',
            "the temp folder is not a drive path: {text}"
        );
        let (drive, rooted) = text.split_at(2);
        let _launch = LaunchAt::new(&launch, tmp.path());
        let out = absolute_file_arg_no_follow(&format!("{drive}record.json")).expect("ok");
        assert_eq!(Path::new(&out), launch.join_local("record.json"));
        let out = absolute_file_arg_no_follow(&format!(r"{rooted}\rooted.json")).expect("ok");
        assert_eq!(Path::new(&out), tmp.path().join_local("rooted.json"));
    }

    /// 접두사 없는 상대 이름은 실행 폴더의 절대 경로이고, `~/x`는 홈 아래다.
    #[test]
    fn a_relative_or_home_record_is_sent_as_an_absolute_path() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let launch = tmp.path().join_local("launch");
        let home = tmp.path().join_local("home");
        std::fs::create_dir(&launch).unwrap();
        std::fs::create_dir(&home).unwrap();
        std::fs::write(launch.join_local("record.json"), b"{}").unwrap();
        std::fs::write(home.join_local("record.json"), b"{}").unwrap();
        let _launch = LaunchAt::new(&launch, &home);
        let out = absolute_file_arg_no_follow("record.json").expect("ok");
        assert_eq!(Path::new(&out), launch.join_local("record.json"));
        let out = absolute_file_arg_no_follow("~/record.json").expect("ok");
        assert_eq!(Path::new(&out), home.join_local("record.json"));
    }

    /// 마지막 이름이 링크여도 따라가지 않고 링크 경로를 그대로 보낸다(레코드 reader가 링크를 거절한다).
    #[cfg(unix)]
    #[test]
    fn a_record_link_is_sent_without_following_it() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join_local("real.json"), b"{}").unwrap();
        std::os::unix::fs::symlink(
            tmp.path().join_local("real.json"),
            tmp.path().join_local("link.json"),
        )
        .unwrap();
        let _launch = LaunchAt::new(tmp.path(), tmp.path());
        let out = absolute_file_arg_no_follow("link.json").expect("ok");
        assert_eq!(Path::new(&out), tmp.path().join_local("link.json"));
    }

    /// Given 이름이 UTF-8이 아닌 실행 폴더와 그 안의 레코드, When 상대 이름을 주면, Then 글자를 바꾼 경로를
    /// 보내지 않고 거절한다. UTF-8이 아닌 이름의 폴더를 만들지 못하는 파일 시스템(macOS APFS)에서는 잴 것이
    /// 없어 그대로 끝낸다.
    #[cfg(unix)]
    #[test]
    fn a_record_under_a_folder_that_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().expect("tempdir");
        let launch = tmp
            .path()
            .join_local(std::ffi::OsStr::from_bytes(b"launch-\xff"));
        if std::fs::create_dir(&launch).is_err() {
            return;
        }
        std::fs::write(launch.join_local("record.json"), b"{}").unwrap();
        let _launch = LaunchAt::new(&launch, tmp.path());
        assert!(launch.join_local("record.json").symlink_metadata().is_ok());
        assert!(absolute_file_arg_no_follow("record.json").is_err());
    }

    #[test]
    fn relative_path_resolves_against_process_cwd() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let sub = tmp.path().join_local("sub");
        std::fs::create_dir(&sub).unwrap();
        let _cwd = CwdGuard::enter(tmp.path());
        let out = normalize_cwd_arg("sub").expect("ok");
        assert!(out.ends_with("sub"), "got {out}");
        assert!(Path::new(&out).is_absolute());
    }

    #[test]
    fn nonexistent_path_errors() {
        let err = normalize_cwd_arg("/this/path/should/not/exist/tasty-test");
        assert!(err.is_err());
    }

    #[test]
    fn file_path_errors() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join_local("a.txt");
        std::fs::write(&file, "x").unwrap();
        let err = normalize_cwd_arg(file.to_str().unwrap());
        assert!(err.is_err(), "file path should be rejected");
    }

    #[test]
    fn empty_errors() {
        assert!(normalize_cwd_arg("").is_err());
    }

    #[test]
    fn file_arg_absolute_existing_file_is_returned_canonicalized() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join_local("profile.json");
        std::fs::write(&file, "{}").unwrap();
        let out = normalize_file_arg(file.to_str().unwrap()).expect("ok");
        assert!(Path::new(&out).is_absolute());
        assert!(Path::new(&out).is_file());
    }

    #[test]
    fn file_arg_relative_path_resolves_against_process_cwd() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join_local("profile.json");
        std::fs::write(&file, "{}").unwrap();
        let _cwd = CwdGuard::enter(tmp.path());
        let out = normalize_file_arg("profile.json").expect("ok");
        assert!(out.ends_with("profile.json"), "got {out}");
        assert!(Path::new(&out).is_absolute());
    }

    #[test]
    fn file_arg_nonexistent_path_errors() {
        let err = normalize_file_arg("/this/path/should/not/exist/tasty-test.json");
        assert!(err.is_err());
    }

    #[test]
    fn file_arg_directory_path_errors() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let err = normalize_file_arg(tmp.path().to_str().unwrap());
        assert!(err.is_err(), "directory path should be rejected");
    }

    #[test]
    fn file_arg_empty_errors() {
        assert!(normalize_file_arg("").is_err());
    }

    #[test]
    fn url_or_file_arg_keeps_urls_unchanged() {
        for url in [
            "https://example.com/a?b=1",
            "http://127.0.0.1:5173/",
            "file:///tmp/does-not-need-to-exist.html",
        ] {
            assert_eq!(normalize_url_or_file_arg(url).expect("ok"), url);
        }
    }

    #[test]
    fn url_or_file_arg_resolves_a_relative_file_against_process_cwd() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(tmp.path().join_local("dist")).unwrap();
        std::fs::write(
            tmp.path().join_local("dist").join_local("index.html"),
            "<p>",
        )
        .unwrap();
        let _cwd = CwdGuard::enter(tmp.path());
        let out = normalize_url_or_file_arg("./dist/index.html").expect("ok");
        assert!(Path::new(&out).is_absolute(), "got {out}");
        assert!(Path::new(&out).is_file(), "got {out}");
        assert!(out.ends_with("index.html"), "got {out}");
    }

    #[test]
    fn url_or_file_arg_rejects_a_missing_file() {
        assert!(normalize_url_or_file_arg("./tasty-test-missing/index.html").is_err());
    }

    #[test]
    fn a_drive_path_is_not_a_url_scheme() {
        assert!(!has_url_scheme("C:\\Users\\a\\index.html"));
        assert!(!has_url_scheme("C:/Users/a/index.html"));
        assert!(!has_url_scheme("./dist/index.html"));
        assert!(!has_url_scheme("1http://x"));
        assert!(has_url_scheme("https://x"));
    }

    #[test]
    #[cfg(windows)]
    fn windows_normalize_returns_non_verbatim() {
        // canonicalize 가 \\?\ 를 붙여도 normalize_cwd_arg 결과는 일반 경로여야 한다.
        let tmp = tempfile::tempdir().expect("tempdir");
        let out = normalize_cwd_arg(tmp.path().to_str().unwrap()).expect("ok");
        assert!(!out.starts_with(r"\\?\"), "verbatim prefix leaked: {out}");
        assert!(Path::new(&out).is_dir());
    }
}
