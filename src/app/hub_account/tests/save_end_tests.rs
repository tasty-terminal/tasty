//! 저장의 모든 끝이 무엇을 말하는지. 끝, 다시 읽은 결과, 모르는 앞의 변경, 저장 화면이 있는 곳을 모두 곱한다.

use tasty_hub_account::SlotChange;
use tasty_ui_widgets::{HubNotSaved, HubReason, HubResultKind};

use crate::app::hub_account::event::SaveTitle;
use crate::app::hub_account::save_end::{
    Ending, Place, Refusal, Screen, Sent, Toast, Unknown, Unread, settle,
};

/// 화면, 남길 말, 화면이 없을 때 토스트의 제목.
type Row = (Screen, &'static str, SaveTitle);

const UNKNOWN: [Unknown; 3] = [Unknown::None, Unknown::Other, Unknown::Save];

fn check(name: &str, ending: &Ending, unknown: Unknown, (screen, kind, title): Row) {
    let name = format!("{name} {unknown:?}");
    let printed = |kind: &Option<HubResultKind>| match kind {
        Some(kind) => format!("{kind:?}"),
        None => "-".to_owned(),
    };
    let again = matches!(ending, Ending::Unread(..));
    let store = matches!(ending, Ending::Unread(_, Unread::KeyStore));

    let seen = settle(ending.clone(), Place::Seen, unknown);
    assert_eq!((seen.screen, seen.again), (screen, again), "{name}");
    assert_eq!(printed(&seen.kind), kind, "{name}");
    match seen.toast {
        // 키 저장소의 화면은 까닭을 말하지 않으므로 떠날 때 알린다.
        Toast::WhenLeft(kind) if store => assert_eq!(SaveTitle::of(&kind), Some(title), "{name}"),
        toast => assert!(toast == Toast::None && !store, "{name}: {toast:?}"),
    }
    for place in [Place::Away, Place::Gone] {
        let told = settle(ending.clone(), place, unknown);
        assert_eq!((told.screen, told.again), (Screen::Close, again), "{name}");
        assert_eq!(printed(&told.kind), kind, "{name} {place:?}");
        let Toast::Now(kind) = told.toast else {
            panic!("{name}: {:?}", told.toast);
        };
        assert_eq!(SaveTitle::of(&kind), Some(title), "{name} {place:?}");
    }
}

/// 보내기 전에 끝났거나, 다시 읽지 않아도 알 수 있는 끝.
#[test]
fn an_end_that_needs_no_list_is_told_at_once() {
    use SaveTitle::{NotSaved, TooLarge, Unsure};
    use Screen::{Close, Stay};
    let busy = HubReason::Busy;
    let size = Ending::TooLarge("4.1 MiB".to_owned());
    let words = Ending::NotMade(HubNotSaved::NotMade(Some("no themes".to_owned())));
    // 모르는 앞의 저장이 없을 때와 있을 때.
    let rows: [(&str, Ending, Row, Row); 9] = [
        (
            "not saved",
            Ending::NotSaved(busy),
            (Stay, "NotSaved(Reason(Busy))", NotSaved),
            (Stay, "SaveUnsure(Some(Busy))", Unsure),
        ),
        (
            "nothing to save",
            Ending::NotMade(HubNotSaved::Nothing),
            (Stay, "NotSaved(Nothing)", NotSaved),
            (Stay, "NotSaved(Nothing)", NotSaved),
        ),
        (
            "not made",
            words,
            (Stay, "NotSaved(NotMade(Some(\"no themes\")))", NotSaved),
            (Stay, "NotSaved(NotMade(Some(\"no themes\")))", NotSaved),
        ),
        (
            "too large",
            size,
            (Stay, "TooLarge(\"4.1 MiB\")", TooLarge),
            (Stay, "TooLarge(\"4.1 MiB\")", TooLarge),
        ),
        (
            "unsure",
            Ending::Unsure(busy),
            (Stay, "SaveUnsure(Some(Busy))", Unsure),
            (Stay, "SaveUnsure(Some(Busy))", Unsure),
        ),
        (
            "unsure and expired",
            Ending::UnsureExpired(busy),
            (Close, "SaveUnsure(Some(Busy))", Unsure),
            (Close, "SaveUnsure(Some(Busy))", Unsure),
        ),
        (
            "expired",
            Ending::Expired,
            (Close, "-", NotSaved),
            (Close, "-", Unsure),
        ),
        (
            "left at the key store",
            Ending::StoreLeft,
            (Close, "NotSaved(NotMade(None))", NotSaved),
            (Close, "SaveUnsure(None)", Unsure),
        ),
        (
            "not asked",
            Ending::NotAsked,
            (Close, "NotSaved(NotAsked)", NotSaved),
            (Close, "NotSaved(NotAsked)", NotSaved),
        ),
    ];
    for (name, ending, row, after_save) in rows {
        check(name, &ending, Unknown::None, row);
        check(name, &ending, Unknown::Other, row);
        check(name, &ending, Unknown::Save, after_save);
    }
}

/// 목록을 읽은 뒤에는 크레이트의 끝이 아니라 칸이 달라진 모양이 말을 정한다.
#[test]
fn a_new_list_decides_what_is_told() {
    use SaveTitle::{Changed, Emptied, Keys, NotSaved, Unsure};
    use Screen::{Close, Redraw, Stay};
    for unknown in UNKNOWN {
        let after_save = unknown == Unknown::Save;
        for sent in [Sent::NotYet, Sent::Stopped, Sent::Refused] {
            for locked in [false, true] {
                let row = |change| -> Row {
                    let moved = if locked { Close } else { Redraw };
                    match (change, sent) {
                        (SlotChange::Keys, _) => (Close, "SaveMoved(Keys)", Keys),
                        (SlotChange::Emptied, _) => (moved, "SaveMoved(Emptied)", Emptied),
                        (SlotChange::Changed, _) => (moved, "SaveMoved(Changed)", Changed),
                        (SlotChange::Blocked, Sent::Refused) => (Close, "SaveUnsure(None)", Unsure),
                        (SlotChange::Blocked, _) if after_save => {
                            (Close, "SaveUnsure(None)", Unsure)
                        }
                        (SlotChange::Blocked, _) => (Close, "-", NotSaved),
                        (SlotChange::Same, Sent::Refused) if locked => {
                            (Close, "SaveUnsure(None)", Unsure)
                        }
                        (SlotChange::Same, Sent::Refused) => {
                            (Stay, "SaveUnsure(Some(Server))", Unsure)
                        }
                        (SlotChange::Same, _) if locked => (Close, "NotSaved(NoKey)", NotSaved),
                        (SlotChange::Same, _) => match unknown {
                            Unknown::None => (Stay, "NotSaved(NotSent)", NotSaved),
                            Unknown::Other => (Stay, "NotSaved(Check)", NotSaved),
                            Unknown::Save => (Stay, "SaveUnsure(None)", Unsure),
                        },
                    }
                };
                for change in [
                    SlotChange::Blocked,
                    SlotChange::Keys,
                    SlotChange::Emptied,
                    SlotChange::Changed,
                    SlotChange::Same,
                ] {
                    let ending = Ending::Compared {
                        sent,
                        change,
                        // 막힌 상태에서는 키가 있는지 묻지 않는다.
                        locked: locked && change != SlotChange::Blocked,
                    };
                    let name = format!("{sent:?} {change:?} {locked}");
                    check(&name, &ending, unknown, row(change));
                }
            }
        }
    }
}

/// 거절된 뒤 읽지 못하면 거절의 말로 알린다. 키 저장소의 화면과 만료 페이지에는 저장 칸의 결과를 그리지 않는다.
#[test]
fn a_refusal_without_a_list_is_told_by_what_was_refused() {
    use SaveTitle::{Changed, Emptied, Keys, NotSaved, Unsure};
    let rows = [
        (Refusal::Blocked, "SaveUnsure(None)", Unsure),
        (Refusal::Keys, "SaveMoved(Keys)", Keys),
        (Refusal::Emptied, "SaveMoved(Emptied)", Emptied),
        (Refusal::Changed, "SaveMoved(Changed)", Changed),
        (Refusal::Stopped, "SaveMoved(Keys)", Keys),
        (Refusal::Certain, "NotSaved(Check)", NotSaved),
    ];
    for unknown in UNKNOWN {
        for (refusal, words, title) in rows {
            // 저장하지 않은 것이 확실해도, 앞의 저장이 되었는지 모르면 그것까지 되지 않았다고 하지 않는다.
            let (words, title) = match (refusal, unknown) {
                (Refusal::Certain, Unknown::Save) => ("SaveUnsure(None)", Unsure),
                _ => (words, title),
            };
            for why in [Unread::Other, Unread::KeyStore, Unread::Expired] {
                let shown = if why == Unread::Other { words } else { "-" };
                let name = format!("{refusal:?} {why:?}");
                let row = (Screen::Close, shown, title);
                check(&name, &Ending::Unread(refusal, why), unknown, row);
            }
        }
    }
}
