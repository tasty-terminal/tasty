//! mirror 터미널 크기 동기화 실패 배너의 상태와 맞춤. 탭 제목이나 재시도 상태가 바뀌어도 실패한 surface 목록이 같으면 같은
//! 인스턴스에서 내용만 바꿔, 누르거나 포커스를 둔 버튼이 그대로 이어진다.
use super::*;

impl BannerState {
    /// mirror 터미널 크기 동기화 실패의 Workspace 배너. 사용자가 닫거나 실패가 풀릴 때까지 유지한다.
    pub fn attach_size_sync(
        scope: BannerScope,
        anchor: u32,
        surfaces: Vec<u32>,
        names: Vec<String>,
        retrying: bool,
    ) -> Self {
        Self {
            content: BannerContentSource::AttachSizeSync {
                anchor,
                surfaces,
                names,
                retrying,
            },
            ..Self::from_decl(defs::BANNER_ATTACH_SIZE_SYNC, scope, defs::ATTACH_SIZE_SYNC)
        }
    }

    /// 같은 mirror의 같은 surface들이 실패했는지. 이름과 재시도 상태는 보지 않는다.
    fn same_size_failure(&self, other: &Self) -> bool {
        use BannerContentSource::AttachSizeSync;
        match (&self.content, &other.content) {
            (
                AttachSizeSync {
                    anchor: a,
                    surfaces: b,
                    ..
                },
                AttachSizeSync {
                    anchor: c,
                    surfaces: d,
                    ..
                },
            ) => self.scope == other.scope && a == c && b == d,
            _ => false,
        }
    }
}

impl BannerManager {
    /// 크기 동기화 실패 배너를 `desired` 하나로 맞춘다. 실패한 surface 목록이 같으면 인스턴스를 유지하고 내용만 바꾼다.
    /// 목록이 다르면 모두 닫고 새로 넣는다.
    pub fn sync_attach_size_sync(&mut self, desired: Option<BannerState>, origin: BannerOrigin) {
        const ID: BannerId = defs::BANNER_ATTACH_SIZE_SYNC;
        let desired = desired.filter(|_| origin == BannerOrigin::User);
        let mut current = self
            .scopes
            .values_mut()
            .flat_map(|lane| lane.shown.iter_mut().chain(lane.queue.iter_mut()))
            .filter(|b| b.id == ID);
        if let Some(banner) = &desired
            && let (Some(kept), None) = (current.next(), current.next())
            && kept.same_size_failure(banner)
        {
            kept.state.content.clone_from(&banner.content);
            return;
        }
        while self.close_by_id(ID) {}
        if let Some(banner) = desired {
            self.push_from(origin, banner);
        }
    }
}
