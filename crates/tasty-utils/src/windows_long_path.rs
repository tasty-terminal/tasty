//! Win32 경로 API를 직접 부를 때 넘길 경로를 표준 라이브러리(`std::sys::path::windows::get_long_path`)의 규칙으로
//! 바꾼다. OS가 하는 정리 단계를 인자로 받으므로 규칙은 어느 OS에서나 시험할 수 있다.

use std::io;

/// 접두 없이 넘길 수 있는 길이의 한계(끝 NUL 포함, UTF-16 단위). 표준 라이브러리와 같은 값이다.
const LEGACY_MAX_PATH: usize = 248;

/// NUL이 없는 경로를 바꾼다. `normalize`는 `GetFullPathNameW`처럼 절대 경로로 만들고 `.`과 `..`을 없앤다.
///
/// - 이미 `\\?\`, `\\.\`, `\??\`로 시작하거나 빈 경로는 그대로다. 접두를 벗기면 끝이 점이나 공백인 이름이
///   다른 이름이 된다.
/// - 그 밖의 경로는 정리한다. `\\?\` 아래에서는 `..`이 상위 폴더를 뜻하지 않으므로 접두보다 먼저 한다.
///   정리한 경로가 길면 `\\?\`를, `\\server\share`에는 `\\?\UNC\`를 붙이고 짧으면 그대로 쓴다.
pub(crate) fn to_long_path(
    path: Vec<u16>,
    normalize: impl FnOnce(&[u16]) -> io::Result<Vec<u16>>,
) -> io::Result<Vec<u16>> {
    let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    let (verbatim, device, nt) = (wide(r"\\?\"), wide(r"\\.\"), wide(r"\??\"));
    if path.is_empty()
        || [&verbatim, &device, &nt]
            .iter()
            .any(|p| path.starts_with(p))
    {
        return Ok(path);
    }
    let absolute = normalize(&path)?;
    if absolute.len() + 1 < LEGACY_MAX_PATH
        || absolute.starts_with(&verbatim)
        || absolute.starts_with(&nt)
    {
        return Ok(absolute);
    }
    // `//./X`처럼 쓴 입력은 정리한 뒤에야 `\\.\X`가 된다.
    if let Some(rest) = absolute.strip_prefix(device.as_slice()) {
        return Ok([&verbatim, rest].concat());
    }
    if let Some(rest) = absolute.strip_prefix(wide(r"\\").as_slice()) {
        return Ok([&wide(r"\\?\UNC\"), rest].concat());
    }
    Ok([verbatim, absolute].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// `path`를 바꾼다. 정리 단계는 `path`를 그대로 받아야 하고 `normalized`를 돌려준다.
    fn converted(path: &str, normalized: &str) -> String {
        let out = to_long_path(wide(path), |given| {
            assert_eq!(given, wide(path));
            Ok(wide(normalized))
        });
        String::from_utf16(&out.unwrap()).unwrap()
    }

    fn untouched(path: &str) {
        let out = to_long_path(wide(path), |_| panic!("{path} must not be normalized"));
        assert_eq!(out.unwrap(), wide(path));
    }

    fn long() -> String {
        "d".repeat(270)
    }

    #[test]
    fn a_long_drive_path_loses_its_parent_segments_before_the_prefix() {
        let long = long();
        assert_eq!(
            converted(
                &format!(r"C:\{long}\sub\..\a.toml"),
                &format!(r"C:\{long}\a.toml")
            ),
            format!(r"\\?\C:\{long}\a.toml")
        );
        // 정리해서 짧아지면 접두가 필요 없다.
        assert_eq!(
            converted(&format!(r"C:\{long}\..\a.toml"), r"C:\a.toml"),
            r"C:\a.toml"
        );
    }

    #[test]
    fn a_long_share_path_gets_the_unc_prefix() {
        let long = long();
        assert_eq!(
            converted(
                &format!(r"\\server\share\{long}\sub\..\a.toml"),
                &format!(r"\\server\share\{long}\a.toml")
            ),
            format!(r"\\?\UNC\server\share\{long}\a.toml")
        );
    }

    #[test]
    fn a_prefixed_path_is_kept_whatever_its_length_or_last_character() {
        let long = long();
        for path in [
            r"\\?\C:\work\name.",
            r"\\?\UNC\server\share\name ",
            r"\\.\C:\work\name.",
            r"\??\C:\work\name.",
            "",
        ] {
            untouched(path);
        }
        untouched(&format!(r"\\?\C:\{long}\name."));
        untouched(&format!(r"\\.\C:\{long}\name."));
    }

    #[test]
    fn a_prefix_that_appears_only_after_normalizing_is_not_doubled() {
        let long = long();
        let verbatim = format!(r"\\?\C:\{long}");
        assert_eq!(converted(&format!("//?/C:/{long}"), &verbatim), verbatim);
        assert_eq!(
            converted(&format!("//./C:/{long}"), &format!(r"\\.\C:\{long}")),
            verbatim
        );
    }

    #[test]
    fn a_short_path_is_the_normalized_path() {
        assert_eq!(
            converted(r"C:\work\sub\..\a.toml", r"C:\work\a.toml"),
            r"C:\work\a.toml"
        );
        assert_eq!(
            converted(r"\\server\share\a.toml", r"\\server\share\a.toml"),
            r"\\server\share\a.toml"
        );
    }

    /// 끝 NUL까지 248이면 접두를 붙이고 247이면 붙이지 않는다.
    #[test]
    fn the_length_limit_counts_the_terminating_nul() {
        let at = |units: usize| format!(r"C:\{}", "d".repeat(units - 1 - 3));
        let (short, long) = (at(247), at(248));
        assert_eq!(converted(&short, &short), short);
        assert_eq!(converted(&long, &long), format!(r"\\?\{long}"));
    }

    /// 접두 없는 이름의 끝 점은 OS가 정리하며 지운다. 접두는 정리한 이름에 붙는다.
    #[test]
    fn a_trailing_dot_without_a_prefix_follows_the_normalized_name() {
        let long = long();
        assert_eq!(
            converted(r"C:\work\name.", r"C:\work\name"),
            r"C:\work\name"
        );
        assert_eq!(
            converted(&format!(r"C:\{long}\name."), &format!(r"C:\{long}\name")),
            format!(r"\\?\C:\{long}\name")
        );
    }

    #[test]
    fn a_failed_normalization_is_returned() {
        let error = to_long_path(wide("a"), |_| Err(io::Error::other("no"))).unwrap_err();
        assert_eq!(error.to_string(), "no");
    }
}
