//! 끝난 저장을 화면, 저장 칸 위에 남길 결과, 토스트로 바꾼다. 값만 보고, 저장의 모든 끝이 여기를 지난다.
//!
//! 제목은 칸이 어떻게 달라졌는지가 정하고, 본문은 그릴 때 그 칸의 지금 모양이 정한다. 저장되지 않았다는 말은 확실할 때만 한다.
//! 답을 잃어 모르는 앞의 저장이 그 칸에 있으면, 방금 견주어 그대로임을 본 때가 아니면 확실하지 않다.

use tasty_hub_account::{SaveEnd, SlotChange};
use tasty_ui_widgets::{HubNotSaved, HubReason, HubResultKind, HubSaveMoved};

/// 저장을 부탁한 화면이 지금 어디에 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// 그 저장 화면이 그려져 있다.
    Seen,
    /// 설정의 다른 페이지가 보인다.
    Away,
    /// 설정 창을 닫았다. 다시 열었어도 그 저장 화면은 없다.
    Gone,
}

/// 저장할 칸에 답을 잃어 되었는지 모르는 앞의 변경이 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Unknown {
    #[default]
    None,
    /// 저장은 아니다.
    Other,
    Save,
}

/// 칸을 견준 때의 이 저장.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sent {
    /// 보내기 전이다.
    NotYet,
    /// 크레이트가 옛 상태로 만든 것이라며 보내지 않았다.
    Stopped,
    /// 보냈는데 Hub가 거절했다.
    Refused,
}

/// 목록을 읽어야 알릴 말이 정해지는 끝. 읽지 못하면 이것만으로 말한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    Blocked,
    Keys,
    Emptied,
    Changed,
    Stopped,
    /// 저장하지 않은 것은 확실하다.
    Certain,
}

impl Refusal {
    /// `login_ended`면 이어서 읽다가 만료됐다.
    pub(super) fn of(end: &SaveEnd) -> Option<Self> {
        Some(match end {
            SaveEnd::Blocked => Self::Blocked,
            SaveEnd::KeysChanged { .. } => Self::Keys,
            SaveEnd::Emptied => Self::Emptied,
            SaveEnd::Conflict => Self::Changed,
            SaveEnd::NotSent => Self::Stopped,
            SaveEnd::Refused { .. } => Self::Certain,
            _ => return None,
        })
    }

    pub(super) fn sent(self) -> Sent {
        match self {
            Self::Stopped => Sent::Stopped,
            _ => Sent::Refused,
        }
    }

    /// 칸을 보지 못한 채 할 수 있는 말.
    fn words(self, unknown: Unknown) -> HubResultKind {
        match self {
            Self::Blocked => HubResultKind::SaveUnsure(None),
            // 무엇이 달라졌는지 모른다. 이 제목은 저장 칸과 암호를 함께 말한다.
            Self::Keys | Self::Stopped => HubResultKind::SaveMoved(HubSaveMoved::Keys),
            Self::Emptied => HubResultKind::SaveMoved(HubSaveMoved::Emptied),
            Self::Changed => HubResultKind::SaveMoved(HubSaveMoved::Changed),
            Self::Certain if unknown == Unknown::Save => HubResultKind::SaveUnsure(None),
            Self::Certain => HubResultKind::NotSaved(HubNotSaved::Check),
        }
    }
}

/// 목록을 읽지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unread {
    KeyStore,
    Expired,
    Other,
}

/// 저장이 끝난 모양.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ending {
    /// 확실히 저장하지 않았고 까닭을 안다.
    NotSaved(HubReason),
    /// 저장할 설정을 만들지 못했거나 저장할 것이 없다. 칸이 그대로임을 본 뒤다.
    NotMade(HubNotSaved),
    /// 저장 칸의 상한을 넘은 크기.
    TooLarge(String),
    /// 되었는지 모른다.
    Unsure(HubReason),
    /// 되었는지 모른 채 로그인도 만료됐다.
    UnsureExpired(HubReason),
    /// 보내지 않은 채 로그인이 만료됐다.
    Expired,
    /// 키 저장소가 막혀 시작하지 못했는데 화면을 떠났다.
    StoreLeft,
    /// 물어볼 것이 있는데 화면이 없다.
    NotAsked,
    /// 목록을 읽어 칸을 견주었다. `locked`면 이 컴퓨터에 키가 없다.
    Compared {
        sent: Sent,
        change: SlotChange,
        locked: bool,
    },
    /// 거절된 뒤 목록을 읽지 못했다.
    Unread(Refusal, Unread),
}

/// 저장 화면을 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    /// 고른 것과 함께 두고 알린다.
    Stay,
    /// 최신 칸으로 다시 그리고 알린다.
    Redraw,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Toast {
    None,
    /// 이 결과의 제목으로 낸다.
    Now(HubResultKind),
    /// 목록이 오기 전에 페이지를 떠나면 그때 낸다.
    WhenLeft(HubResultKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Told {
    pub(super) screen: Screen,
    /// 화면에 두거나, 화면이 닫히면 저장 칸 위에 남길 말.
    pub(super) kind: Option<HubResultKind>,
    pub(super) toast: Toast,
    /// 목록이 오면 다시 정한다.
    pub(super) again: bool,
}

/// 저장이 `ending`으로 끝났을 때 할 일.
pub(super) fn settle(ending: Ending, place: Place, unknown: Unknown) -> Told {
    let not_saved = HubResultKind::NotSaved;
    let unsure = HubResultKind::SaveUnsure;
    let after_save = unknown == Unknown::Save;
    // 알림이 없는 끝을 떠난 사용자에게 말하는 제목.
    let silent = if after_save {
        unsure(None)
    } else {
        not_saved(HubNotSaved::Check)
    };
    let mut again = false;
    let (screen, kind, title) = match ending {
        Ending::NotSaved(reason) if after_save => stay(unsure(Some(reason))),
        Ending::NotSaved(reason) => stay(not_saved(HubNotSaved::Reason(reason))),
        Ending::NotMade(cause) => stay(not_saved(cause)),
        Ending::TooLarge(size) => stay(HubResultKind::TooLarge(size)),
        Ending::Unsure(reason) => stay(unsure(Some(reason))),
        Ending::UnsureExpired(reason) => close(unsure(Some(reason))),
        Ending::Expired => (Screen::Close, None, silent),
        Ending::StoreLeft if after_save => close(unsure(None)),
        Ending::StoreLeft => close(not_saved(HubNotSaved::NotMade(None))),
        Ending::NotAsked => close(not_saved(HubNotSaved::NotAsked)),
        Ending::Compared {
            sent,
            change,
            locked,
        } => compared(sent, change, locked, unknown).unwrap_or((Screen::Close, None, silent)),
        Ending::Unread(refusal, why) => {
            again = true;
            let words = refusal.words(unknown);
            // 키 저장소의 화면과 만료 페이지에는 저장 칸의 결과를 그리지 않는다.
            let shown = (why == Unread::Other).then(|| words.clone());
            if why == Unread::KeyStore && place == Place::Seen {
                return Told {
                    screen: Screen::Close,
                    kind: None,
                    toast: Toast::WhenLeft(words),
                    again,
                };
            }
            (Screen::Close, shown, words)
        }
    };
    let (screen, toast) = match place {
        Place::Seen => (screen, Toast::None),
        Place::Away | Place::Gone => (Screen::Close, Toast::Now(title)),
    };
    Told {
        screen,
        kind,
        toast,
        again,
    }
}

type Row = (Screen, Option<HubResultKind>, HubResultKind);

fn stay(kind: HubResultKind) -> Row {
    (Screen::Stay, Some(kind.clone()), kind)
}

fn close(kind: HubResultKind) -> Row {
    (Screen::Close, Some(kind.clone()), kind)
}

/// 화면이 보인 상태와 새로 읽은 상태를 견준 뒤. 새로 보이는 화면이 까닭을 말하면 없다.
fn compared(sent: Sent, change: SlotChange, locked: bool, unknown: Unknown) -> Option<Row> {
    let unsure = HubResultKind::SaveUnsure;
    let not_saved = HubResultKind::NotSaved;
    let after_save = unknown == Unknown::Save;
    let moved = |to| {
        let kind = HubResultKind::SaveMoved(to);
        // 키가 없으면 그 화면에서 다시 저장할 수 없다.
        let screen = if locked {
            Screen::Close
        } else {
            Screen::Redraw
        };
        (screen, Some(kind.clone()), kind)
    };
    Some(match (change, sent) {
        (SlotChange::Blocked, Sent::Refused) => close(unsure(None)),
        (SlotChange::Blocked, _) if after_save => close(unsure(None)),
        (SlotChange::Blocked, _) => return None,
        (SlotChange::Keys, _) => close(HubResultKind::SaveMoved(HubSaveMoved::Keys)),
        (SlotChange::Emptied, _) => moved(HubSaveMoved::Emptied),
        (SlotChange::Changed, _) => moved(HubSaveMoved::Changed),
        (SlotChange::Same, Sent::Refused) if locked => close(unsure(None)),
        (SlotChange::Same, Sent::Refused) => stay(unsure(Some(HubReason::Server))),
        (SlotChange::Same, _) if locked => close(not_saved(HubNotSaved::NoKey)),
        // 같아 보이는 이 읽기는 더 새 상태 뒤에 온 옛것일 수 있다.
        (SlotChange::Same, _) => stay(match unknown {
            Unknown::Save => unsure(None),
            Unknown::Other => not_saved(HubNotSaved::Check),
            Unknown::None => not_saved(HubNotSaved::NotSent),
        }),
    })
}
