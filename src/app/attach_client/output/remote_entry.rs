//! 원격 탐색기 목록 응답 항목을 로컬 목록과 같은 `DirEntryInfo` 로 바꾼다.

use tasty_remote::client_session::{RemoteDirEntry, RemoteLink};
use tasty_remote::remote_path_syntax::RemoteSyntax;
use tasty_utils::host_path::RemotePath;

use crate::core::fs_list::{DirEntryInfo, EntryLink};

/// `dir` 은 원격이 실제로 읽은 폴더다. 폴더와 이름은 이 연결의 원격 경로 문법(`syntax`)으로 잇고, 이 컴퓨터의
/// `Path::join` 은 쓰지 않는다(Windows client 가 POSIX 원격 폴더에 `\` 를 넣는다). 없으면 이름만으로 경로를
/// 만든다. OS 변경 값(`change`)은 없다.
/// 링크 상태와 OS 숨김 표시는 server 가 실은 값이고 옛 server 면 링크 아님·거짓이다. 필드를 모두 적어
/// 새 필드가 생기면 여기서 컴파일러가 알린다.
pub(super) fn from_remote(
    syntax: RemoteSyntax,
    dir: Option<&str>,
    entry: RemoteDirEntry,
) -> DirEntryInfo {
    // 목록 항목의 경로 타입은 아직 PathBuf 라 이은 글자를 그대로 담는다(PathBuf::from 은 구분자를 바꾸지 않는다).
    let path = match dir {
        Some(dir) => RemotePath::new(syntax.for_path(dir), dir)
            .join(&entry.name)
            .wire()
            .to_string(),
        None => entry.name.clone(),
    };
    DirEntryInfo {
        path: std::path::PathBuf::from(path),
        name: entry.name,
        is_dir: entry.is_dir,
        size: entry.size,
        modified: entry.modified,
        ext: entry.ext,
        link: match entry.link {
            RemoteLink::NotALink => EntryLink::NotALink,
            RemoteLink::Valid => EntryLink::Valid,
            RemoteLink::Broken => EntryLink::Broken,
        },
        os_hidden: entry.os_hidden,
        change: None,
    }
}
