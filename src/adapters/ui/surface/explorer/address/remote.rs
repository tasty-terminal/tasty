//! 원격 주소 입력의 `~` 풀이와 `.`·`..` 정리. 원격 경로는 로컬 OS의 `Path` 규칙으로 다루지 않는다.
//! 연결에서 확인한 문법을 우선하고, 모르는 경우에만 경로 모양으로 추정한다. 규칙은
//! docs/surfaces/explorer/index.md의 "주소 입력" 절에 있다.

use std::path::PathBuf;

use super::super::view::{ExplorerView, ExplorerViewStore};
use super::Host;
#[cfg(test)]
use tasty_utils::host_path::PathSyntax;
use tasty_utils::host_path::RemotePath;

impl ExplorerView {
    /// 주소창 입력을 해석할 파일시스템. 원격이면 연결 때 조회한 홈을 함께 넘긴다.
    pub(crate) fn address_host(&self, remote: bool) -> Host<'_> {
        if remote {
            Host::Remote {
                home: self.remote_home.as_deref(),
                syntax: self.remote_syntax(),
            }
        } else {
            Host::Local
        }
    }
}

impl ExplorerViewStore {
    /// 새 연결의 홈 조회를 기록한다. 이전 연결의 홈과 대기 중인 조회는 버린다.
    pub(crate) fn begin_home_probe(&mut self, local_ws_id: u32, request_id: u64) {
        self.remote_homes.remove(&local_ws_id);
        self.home_probes.retain(|_, ws| *ws != local_ws_id);
        self.home_probes.insert(request_id, local_ws_id);
    }

    /// mirror workspace의 원격 홈. 조회 전이거나 실패했으면 None이다.
    pub(crate) fn remote_home(&self, local_ws_id: u32) -> Option<&std::path::Path> {
        self.remote_homes.get(&local_ws_id).map(PathBuf::as_path)
    }

    /// 홈 조회의 응답이면 홈을 저장하고 true를 반환한다. 실패 응답이면 홈을 모르는 채로 둔다.
    pub(crate) fn finish_home_probe(&mut self, request_id: u64, home: Option<&str>) -> bool {
        let Some(ws) = self.home_probes.remove(&request_id) else {
            return false;
        };
        if let Some(home) = home.filter(|h| !h.is_empty()) {
            self.remote_homes.insert(ws, PathBuf::from(home));
        }
        true
    }
}

#[cfg(test)]
fn normalize(path: &str) -> String {
    RemotePath::new(PathSyntax::guess(path), path)
        .normalize()
        .wire()
        .to_owned()
}

pub(super) fn parent_and_name(
    path: &str,
    syntax: tasty_remote::remote_path_syntax::RemoteSyntax,
) -> Option<(String, String)> {
    let path = RemotePath::new(syntax.for_path(path), path);
    Some((
        path.parent()?.wire().to_owned(),
        path.file_name()?.to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_dots_are_resolved_lexically_and_stop_at_the_root() {
        assert_eq!(normalize("/srv/a/./b/../c"), "/srv/a/c");
        assert_eq!(normalize("/srv/a/.."), "/srv");
        assert_eq!(normalize("/srv/../../.."), "/");
        assert_eq!(normalize("/srv//a/"), "/srv/a");
        assert_eq!(normalize("/"), "/");
        assert_eq!(normalize("/srv/a b/한글/.."), "/srv/a b");
    }

    #[test]
    fn windows_dots_keep_the_drive_or_share_root_and_use_backslashes() {
        assert_eq!(normalize(r"C:\Users\u\..\x"), r"C:\Users\x");
        assert_eq!(normalize(r"C:\.."), r"C:\");
        assert_eq!(normalize("C:/Users/u/./docs"), r"C:\Users\u\docs");
        assert_eq!(normalize(r"C:\Users\u\a/b"), r"C:\Users\u\a\b");
        assert_eq!(normalize(r"\\host\share\dir\..\.."), r"\\host\share\");
        assert_eq!(normalize(r"\dir\..\x"), r"\x");
    }

    #[test]
    fn a_path_without_a_root_keeps_leading_parents() {
        assert_eq!(normalize("a/../.."), "..");
        assert_eq!(normalize("."), ".");
    }

    #[test]
    fn a_remote_path_splits_into_its_folder_and_name_by_the_remote_format() {
        let split = |path| {
            parent_and_name(
                path,
                tasty_remote::remote_path_syntax::RemoteSyntax::Unknown,
            )
        };
        assert_eq!(
            split("/srv/a/notes.md"),
            Some(("/srv/a".into(), "notes.md".into()))
        );
        assert_eq!(split("/notes.md"), Some(("/".into(), "notes.md".into())));
        assert_eq!(
            split(r"C:\Users\u\a.txt"),
            Some((r"C:\Users\u".into(), "a.txt".into()))
        );
        assert_eq!(split(r"C:\a.txt"), Some((r"C:\".into(), "a.txt".into())));
        assert_eq!(
            split(r"\\host\share\a.txt"),
            Some((r"\\host\share\".into(), "a.txt".into()))
        );
        assert_eq!(
            split("/srv/a b/한글.md"),
            Some(("/srv/a b".into(), "한글.md".into()))
        );
        assert_eq!(split("/"), None);
        assert_eq!(split(r"C:\"), None);
        assert_eq!(split("notes.md"), None);
    }

    #[test]
    fn drive_relative_and_posix_backslash_names_keep_their_syntax() {
        assert_eq!(normalize("C:docs"), "C:docs");
        assert_eq!(
            parent_and_name(
                r"/a/b\c",
                tasty_remote::remote_path_syntax::RemoteSyntax::Unknown
            ),
            Some(("/a".into(), r"b\c".into()))
        );
    }

    #[test]
    fn a_new_connection_forgets_the_old_home_and_only_its_own_reply_counts() {
        let mut store = ExplorerViewStore::default();
        store.begin_home_probe(7, 1);
        assert!(store.finish_home_probe(1, Some("/home/a")));
        assert_eq!(store.remote_homes.get(&7), Some(&PathBuf::from("/home/a")));

        store.begin_home_probe(7, 2);
        assert_eq!(store.remote_homes.get(&7), None);
        assert!(!store.finish_home_probe(1, Some("/home/stale")));
        assert!(store.finish_home_probe(2, None));
        assert_eq!(store.remote_homes.get(&7), None);
        assert!(!store.finish_home_probe(2, Some("/home/again")));
    }

    #[test]
    fn the_address_bar_of_a_mirror_explorer_sees_its_workspace_home() {
        let mut store = ExplorerViewStore::default();
        let panel = tasty_model::ExplorerPanel::new(1, PathBuf::from("/remote/project"));
        store.begin_home_probe(7, 1);
        assert!(store.finish_home_probe(1, Some("/home/r")));

        let view = store.get_or_init(&panel, Some(7));
        assert!(matches!(
            view.address_host(true),
            Host::Remote { home: Some(h), .. } if h == std::path::Path::new("/home/r")
        ));
        let view = store.get_or_init(&panel, Some(8));
        assert!(matches!(
            view.address_host(true),
            Host::Remote { home: None, .. }
        ));
        let view = store.get_or_init(&panel, None);
        assert!(matches!(view.address_host(false), Host::Local));
    }
}
