//! 끝난 저장, 비우기, 받기가 남기는 말. 저장 칸의 목록 위에 놓인다.

use std::fmt;

use super::slots::{HubSharing, HubSlotState, HubSlots, sentences};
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

/// 저장 칸이나 공유 암호를 바꾸다 다른 변경을 만났거나, 바뀌었는지 확인하지 못했다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HubConflict {
    /// 답을 받지 못한 시도가 있어, 이 컴퓨터에서 한 일이 되었는지도 모른다.
    pub unsure: bool,
    /// 손상된 칸을 이미 비웠다.
    pub cleared: bool,
    /// 보내기 전 그대로다. 달라졌다고 하지 않는다.
    pub same: bool,
    /// 이 컴퓨터에서 아무것도 하지 않은 사이에 달라졌다. 제목만 보이고, 한 일이 어떻게 됐는지는 말하지 않는다.
    pub untouched: bool,
    /// 결과를 모르는 변경이 만든 새 복구 키를 들고 있다.
    pub held: Option<HubHeldKey>,
}

/// 결과를 모르는 채 들고 있는 새 복구 키.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubHeldKey {
    /// 암호를 켜는 변경의 것이라 앞의 키가 없다.
    First,
    Next,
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

/// 저장되지 않은 것이 확실한 까닭.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubNotSaved {
    /// 고른 섹션에 저장할 수 있는 것이 없다.
    Nothing,
    /// 저장할 설정을 만들지 못했다. 시스템이 준 문구가 있을 수 있다.
    NotMade(Option<String>),
    /// 물어볼 것이 있었는데 설정 창이 닫혔다.
    NotAsked,
    Reason(HubReason),
    /// 보내지 않고 멈췄고 칸은 그대로다.
    NotSent,
    /// 칸은 그대로인데 이 컴퓨터에 키가 없다. 암호를 넣을 때까지 그 말을 한다.
    NoKey,
    /// 앞서 한 일이 그 칸을 바꿨을 수 있거나, 그 뒤로 칸을 읽지 못했다. 칸의 지금 모양을 말한다.
    Check,
}

impl HubNotSaved {
    /// 칸의 지금 모양과 상관없는 본문과, 시스템이 준 문구. 저장 화면의 알림이 쓴다.
    pub(super) fn words(&self, copy: ShareCopy<'_>) -> (String, Option<&str>) {
        let key = match self {
            Self::Reason(reason) => return (reason.words(copy), None),
            Self::NotSent => return (this_attempt(copy), None),
            Self::NotMade(words) => {
                return (copy.get("settings.hub.save_not_made"), words.as_deref());
            }
            Self::Nothing => "settings.hub.save_none",
            Self::NotAsked => "settings.hub.save_not_asked",
            Self::NoKey => "settings.hub.pw_locked_desc",
            Self::Check => "settings.hub.save_check_unread",
        };
        (copy.get(key), None)
    }
}

/// 저장하려던 칸이 어떻게 달라졌는지. 제목만 정하고, 본문은 그릴 때 그 칸의 지금 모양을 따른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSaveMoved {
    Keys,
    Emptied,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubResultKind {
    /// 저장했지만 여기 있는 그대로는 아니다.
    Saved {
        /// 저장할 수 없어 빠진 섹션.
        left_out: Vec<String>,
        /// 빠진 섹션 가운데 칸에 전부터 있던 것이 있다.
        kept: bool,
        /// 값을 고쳐서 저장한 섹션.
        repaired: Vec<String>,
    },
    NotSaved(HubNotSaved),
    /// 저장했는지 확인하지 못했다. 까닭을 모르면 칸의 지금 모양을 말한다.
    SaveUnsure(Option<HubReason>),
    SaveMoved(HubSaveMoved),
    /// 저장 칸의 상한을 넘은 크기.
    TooLarge(String),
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

/// 저장하려던 칸의 지금 모양에서 할 수 있는 일을 말한다. 제목이 그 칸의 내용이 바뀌었다고 하면 `contents`가 참이다.
pub(super) fn saved_body(
    copy: ShareCopy<'_>,
    contents: bool,
    now: Option<&HubSlotState>,
) -> String {
    copy.get(match now {
        Some(HubSlotState::Locked) => "settings.hub.locked_desc",
        Some(HubSlotState::Newer | HubSlotState::Damaged) => "settings.hub.conflict_hidden",
        Some(_) if contents => "settings.hub.conflict_desc",
        Some(_) => "settings.hub.save_check",
        None if contents => "settings.hub.conflict_unread",
        None => "settings.hub.save_check_unread",
    })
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
        let n = result.slot.as_ref().map(|slot| slot.n);
        let numbered = |key| copy.fill(key, &[&n.map(|n| n.to_string()).unwrap_or_default()]);
        let now = n.and_then(|n| slots?.shows(n));
        let mut more = None;
        let (base, title, body, detail) = match &result.kind {
            HubResultKind::Saved {
                left_out,
                kept,
                repaired,
            } => {
                slot = None;
                let changed = || {
                    let names = copy.sections(repaired);
                    copy.fill("settings.share.repaired_desc", &[&names])
                };
                if left_out.is_empty() {
                    let title = numbered("settings.hub.repaired");
                    (HubNotice::INFO, title, changed(), None)
                } else {
                    let names = copy.sections(left_out);
                    let mut body = copy.fill("settings.hub.left_out_desc", &[&names]);
                    if *kept {
                        let kept = copy.get("settings.hub.left_out_kept");
                        body = sentences(copy, &body, &kept);
                    }
                    more = (!repaired.is_empty()).then(changed);
                    let title = numbered("settings.hub.left_out");
                    (HubNotice::WARNING, title, body, None)
                }
            }
            HubResultKind::NotSaved(cause) => {
                slot = None;
                let locked = matches!(
                    slots,
                    Some(HubSlots::List(list)) if list.sharing == HubSharing::Locked
                );
                let (body, detail) = match cause {
                    HubNotSaved::NoKey if locked => cause.words(copy),
                    HubNotSaved::NoKey | HubNotSaved::Check => (saved_body(copy, false, now), None),
                    _ => cause.words(copy),
                };
                let title = numbered("settings.hub.not_saved");
                (HubNotice::DANGER, title, body, detail)
            }
            HubResultKind::SaveUnsure(reason) => {
                let body = match reason {
                    Some(reason) => {
                        copy.fill("settings.hub.save_failed_desc", &[&reason.words(copy)])
                    }
                    None => saved_body(copy, false, now),
                };
                let title = copy.get("settings.hub.save_failed");
                (HubNotice::DANGER, title, body, None)
            }
            HubResultKind::SaveMoved(moved) => {
                let title = match moved {
                    HubSaveMoved::Keys => copy.get("settings.hub.op_conflict"),
                    HubSaveMoved::Emptied => numbered("settings.hub.emptied"),
                    HubSaveMoved::Changed => numbered("settings.hub.conflict"),
                };
                let contents = *moved != HubSaveMoved::Keys;
                if contents {
                    // 제목에 번호가 있다.
                    slot = None;
                }
                (
                    HubNotice::WARNING,
                    title,
                    saved_body(copy, contents, now),
                    None,
                )
            }
            HubResultKind::TooLarge(size) => {
                let body = copy.fill("settings.hub.too_large_desc", &[size]);
                let title = copy.get("settings.hub.too_large");
                (HubNotice::DANGER, title, body, None)
            }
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
            more: more.as_deref(),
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
        let mut body = match conflict.untouched {
            true => String::new(),
            false => self.copy.get(conflict_key(conflict, listed)),
        };
        // 최신 상태가 보이고 달라졌으면 그 변경은 이미 정해졌거나, 다른 알림과 합친 말이라 어느 것인지 가리킬 수 없다.
        if let Some(held) = conflict.held
            && (conflict.same || conflict.unsure && !listed)
        {
            body = sentences(self.copy, &body, &self.copy.get(held.key()));
        }
        let notice = HubNotice {
            id: Some(HubNoticeId::Conflict),
            title: if conflict.same {
                "settings.hub.unsure_title"
            } else {
                "settings.hub.op_conflict"
            },
            body: &body,
            ..HubNotice::WARNING
        };
        self.notice(ui, notice);
    }
}

impl HubHeldKey {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::First => "settings.hub.unsure_key_first",
            Self::Next => "settings.hub.unsure_key",
        }
    }
}

fn conflict_key(conflict: HubConflict, listed: bool) -> &'static str {
    match (conflict.unsure, conflict.cleared, listed) {
        (false, false, true) => "settings.hub.op_conflict_desc",
        (false, false, false) => "settings.hub.op_conflict_unread",
        (false, true, true) => "settings.hub.op_conflict_cleared",
        (false, true, false) => "settings.hub.op_conflict_cleared_unread",
        (true, false, true) => "settings.hub.op_conflict_unsure",
        (true, false, false) => "settings.hub.op_conflict_unsure_unread",
        (true, true, true) => "settings.hub.op_conflict_unsure_cleared",
        (true, true, false) => "settings.hub.op_conflict_unsure_cleared_unread",
    }
}
