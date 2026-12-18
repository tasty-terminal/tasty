//! 로컬 OS의 경로 결합. 원격 파일 이름은 원격 문법을 아는 RemotePath에서만 잇는다.
use std::path::{Path, PathBuf};

/// 호스트 OS의 경로 결합 규칙을 명시한다.
pub trait LocalPathExt {
    /// 절대 경로 인자, 빈 이름, Windows 드라이브와 UNC를 포함해 Path::join의 의미를 보존한다.
    fn join_local(&self, child: impl AsRef<Path>) -> PathBuf;
}

impl LocalPathExt for Path {
    #[inline]
    // reason: 로컬 경로를 결합하는 단일 구현
    #[allow(clippy::disallowed_methods, reason = "로컬 경로를 결합하는 단일 구현")]
    fn join_local(&self, child: impl AsRef<Path>) -> PathBuf {
        self.join(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // reason: 표준 경로 결합 결과를 기준으로 검증
    #[allow(
        clippy::disallowed_methods,
        reason = "표준 경로 결합 결과를 기준으로 검증"
    )]
    fn join_local_matches_std() {
        for (base, child) in [
            ("/a", "b"),
            ("/a", ""),
            ("/a", "/c"),
            ("a", "b/c"),
            (r"C:\a", r"D:\b"),
            (r"\\server\share", "docs"),
        ] {
            let base = PathBuf::from(base);
            assert_eq!(base.join_local(child), base.join(child));
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let name = std::ffi::OsStr::from_bytes(b"raw-\xff");
            let base = Path::new("/tmp");
            assert_eq!(base.join_local(name), base.join(name));
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let name = std::ffi::OsString::from_wide(&[0xd800]);
            let base = Path::new(r"C:\tmp");
            assert_eq!(base.join_local(&name), base.join(&name));
        }
        assert_eq!(["a", "b"].join(","), "a,b");
    }
}
