//! 끝난 비우기와 받기가 남기는 말. 저장 칸의 목록 위에 놓인다.

use std::fmt;

use super::slots::{HubSlotState, HubSlots};
use super::{HubAction, HubNotice, HubNoticeId, Page};
use crate::settings::settings_share::parts::Hidden;
use crate::{ShareCopy, ShareImportCause};

/// Hub에 보낸 요청이 되지 않은 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubReason {
    Unreachable,
    Server,
    /// Hub가 요청이 너무 많다고 했다.
    Busy,
    /// 이 컴퓨터에 암호를 처리할 메모리가 부족하다.
    Memory,
}

impl HubReason {
    /// 화면과 토스트에 쓰는 문장.
    pub fn words(self, copy: ShareCopy<'_>) -> String {
        copy.get(match self {
            Self::Unreachable => "hub.themes.reason_unreachable",
            Self::Server => "hub.themes.reason_server",
            Self::Busy => "settings.hub.reason_busy",
            Self::Memory => "settings.hub.reason_memory",
        })
    }
}

/// 저장 칸을 바꾸다 다른 변경을 만났다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubConflict {
    /// 답을 받지 못한 시도가 있어, 이 컴퓨터에서 한 일이 되었는지도 모른다.
    pub unsure: bool,
}

/// 결과가 온 칸.
#[derive(Clone, PartialEq, Eq)]
pub struct HubResultSlot {
    pub n: u8,
    pub name: Option<String>,
}

/// 이름은 뺀다.
impl fmt::Debug for HubResultSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubResultSlot")
            .field("n", &self.n)
            .field("name", &self.name.as_ref().map(|_| Hidden))
            .finish()
    }
}

impl HubResultSlot {
    fn line(&self, copy: ShareCopy<'_>) -> String {
        let slot = copy.fill("settings.hub.slot", &[&self.n.to_string()]);
        match &self.name {
            Some(name) => format!("{slot} \u{b7} {name}"),
            None => slot,
        }
    }
}

/// 닫을 때까지 남는 결과 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubResult {
    pub id: u64,
    /// 로그아웃한 뒤에는 없다. 칸은 그 로그인의 것이었다.
    pub slot: Option<HubResultSlot>,
    pub kind: HubResultKind,
}

/// 받으려던 칸이 누른 뒤에 어떻게 달라졌는지. 제목만 정한다. 본문은 그릴 때 그 칸의 지금 모양을 따른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubMoved {
    /// 키 상태가 바뀌었다. 칸의 내용이 바뀌었다고는 하지 않는다.
    Keys {
        /// 그때 그 칸이 비어 있었다.
        emptied: bool,
    },
    Emptied,
    Changed,
    /// 칸은 그대로인데 이 컴퓨터에서 더는 열리지 않는다. 데이터 키가 없어졌을 때다.
    Same,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubResultKind {
    /// 비웠는지 확인하지 못했다.
    ClearUnsure(HubReason),
    /// 이 비우기는 보내지 않았고 칸은 그대로다.
    ClearNotSent {
        /// 앞서 이 칸을 바꾼 일이 되었는지 모른다. 그래서 바뀐 것이 없다고 하지 않는다.
        unsure: bool,
    },
    GetFailed(HubReason),
    /// 누른 뒤에 칸이 달라져 받지 않았다.
    GetMoved(HubMoved),
    /// 칸은 받았지만 가져오지 못했다.
    ImportFailed(ShareImportCause),
    /// 가져왔지만 적용하지 않은 설정의 라벨.
    NotApplied(Vec<String>),
}

/// 보내지 않은 비우기를 알리는 문장. 알림과 토스트에 쓴다. `unsure`는 [`HubResultKind::ClearNotSent`]와 같다.
pub fn hub_clear_not_sent(copy: ShareCopy<'_>, unsure: bool) -> String {
    let attempt = if unsure {
        String::new()
    } else {
        this_attempt(copy)
    };
    let words = copy.fill("settings.hub.clear_failed", &[&attempt]);
    words.trim_end().to_owned()
}

/// 까닭 없이, 이번 시도가 Hub에서 아무것도 바꾸지 않았다고만 하는 문장.
pub(super) fn this_attempt(copy: ShareCopy<'_>) -> String {
    let words = copy.fill("settings.hub.op_failed_desc", &[""]);
    words.trim_start().to_owned()
}

impl Page<'_, '_> {
    /// `slots`는 그 아래에 보이는 저장 칸의 자리다. 로그아웃된 페이지에는 없다.
    pub(super) fn results(
        &mut self,
        ui: &mut egui::Ui,
        results: &[HubResult],
        slots: Option<HubSlots<'_>>,
    ) {
        for result in results {
            self.result(ui, result, slots);
        }
    }

    /// 받으려던 칸의 지금 모양에서 할 수 있는 일을 말한다. `now`는 그 칸의 지금 내용이고, 보이지 않으면 없다.
    fn moved_body(&self, moved: HubMoved, now: Option<&HubSlotState>) -> String {
        let copy = self.copy;
        let row = |key| copy.fill("settings.hub.get_failed_desc", &[&copy.get(key)]);
        let emptied = matches!(moved, HubMoved::Keys { emptied: true } | HubMoved::Emptied);
        match now {
            Some(HubSlotState::Locked) => row("settings.hub.locked_desc"),
            Some(HubSlotState::Newer) => row("settings.hub.newer_desc"),
            Some(HubSlotState::Damaged) => row("settings.hub.damaged_desc"),
            Some(HubSlotState::Empty) if emptied => copy.get("settings.hub.get_emptied_desc"),
            _ => copy.get("settings.hub.get_changed_desc"),
        }
    }

    fn result(&mut self, ui: &mut egui::Ui, result: &HubResult, slots: Option<HubSlots<'_>>) {
        let copy = self.copy;
        let mut slot = result.slot.as_ref().map(|slot| slot.line(copy));
        let (base, title, body, detail) = match &result.kind {
            HubResultKind::ClearUnsure(reason) => {
                let body = copy.fill("settings.hub.clear_failed", &[&reason.words(copy)]);
                let title = slot.take().unwrap_or_default();
                (HubNotice::DANGER, title, body, None)
            }
            HubResultKind::ClearNotSent { unsure } => {
                let title = slot.take().unwrap_or_default();
                let body = hub_clear_not_sent(copy, *unsure);
                (HubNotice::DANGER, title, body, None)
            }
            HubResultKind::GetFailed(reason) => {
                let body = copy.fill("settings.hub.get_failed_desc", &[&reason.words(copy)]);
                let title = copy.get("settings.hub.get_failed");
                (HubNotice::DANGER, title, body, None)
            }
            HubResultKind::GetMoved(moved) => {
                let n = result.slot.as_ref().map(|slot| slot.n);
                let numbered =
                    |key| copy.fill(key, &[&n.map(|n| n.to_string()).unwrap_or_default()]);
                let title = match moved {
                    HubMoved::Keys { .. } => copy.get("settings.hub.op_conflict"),
                    HubMoved::Same => copy.get("settings.hub.get_failed"),
                    HubMoved::Emptied => numbered("settings.hub.emptied"),
                    HubMoved::Changed => numbered("settings.hub.conflict"),
                };
                if matches!(moved, HubMoved::Emptied | HubMoved::Changed) {
                    // 제목에 번호가 있다.
                    slot = None;
                }
                let base = match moved {
                    HubMoved::Same => HubNotice::DANGER,
                    _ => HubNotice::WARNING,
                };
                let now = n.and_then(|n| slots?.shows(n));
                (base, title, self.moved_body(*moved, now), None)
            }
            HubResultKind::ImportFailed(cause) => {
                let (body, detail) = match cause {
                    // 칸에서 가져올 때는 파일을 말하지 않는다.
                    ShareImportCause::Changed => (copy.get("settings.hub.import_changed"), None),
                    cause => cause.reason(copy),
                };
                let title = copy.get("settings.share.import_failed");
                (HubNotice::DANGER, title, body, detail)
            }
            HubResultKind::NotApplied(labels) => {
                let names = copy.list(labels);
                let body = copy.fill("settings.share.not_applied_desc", &[&names]);
                let title = copy.get("settings.share.not_applied");
                (HubNotice::WARNING, title, body, None)
            }
        };
        let notice = HubNotice {
            id: Some(HubNoticeId::Result(result.id)),
            slot: slot.as_deref(),
            body: &body,
            detail,
            buttons: &[(
                "settings.hub.unsure_close",
                HubAction::CloseResult(result.id),
            )],
            ..base
        };
        self.titled(ui, notice, &title);
    }

    /// `listed`는 저장 칸의 목록이 보이는지다. 보이지 않으면 문구가 최신 상태를 보인다고 하지 않는다.
    pub(super) fn conflict(&mut self, ui: &mut egui::Ui, conflict: HubConflict, listed: bool) {
        let body = match (conflict.unsure, listed) {
            (false, true) => "settings.hub.op_conflict_desc",
            (false, false) => "settings.hub.op_conflict_unread",
            (true, true) => "settings.hub.op_conflict_unsure",
            (true, false) => "settings.hub.op_conflict_unsure_unread",
        };
        let notice = HubNotice {
            id: Some(HubNoticeId::Conflict),
            title: "settings.hub.op_conflict",
            body: &self.copy.get(body),
            ..HubNotice::WARNING
        };
        self.notice(ui, notice);
    }
}
