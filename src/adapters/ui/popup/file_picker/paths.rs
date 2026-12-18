//! 파일 선택기의 경로 조작과 확장자 필터.

use super::*;
use tasty_utils::local_path::LocalPathExt as _;

/// 파일명이 확장자 필터에 매치하는지 — 대소문자 무시, 점 없는 확장자 비교.
/// `filters` 가 비면 항상 통과(필터 없음).
pub(crate) fn matches_filters(filters: &[String], name: &str) -> bool {
    if filters.is_empty() {
        return true;
    }
    // 이미 분리된 이름이다. POSIX 이름 안의 역슬래시를 Windows 구분자로 해석하지 않는다.
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty() && name != ".." && filters.iter().any(|f| f.eq_ignore_ascii_case(ext))
}

fn remote_path(
    syntax: tasty_remote::remote_path_syntax::RemoteSyntax,
    raw: &str,
) -> tasty_utils::host_path::RemotePath {
    use tasty_utils::host_path::RemotePath;
    RemotePath::new(syntax.for_path(raw), raw)
}

/// 원격 경로는 `dir`의 구분자를 따른다. 로컬 OS의 `Path::join`은 원격 Windows 경로에 `/`를 섞는다.
pub(crate) fn join_dir(
    syntax: Option<tasty_remote::remote_path_syntax::RemoteSyntax>,
    dir: &str,
    name: &str,
) -> String {
    if let Some(syntax) = syntax {
        remote_path(syntax, dir).join(name).wire().to_owned()
    } else {
        Path::new(dir)
            .join_local(name)
            .to_string_lossy()
            .to_string()
    }
}

/// root 부터 현재 경로까지의 조상 목록(문자열 형태) — 브레드크럼 라벨/내비게이션
/// 타깃 둘 다 이 목록에서 유도한다. 로컬은 `Path` 컴포넌트 기반이라 Windows 드라이브
/// 루트도 정확히 다룬다. 원격은 같은 문법으로 공유 루트까지 거슬러 올라간다.
pub(crate) fn path_ancestors(
    syntax: Option<tasty_remote::remote_path_syntax::RemoteSyntax>,
    current_dir: &str,
) -> Vec<String> {
    if let Some(syntax) = syntax {
        let mut ancestors: Vec<_> =
            std::iter::successors(Some(remote_path(syntax, current_dir)), |path| path.parent())
                .map(|path| path.wire().to_owned())
                .collect();
        ancestors.reverse();
        ancestors
    } else {
        let mut v: Vec<PathBuf> = Path::new(current_dir)
            .ancestors()
            .map(Path::to_path_buf)
            .collect();
        v.reverse();
        v.into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    }
}

pub(crate) fn crumb_label(
    syntax: Option<tasty_remote::remote_path_syntax::RemoteSyntax>,
    full_path: &str,
) -> String {
    if full_path == "/" {
        return "/".to_string();
    }
    if let Some(syntax) = syntax {
        remote_path(syntax, full_path)
            .file_name()
            .unwrap_or(full_path)
            .to_owned()
    } else {
        Path::new(full_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| full_path.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_breadcrumbs_stop_at_the_share_and_preserve_posix_backslashes() {
        let root = r"\\server\share";
        let child = r"\\server\share\folder";
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                root,
                "folder"
            ),
            child
        );
        let parts = path_ancestors(
            Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
            child,
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].trim_end_matches('\\'), root);
        assert_eq!(parts[1], child);
        assert_eq!(
            crumb_label(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                r"/tmp/a\b"
            ),
            r"a\b"
        );
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:",
                "notes"
            ),
            "C:notes"
        );
        assert_eq!(
            join_dir(
                Some(tasty_remote::remote_path_syntax::RemoteSyntax::Unknown),
                "C:/Users",
                "a"
            ),
            r"C:/Users\a"
        );
    }
}
