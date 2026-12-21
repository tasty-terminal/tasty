//! 원격 항목의 OS 숨김 표시와 링크 상태가 탐색기의 판정까지 닿는지 본다.

use tasty_remote::client_session::{RemoteDirEntry, RemoteLink};
use tasty_utils::local_path::LocalPathExt as _;

use super::remote_entry::from_remote;
use crate::explorer_ui::view::hidden::is_hidden;
use tasty_remote::remote_path_syntax::RemoteSyntax;
use tasty_utils::host_path::PathSyntax;

fn remote(name: &str, os_hidden: bool) -> RemoteDirEntry {
    RemoteDirEntry {
        name: name.into(),
        is_dir: false,
        size: 0,
        modified: None,
        ext: String::new(),
        os_hidden,
        link: RemoteLink::NotALink,
    }
}

#[test]
fn a_remote_os_hidden_mark_reaches_the_hidden_rule() {
    let entries: Vec<_> = [
        remote("desktop.ini", true),
        remote("notes.txt", false),
        remote(".env", false),
    ]
    .into_iter()
    .map(|entry| from_remote(RemoteSyntax::Unknown, Some("C:/Users/me"), entry))
    .collect();
    let hidden: Vec<bool> = entries.iter().map(is_hidden).collect();
    assert_eq!(hidden, [true, false, true]);
    assert_eq!(entries[0].path.to_str(), Some(r"C:/Users/me\desktop.ini"));
}

/// 새 server 가 실은 링크 상태로 원격 목록이 로컬과 같이 끊긴 링크를 알아본다. 열기는 이 판정으로 원인을
/// 알리고(`explorer.state.broken_link`), 폴더 링크는 폴더로 트리에도 들어간다.
#[test]
fn a_remote_link_state_reaches_the_explorer_listing() {
    use crate::core::fs_list::EntryLink;
    use crate::explorer_ui::view::ExplorerView;
    let linked = |name: &str, is_dir, link| RemoteDirEntry {
        is_dir,
        link,
        ..remote(name, false)
    };
    let entries: Vec<_> = [
        linked("docs", true, RemoteLink::Valid),
        linked("notes.md", false, RemoteLink::Valid),
        linked("gone", false, RemoteLink::Broken),
        remote("plain.txt", false),
    ]
    .into_iter()
    .map(|entry| from_remote(RemoteSyntax::Unknown, Some("/srv"), entry))
    .collect();
    assert_eq!(
        entries.iter().map(|e| e.link).collect::<Vec<_>>(),
        [
            EntryLink::Valid,
            EntryLink::Valid,
            EntryLink::Broken,
            EntryLink::NotALink
        ]
    );

    let panel = tasty_model::ExplorerPanel::new(1, std::path::PathBuf::from("/srv"));
    let mut view = ExplorerView::new();
    view.sync(&panel, Some(7));
    let request_id = view.drain_outbox().pop().expect("list request").request_id;
    assert!(view.apply_remote_list_dir_result(request_id, &panel, Ok(entries)));
    let srv = std::path::Path::new("/srv");
    assert!(view.is_broken_link(&srv.join_local("gone")));
    assert!(!view.is_broken_link(&srv.join_local("notes.md")));
    assert!(!view.is_broken_link(&srv.join_local("plain.txt")));
    let tree: Vec<String> = view
        .tree_children_of(srv, Some(7))
        .iter()
        .map(|e| e.name.clone())
        .collect();
    assert_eq!(tree, ["docs"]);
}

/// 옛 server 의 항목(링크 상태 없음)은 끊긴 링크로 보지 않는다. 지금처럼 일반 파일로 열린다.
#[test]
fn an_old_server_entry_is_never_a_broken_link() {
    let entry = from_remote(RemoteSyntax::Unknown, Some("/srv"), remote("gone", false));
    assert_eq!(entry.link, crate::core::fs_list::EntryLink::NotALink);
}

/// 원격 폴더와 이름은 이 client OS가 아니라 원격 문법으로 잇는다. `PathBuf` 비교는 Windows에서 `/`와 `\`를
/// 같게 봐 회귀를 놓치므로 글자로 비교한다.
#[test]
fn a_remote_folder_and_name_join_with_the_remote_separator() {
    let table: &[(RemoteSyntax, &str, &str)] = &[
        (
            RemoteSyntax::Announced(PathSyntax::Posix),
            "/home/user/workspace/project",
            "/home/user/workspace/project/tasty",
        ),
        (RemoteSyntax::Announced(PathSyntax::Posix), "/", "/tasty"),
        (
            RemoteSyntax::Announced(PathSyntax::Windows),
            r"C:\Users\me",
            r"C:\Users\me\tasty",
        ),
        (
            RemoteSyntax::PtyInput(PathSyntax::Windows),
            r"C:\",
            r"C:\tasty",
        ),
        (RemoteSyntax::Unknown, r"D:\work", r"D:\work\tasty"),
        (RemoteSyntax::Unknown, "/srv", "/srv/tasty"),
    ];
    for (syntax, dir, want) in table {
        let entry = from_remote(*syntax, Some(dir), remote("tasty", false));
        assert_eq!(entry.path.to_str(), Some(*want), "{syntax:?} {dir:?}");
    }
    let bare = from_remote(RemoteSyntax::Unknown, None, remote("tasty", false));
    assert_eq!(bare.path.to_str(), Some("tasty"));
}

/// 실제 응답 경로(attach 출력의 list_dir_result)로 `dir` 의 목록을 받은 explorer 트리 항목 경로.
/// 세션의 연결 문법은 `syntax` 다.
fn listed_paths(syntax: RemoteSyntax, dir: &str) -> Vec<Option<String>> {
    let (mut state, mut session, sid, root) = crate::state::tests::explorer_fixture(true);
    let ws = sid;
    // 응답은 engine 의 패널로 탭을 맞추므로 같은 패널로 view 를 만든다.
    let request_id = {
        let engine = session.borrow_mut();
        let panel = engine
            .find_surface_by_id(sid)
            .and_then(|s| s.as_any().downcast_ref::<crate::model::ExplorerPanel>())
            .expect("explorer panel");
        let view = state.explorer_views.get_or_init(panel, Some(ws));
        view.drain_outbox().pop().expect("list request").request_id
    };
    let mut sess = crate::app::attach::attach_client::tests::test_session(
        ws,
        std::collections::HashMap::new(),
    );
    sess.transport.path_syntax = syntax;
    sess.state
        .pending_list_dir_consumers
        .insert(request_id, Some(sid));
    {
        let mut engine = session.borrow_mut();
        crate::app::attach::attach_client::tests::apply_control_event_in_window(
            &mut sess,
            &mut state,
            &mut engine,
            &serde_json::json!({
                "event": "list_dir_result",
                "request_id": request_id,
                "ok": true,
                "dir": dir,
                "entries": [{"name": "tasty", "is_dir": true, "size": 0}],
                "truncated": false,
            }),
        );
    }
    let view = state.explorer_views.get_mut(sid).expect("explorer view");
    view.tree_children_of(&root, Some(ws))
        .iter()
        .map(|e| e.path.to_str().map(str::to_string))
        .collect()
}

/// 실제 응답 경로(attach 출력의 list_dir_result)에서 연결의 원격 문법이 explorer 항목 경로까지 닿는다.
#[test]
fn a_listing_reply_joins_entries_with_the_connection_path_syntax() {
    assert_eq!(
        listed_paths(RemoteSyntax::Announced(PathSyntax::Windows), r"C:\work"),
        [Some(r"C:\work\tasty".to_string())]
    );
}

/// 모양으로는 POSIX로 보이는 폴더(`//server/share/work`)도 서버가 Windows를 알렸으면 Windows 구분자로 잇는다.
/// 목록 반영이 연결 판정을 버리고 모양 추정으로 가면 `/`로 이어져 잡힌다.
#[test]
fn a_listing_reply_follows_the_announced_syntax_over_the_path_shape() {
    assert_eq!(PathSyntax::guess("//server/share/work"), PathSyntax::Posix);
    assert_eq!(
        listed_paths(
            RemoteSyntax::Announced(PathSyntax::Windows),
            "//server/share/work"
        ),
        [Some(r"//server/share/work\tasty".to_string())]
    );
}
