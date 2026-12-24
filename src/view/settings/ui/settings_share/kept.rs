//! 첫 화면의 결과 알림. App이 들고 설정 창이 함께 본다. 그래서 창을 닫았다 열어도, 창이 닫힌 뒤 끝난 결과도 남는다.
//! 보지 않은 결과는 다음 일이 어떻게 끝나도 남고, Tasty를 끄면 모두 버린다.

use std::cell::RefCell;
use std::rc::Rc;

use tasty_ui_widgets::{ShareDirection, ShareNotice};

/// 끝난 일 하나의 알림. 무엇이 어느 파일에 대해 끝났는지는 `notice`에 있다.
struct Kept {
    id: u64,
    notice: ShareNotice,
    /// 사용자가 첫 화면에서 보았다.
    seen: bool,
}

/// 끝났는지 모르거나 되돌릴 수 없는 가져오기의 번호. 하나뿐이다.
const UNFINISHED: u64 = 0;

#[derive(Default)]
struct Notices {
    /// 방향마다의 결과가 밀어내지 않는다.
    unfinished: Option<ShareNotice>,
    /// 최신이 앞이다.
    export: Vec<Kept>,
    import: Vec<Kept>,
    last_id: u64,
}

/// 알림을 함께 보는 손잡이.
#[derive(Clone, Default)]
pub(crate) struct ShareNotices(Rc<RefCell<Notices>>);

impl Notices {
    fn ended(&mut self, direction: ShareDirection) -> &mut Vec<Kept> {
        match direction {
            ShareDirection::Export => &mut self.export,
            ShareDirection::Import => &mut self.import,
        }
    }
}

impl ShareNotices {
    /// `direction`의 최신 결과로 둔다. 앞의 것은 그대로 남는다.
    pub(crate) fn put(&self, direction: ShareDirection, notice: ShareNotice) {
        let mut notices = self.0.borrow_mut();
        notices.last_id += 1;
        let id = notices.last_id;
        let kept = Kept {
            id,
            notice,
            seen: false,
        };
        notices.ended(direction).insert(0, kept);
    }

    /// 같은 방향의 새 일을 시작한다. 본 결과를 지운다.
    pub(crate) fn start(&self, direction: ShareDirection) {
        let mut notices = self.0.borrow_mut();
        notices.ended(direction).retain(|kept| !kept.seen);
    }

    /// 가져오기가 끝났는지 알 수 없다. 시스템 문구는 나중에 올 수 있고, 새 문구가 없으면 앞의 것을 남긴다.
    /// 이 경고가 없던 자리면 참이다.
    pub(crate) fn unsure(&self, words: Option<String>) -> bool {
        let mut notices = self.0.borrow_mut();
        if let Some(ShareNotice::ImportUnsure { words: shown }) = &mut notices.unfinished {
            if words.is_some() {
                *shown = words;
            }
            return false;
        }
        notices.unfinished = Some(ShareNotice::ImportUnsure { words });
        true
    }

    /// 끝나지 않은 가져오기를 되돌릴 수 없다. 닫을 때까지 남는다.
    pub(crate) fn damaged(&self) {
        self.0.borrow_mut().unfinished = Some(ShareNotice::ImportDamaged);
    }

    /// 되돌렸거나 다음 가져오기가 성공해 결과를 모르는 것이 없다.
    pub(crate) fn sure(&self) {
        self.0
            .borrow_mut()
            .unfinished
            .take_if(|notice| matches!(notice, ShareNotice::ImportUnsure { .. }));
    }

    pub(crate) fn unfinished(&self) -> Option<ShareNotice> {
        self.0.borrow().unfinished.clone()
    }

    /// 보일 순서의 알림과 그 번호.
    pub(super) fn list(&self) -> Vec<(u64, ShareNotice)> {
        let notices = self.0.borrow();
        let unfinished = notices.unfinished.iter();
        let ended = notices.export.iter().chain(&notices.import);
        unfinished
            .map(|notice| (UNFINISHED, notice.clone()))
            .chain(ended.map(|kept| (kept.id, kept.notice.clone())))
            .collect()
    }

    /// 사용자가 이 번호의 알림을 보았다.
    pub(super) fn saw(&self, ids: &[u64]) {
        let mut notices = self.0.borrow_mut();
        let Notices { export, import, .. } = &mut *notices;
        for kept in export.iter_mut().chain(import) {
            kept.seen |= ids.contains(&kept.id);
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn shown_for_test(&self) -> Vec<ShareNotice> {
        self.list().into_iter().map(|(_, notice)| notice).collect()
    }

    /// 이 번호의 알림만 지우고 그 방향을 돌려준다.
    pub(super) fn dismiss(&self, id: u64) -> ShareDirection {
        let mut notices = self.0.borrow_mut();
        if id == UNFINISHED {
            notices.unfinished = None;
            return ShareDirection::Import;
        }
        let exports = notices.export.len();
        notices.export.retain(|kept| kept.id != id);
        if notices.export.len() < exports {
            return ShareDirection::Export;
        }
        notices.import.retain(|kept| kept.id != id);
        ShareDirection::Import
    }

    /// 설정 창이 닫혔다. 본 결과를 지운다.
    pub(crate) fn window_closed(&self) {
        self.start(ShareDirection::Export);
        self.start(ShareDirection::Import);
    }
}
