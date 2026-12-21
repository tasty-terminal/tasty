//! OS 키 포커스 주기의 사건 기록. 프레임 동기화의 주기 자리(`webview_sync::key_give`)가 사건을 반영한 뒤 판정하고,
//! 회수 자리와 view 수명 끝 자리가 사건을 적는다. 계약: `docs/design/systems/webview.md`.

use std::collections::BTreeSet;

use crate::webview::{GiveOutcome, WindowSample};

/// 사건 하나당 주기 호출은 한 번이다. 판정한 surface(`judged`)는 다음 사건(키 쥘 곳 바뀜, 보임 구간 시작, 그 surface
/// 의 회수 시도, view 수명 끝, 창 재활성)까지 다시 판정하지 않는다.
#[derive(Debug, Default)]
pub(crate) struct KeyFocusGive {
    /// 앞 주기 자리에서 본 게시 키 쥘 곳.
    last_holder: Option<u32>,
    /// 판정한 surface. 이미 OS 키 포커스를 쥐어 부르지 않은 판정도 든다.
    judged: Option<u32>,
    /// 마지막 판정의 결과. 부르지 않은 판정(이미 쥠)이면 `None` 이다.
    outcome: Option<GiveOutcome>,
    /// 앞 주기 자리의 표시 결정.
    shown_before: BTreeSet<u32>,
    /// 앞 주기 자리 뒤 OS 키 포커스 회수를 부른 surface.
    released: BTreeSet<u32>,
    /// 저장한 창 소유 표본(`Owned`·`NotOwned`). `Unknown` 표본은 저장하지 않는다.
    window: Option<WindowSample>,
    #[cfg(target_os = "linux")]
    pointer_cut: Option<u32>,
}

impl KeyFocusGive {
    /// 그 surface 에 OS 키 포커스 회수를 불렀다(주소 띠, 탭·workspace, W2). 회수가 실제로 됐는지는 묻지 않는다.
    pub(crate) fn note_release(&mut self, surface_id: u32) {
        self.released.insert(surface_id);
    }

    /// 그 surface 의 view 가 끝났다(지움, 문서 교체).
    pub(crate) fn forget(&mut self, surface_id: u32) {
        self.reopen(surface_id);
        self.shown_before.remove(&surface_id);
    }

    /// 이번 주기 자리까지 쌓인 사건을 반영한다. 게시 키 쥘 곳 `published`, 표시 결정 `shown`.
    pub(crate) fn apply_events(&mut self, published: Option<u32>, shown: &[u32]) {
        if published != self.last_holder {
            self.judged = None;
            self.last_holder = published;
        }
        for sid in std::mem::take(&mut self.released) {
            self.reopen(sid);
        }
        let shown: BTreeSet<u32> = shown.iter().copied().collect();
        let started: Vec<u32> = shown.difference(&self.shown_before).copied().collect();
        for sid in started {
            self.reopen(sid);
        }
        self.shown_before = shown;
    }

    /// 이번 동기화의 창 소유 표본을 반영한다. 저장값이 `NotOwned` 인데 `Owned` 를 보면 창이 다시 활성이 된 사건이라
    /// 판정을 다시 연다. `Unknown`(X focus None·PointerRoot, foreground 전환 중)은 저장값을 바꾸지 않는다.
    pub(crate) fn observe_window(&mut self, sample: WindowSample) {
        if sample == WindowSample::Unknown {
            return;
        }
        if self.window == Some(WindowSample::NotOwned) && sample == WindowSample::Owned {
            self.judged = None;
        }
        self.window = Some(sample);
    }

    /// 주기 호출이 창 비활성(`Refused(NotActive)`)으로 끝났다. 다음 `Owned` 표본이 재활성 사건이 되게 `NotOwned` 로
    /// 저장한다.
    pub(crate) fn note_not_active(&mut self) {
        self.window = Some(WindowSample::NotOwned);
    }

    /// Reconsider once on entering a toast hole, never every repaint.
    #[cfg(target_os = "linux")]
    pub(crate) fn observe_pointer_cut(&mut self, cut: Option<u32>) {
        if self.pointer_cut != cut {
            self.pointer_cut = cut;
            if let Some(sid) = cut {
                self.reopen(sid);
            }
        }
    }

    /// 그 surface 를 판정했는지.
    pub(crate) fn judged(&self, surface_id: u32) -> bool {
        self.judged == Some(surface_id)
    }

    /// 그 surface 를 판정했다. 부르지 않았으면(이미 쥠) `outcome` 은 `None` 이다.
    pub(crate) fn judge(&mut self, surface_id: u32, outcome: Option<GiveOutcome>) {
        self.judged = Some(surface_id);
        self.outcome = outcome;
    }

    /// 마지막 판정의 결과.
    pub(crate) fn outcome(&self) -> Option<GiveOutcome> {
        self.outcome
    }

    fn reopen(&mut self, surface_id: u32) {
        if self.judged == Some(surface_id) {
            self.judged = None;
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn pointer_cut_reopens_only_the_current_holder_once_per_entry() {
    let mut record = KeyFocusGive::default();
    record.judge(7, None);
    record.observe_pointer_cut(Some(8));
    assert!(record.judged(7));
    record.observe_pointer_cut(Some(7));
    assert!(!record.judged(7));
    record.judge(7, None);
    record.observe_pointer_cut(Some(7));
    assert!(record.judged(7));
    record.observe_pointer_cut(None);
    record.observe_pointer_cut(Some(7));
    assert!(!record.judged(7));
}
