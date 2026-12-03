//! 원격 Explorer의 서버 원본과 클라이언트 패널 수명을 연결한다.
//! 사용자 탐색은 서버 descriptor를 바꾸지 않으므로 그 경로로 생존 여부를 판단하지 않는다.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tasty_remote::connection::ConnectionEpoch;

use crate::model::{ExplorerPanel, Surface};

struct Source {
    remote: u32,
    root: PathBuf,
    connection: ConnectionEpoch,
}

#[derive(Default)]
pub(crate) struct MirrorExplorers(HashMap<u32, Source>);

impl MirrorExplorers {
    /// 같은 서버 원본·연결이고 그 id의 객체가 이미 `ExplorerPanel`(`same_kind`)이면 패널 전체를 그대로
    /// 두고 `None`을 돌려준다. 실제 원본 변경이나 새 연결이면 원본을 기록하고 새 패널을 돌려준다. 부르는
    /// 쪽이 그 패널로 옛 객체를 바꿔 끼운다.
    #[must_use]
    pub(crate) fn sync(
        &mut self,
        local: u32,
        remote: u32,
        root: &Path,
        connection: ConnectionEpoch,
        same_kind: bool,
    ) -> Option<Box<dyn Surface>> {
        let same_source = self.0.get(&local).is_some_and(|old| {
            old.remote == remote && old.root == root && old.connection.same(&connection)
        });
        if same_source && same_kind {
            return None;
        }
        self.0.insert(
            local,
            Source {
                remote,
                root: root.to_owned(),
                connection,
            },
        );
        Some(Box::new(ExplorerPanel::new(local, root.to_owned())))
    }

    pub(crate) fn remove(&mut self, local: u32) {
        self.0.remove(&local);
    }
}
