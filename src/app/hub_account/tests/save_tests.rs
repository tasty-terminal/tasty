//! 저장을 누른 때부터 끝까지. 저장할 설정을 만드는 일은 시험이 대신하고, 보내는 일은 가짜 Hub가 받는다.

use tasty_hub_account::{ReadError, Reason, SlotShape};
use tasty_settings_share::current_platform;
use tasty_ui_widgets::{
    HubNotSaved, HubReason, HubResultKind, HubSaveForm, HubSaveMode, HubSaveMoved, HubSaveNotice,
    HubSlotDiff,
};

use super::super::event::SaveTitle;
use super::super::held::Change;
use super::super::save_end::Refusal;
use super::fake::{OTHER_ACCOUNT, OVERVIEW};
use super::result_tests::filled;
use super::stored::{Stored, document, section};
use super::*;

const SAVE_1: &str = "PUT /api/v1/me/settings/slots/1";
const SAVE_2: &str = "PUT /api/v1/me/settings/slots/2";
const FIRST_SAVE: &str = "PUT /api/v1/me/settings/key-state";
const NO_SLOT: [u8; 0] = [];
const SCREEN: u64 = 71;
const SEEN: SaveScreen = SaveScreen {
    page: true,
    screen: Some(SCREEN),
};
const AWAY: SaveScreen = SaveScreen {
    page: false,
    screen: Some(SCREEN),
};
/// 저장 화면이 없는 Tasty Hub 페이지.
const PAGE: SaveScreen = SaveScreen {
    page: true,
    screen: None,
};

fn form(name: &str) -> HubSaveForm {
    HubSaveForm {
        selected: ["overlay".to_owned()].into(),
        mode: HubSaveMode::Overwrite,
        name: name.to_owned(),
    }
}

/// 만든 설정. 다른 플랫폼의 섹션을 덮지 않는다.
pub(crate) fn made() -> MadeSlot {
    MadeSlot {
        bytes: document("mine", ""),
        left_out: Vec::new(),
        kept: false,
        repaired: Vec::new(),
        losses: Vec::new(),
    }
}

/// 다른 플랫폼이 저장한 섹션을 덮는 설정.
pub(crate) fn made_with_a_loss() -> MadeSlot {
    let platform = if current_platform().as_str() == "macos" {
        "linux"
    } else {
        "macos"
    };
    let old = document(
        "old",
        &section("overlay", platform, "[overlay]\ntoast_duration_ms = 100"),
    );
    let old = tasty_hub_account::Document::parse(&old).expect("a document");
    let kinds = [tasty_settings_share::doc::SectionKind::Overlay];
    let target = tasty_settings_share::desktop_target(current_platform());
    let losses = old.overwrite_warnings(&kinds, &target);
    assert_eq!(losses.len(), 1);
    MadeSlot { losses, ..made() }
}

/// 이 앱이 내용을 보일 수 없는 문서 둘. 새 형식과 손상된 것.
pub(crate) fn hidden_documents() -> [Vec<u8>; 2] {
    let newer = String::from_utf8(document("later", "")).expect("text");
    let newer = newer.replace("version = 1", "version = 2").into_bytes();
    [newer, b"not a document".to_vec()]
}

/// 저장 화면이 들은 말. 목록은 뺀다.
#[derive(Debug, Clone, PartialEq)]
enum Heard {
    Told(HubSaveNotice),
    Loss,
    Replace,
    KeyStore,
    Idle,
    Close,
}

impl Rig {
    /// 저장 화면이 `view`에 있을 때의 부탁.
    fn at(&mut self, view: SaveScreen, asks: HubAsks) {
        self.ask(HubAsks {
            save_screen: view,
            ..asks
        });
    }

    fn press_save(&mut self, listed: &Listed, n: u8) {
        let ask = SaveAsk {
            screen: SCREEN,
            listed: listed.clone(),
            n,
            form: form("mine"),
        };
        self.at(
            SEEN,
            HubAsks {
                save: Some(ask),
                ..HubAsks::default()
            },
        );
    }

    /// 만들어 달라는 설정 하나를 `made`로 준다. 저장의 번호를 돌려준다.
    pub(crate) fn made(&mut self, made: Made) -> u64 {
        let makes = self.service.take_makes();
        let [make] = &makes[..] else {
            panic!("{} to make", makes.len());
        };
        self.service.slot_made(make.number, made, &self.wake);
        make.number
    }

    /// 저장 화면에 전할 말을 창 대신 가져간다.
    pub(crate) fn save_news(&mut self) -> Vec<(u64, SaveNews)> {
        self.service.take_save_news()
    }

    /// 맡긴 읽기가 `error`로 끝난 것처럼 한다. 번호를 먼저 올려, 실제 답은 벌써 와 있어도 버려진다.
    pub(crate) fn fail_the_read(&mut self, error: ReadError) {
        assert_eq!(self.state().slots, SlotsState::Loading);
        self.service.reads += 1;
        self.answer(Answer::Read(self.service.reads, Err(error)));
    }

    fn heard(&mut self) -> Vec<Heard> {
        let news = self.service.take_save_news().into_iter();
        news.map(|(screen, news)| {
            assert_eq!(screen, SCREEN);
            match news {
                SaveNews::Told { notice, .. } => Heard::Told(notice),
                SaveNews::Loss(_) => Heard::Loss,
                SaveNews::Replace => Heard::Replace,
                SaveNews::KeyStore => Heard::KeyStore,
                SaveNews::Idle => Heard::Idle,
                SaveNews::Close => Heard::Close,
            }
        })
        .collect()
    }

    /// 칸에 저장하고, 저장이 됐는지 준다.
    pub(super) fn saves_to(&mut self, listed: &Listed, n: u8) -> bool {
        self.press_save(listed, n);
        self.made(Made::Ready(made()));
        self.save_ends();
        self.read_ends();
        self.events().contains(&HubEvent::Saved(n))
    }

    fn save_ends(&mut self) {
        self.until("the save", |state| state.saving.is_empty());
    }

    fn refresh_at(&mut self, view: SaveScreen) {
        self.at(
            view,
            HubAsks {
                refresh: true,
                ..HubAsks::default()
            },
        );
    }

    /// 목록을 다 읽거나 읽지 못할 때까지 기다린다.
    fn read_ends(&mut self) {
        self.until("the slots", |state| state.slots != SlotsState::Loading);
    }

    fn kinds(&self) -> Vec<HubResultKind> {
        let results = self.state().results.iter();
        results.map(|result| result.kind.clone()).collect()
    }

    /// 1번 칸의 저장을 보내고, `then`을 한 뒤 크레이트가 `end`를 준 것처럼 한다. 실제 답은 버려진다.
    fn save_ending(
        &mut self,
        listed: &Listed,
        end: SaveEnd,
        read_again: bool,
        then: impl FnOnce(&mut Self),
    ) {
        self.hub.refuse(SAVE_1, 400, "{}");
        let (held, release) = self.hub.hold(SAVE_1);
        self.press_save(listed, 1);
        let number = self.made(Made::Ready(made()));
        held.recv_timeout(WAIT).expect("the request");
        then(self);
        let session = self.state().session;
        let end = Finished { end, read_again };
        self.answer(Answer::Saved(session, number, end));
        drop(release);
    }

    fn stored_text(&self, at: usize) -> Option<Vec<u8>> {
        self.hub.stored(|stored| stored.slots[at].payload.clone())
    }

    fn name_in(&mut self, listed: &Listed, at: usize) -> Option<String> {
        match &listed.snapshot.slots().expect("usable")[at].shape {
            SlotShape::Open(document) => document.header().slot_name.clone(),
            _ => None,
        }
    }
}

/// 칸이 빈 계정과 이미 쓰던 계정에 저장한다. 다른 칸은 그대로다.
#[test]
fn a_save_is_sent_once_and_the_list_is_read_again() {
    for first in [false, true] {
        let mut rig = if first { Rig::signed_in() } else { filled().0 };
        let listed = rig.listed();
        rig.events();
        rig.press_save(&listed, 1);
        assert_eq!(rig.state().saving, [1]);
        // 하는 중인 칸은 또 저장하지 않는다.
        rig.press_save(&listed, 1);
        assert_eq!(rig.heard(), [Heard::Idle]);
        rig.made(Made::Ready(made()));
        rig.save_ends();
        assert_eq!(rig.events(), [HubEvent::Saved(1)]);
        assert_eq!(rig.heard(), [Heard::Close]);
        let after = rig.listed();
        assert_ne!(after, listed);
        assert_eq!(rig.name_in(&after, 0).as_deref(), Some("mine"));
        let other = rig.name_in(&after, 1);
        assert_eq!(other.as_deref(), (!first).then_some("two"));
        let sent = [rig.hub.count(SAVE_1), rig.hub.count(FIRST_SAVE)];
        assert_eq!(sent, [usize::from(!first), usize::from(first)]);
        assert_eq!(rig.kinds(), []);
    }
}

/// 저장에서 빠졌거나 고친 섹션은 저장된 뒤 저장 칸 위에 남는다.
#[test]
fn what_was_left_out_of_a_save_is_told_after_it() {
    let (mut rig, listed) = filled();
    rig.press_save(&listed, 1);
    rig.made(Made::Ready(MadeSlot {
        left_out: vec!["themes".to_owned()],
        kept: true,
        ..made()
    }));
    rig.save_ends();
    let kind = HubResultKind::Saved {
        left_out: vec!["themes".to_owned()],
        kept: true,
        repaired: Vec::new(),
    };
    assert_eq!(rig.kinds(), [kind]);
    assert_eq!(rig.events(), [HubEvent::Saved(1)]);
}

/// 저장 화면을 연 뒤에 다른 기기가 바꿨으면 덮지 않는다. 앱이 먼저 알았으면 보내지도 않는다. 새로 보인 칸에는 저장된다.
#[test]
fn a_slot_that_changed_after_it_was_shown_is_not_overwritten() {
    let overlay = |ms: u32| {
        let body = format!("[overlay]\ntoast_duration_ms = {ms}");
        section("overlay", "linux", &body)
    };
    let language = section("language", "linux", "[language]\nlanguage = \"ko\"");
    // 이 플랫폼이 읽지 않는 섹션은 저장한 때와 곳이 달라야 바뀐 것이다.
    let foreign = section("key_remote", "android", "[key_remote]");
    let elsewhere = section("easy_controls", "android", "[easy_controls]");
    let again = elsewhere.replace("2026-12-24T", "2026-12-25T");
    for known in [false, true] {
        let (mut rig, _) = filled();
        let older = format!("{}{foreign}{elsewhere}", overlay(100));
        rig.hub
            .stored(|stored| stored.other_saves(0, &document("one", &older)));
        let listed = rig.read_again();
        let newer = document(
            "newer",
            &format!("{}{language}{foreign}{again}", overlay(200)),
        );
        rig.hub.stored(|stored| stored.other_saves(0, &newer));
        let theirs = rig.stored_text(0);
        if known {
            rig.refresh_at(SEEN);
            rig.read_ends();
        }
        rig.press_save(&listed, 1);
        if !known {
            rig.made(Made::Ready(made()));
        }
        rig.save_ends();
        rig.read_ends();
        let mut news = rig.service.take_save_news();
        let Some((SCREEN, SaveNews::Told { notice, listed, .. })) = news.pop() else {
            panic!("{} news", news.len());
        };
        let diff = HubSlotDiff {
            added: vec!["language".to_owned()],
            changed: vec!["overlay".to_owned(), "easy_controls".to_owned()],
            removed: Vec::new(),
        };
        assert_eq!(notice, HubSaveNotice::Conflict(diff), "{known}");
        assert_eq!(rig.stored_text(0), theirs);
        assert_eq!(rig.hub.count(SAVE_1), usize::from(!known));
        assert_eq!((rig.events(), rig.kinds()), (vec![], vec![]));

        rig.press_save(&listed, 1);
        rig.made(Made::Ready(made()));
        rig.save_ends();
        assert_eq!(rig.events(), [HubEvent::Saved(1)]);
    }
}

/// 비워진 칸도 다시 묻는다. 다른 칸만 바뀌었으면 그대로 저장한다.
#[test]
fn only_a_change_of_the_same_slot_stops_a_save() {
    let (mut rig, listed) = filled();
    rig.hub.stored(|stored| stored.set(0, None));
    rig.press_save(&listed, 1);
    rig.made(Made::Ready(made()));
    rig.save_ends();
    assert_eq!(rig.heard(), [Heard::Told(HubSaveNotice::Emptied)]);

    let (mut rig, listed) = filled();
    rig.hub
        .stored(|stored| stored.other_saves(1, &document("newer", "")));
    rig.refresh_at(SEEN);
    rig.read_ends();
    rig.press_save(&listed, 1);
    rig.made(Made::Ready(made()));
    rig.save_ends();
    assert_eq!(rig.events(), [HubEvent::Saved(1)]);
}

/// 거절되고 다시 읽지도 못했으면 읽지 못한 까닭을 보인다. 새로 읽기 전에는 또 보내지 않는다.
#[test]
fn nothing_is_sent_again_before_the_slots_are_read() {
    for reason in [Reason::Unreachable, Reason::Server, Reason::Busy] {
        let (mut rig, listed) = filled();
        let end = SaveEnd::Refused {
            reason,
            login_ended: false,
        };
        rig.save_ending(&listed, end, false, |_| {});
        assert_eq!(rig.state().slots, SlotsState::Failed(reason));
        assert_eq!(rig.heard(), [Heard::Close]);
        let check = HubResultKind::NotSaved(HubNotSaved::Check);
        assert_eq!(rig.kinds(), [check]);

        rig.hub.accept(SAVE_1);
        rig.hub
            .stored(|stored| stored.other_saves(0, &document("newer", "")));
        let (sent, reads) = (rig.hub.count(SAVE_1), rig.hub.count(OVERVIEW));
        rig.press_save(&listed, 1);
        assert_eq!(rig.state().slots, SlotsState::Loading);
        rig.read_ends();
        assert!(rig.service.take_makes().is_empty());
        assert_eq!(rig.hub.count(OVERVIEW), reads + 1);
        assert_eq!(rig.hub.count(SAVE_1), sent);
        let changed = HubSaveNotice::Conflict(HubSlotDiff::default());
        assert_eq!(rig.heard(), [Heard::Told(changed)]);
    }
}

/// 만료된 것과 함께 온 거절은 만료 페이지다. 저장 칸이 그대로라고 하지 않고, 같은 계정으로 돌아오면 견주어 알린다.
#[test]
fn a_refusal_with_an_expiry_is_told_after_signing_in_again() {
    for changed in [false, true] {
        let (mut rig, listed) = filled();
        let end = SaveEnd::Refused {
            reason: Reason::Server,
            login_ended: true,
        };
        rig.save_ending(&listed, end, false, |_| {});
        assert_eq!(rig.state().login, LoginState::Expired { unsure: true });
        assert_eq!((rig.kinds(), rig.events()), (vec![], vec![]));
        if changed {
            rig.hub
                .stored(|stored| stored.other_saves(0, &document("newer", "")));
        }
        rig.sign_in();
        rig.listed();
        let kind = if changed {
            HubResultKind::SaveMoved(HubSaveMoved::Changed)
        } else {
            HubResultKind::SaveUnsure(Some(HubReason::Server))
        };
        assert_eq!(rig.kinds(), [kind]);
        assert_eq!(rig.events(), [HubEvent::SignedIn]);
    }
}

/// 저장 A가 되었는지 모르는 채 B를 저장하려 하면 먼저 읽는다. 그사이 적용된 A를 B가 저장된 것으로 알리지 않는다.
#[test]
fn a_late_save_is_not_taken_for_the_next_one() {
    for first in [false, true] {
        let mut rig = if first { Rig::signed_in() } else { filled().0 };
        let listed = rig.listed();
        rig.events();
        let path = if first { FIRST_SAVE } else { SAVE_1 };
        rig.hub.refuse(path, 500, "{}");
        rig.press_save(&listed, 1);
        rig.made(Made::Ready(made()));
        rig.save_ends();
        rig.read_ends();
        let unsure = HubSaveNotice::Unsure(Some(HubReason::Server));
        assert_eq!(rig.heard(), [Heard::Told(unsure)], "{first}");
        rig.hub.accept(path);
        // A가 늦게 적용됐다.
        rig.hub
            .stored(|stored| stored.other_saves(0, &document("earlier", "")));
        let sent = rig.hub.count(path);
        rig.press_save(&listed, 1);
        rig.save_ends_after_making();
        rig.read_ends();
        assert!(!rig.events().contains(&HubEvent::Saved(1)));
        let heard = rig.heard();
        if first {
            // 다른 저장이 이 계정의 키를 정했다.
            assert_eq!(heard, [Heard::Close]);
        } else {
            assert!(matches!(
                heard[..],
                [Heard::Told(HubSaveNotice::Conflict(_))]
            ));
        }
        assert!(rig.hub.count(path) <= sent + 1);
    }
}

impl Rig {
    /// 만들 것이 있으면 만들어 주고 저장이 끝나기를 기다린다.
    fn save_ends_after_making(&mut self) {
        let end = Instant::now() + WAIT;
        while !self.state().saving.is_empty() {
            assert!(Instant::now() < end, "the save did not end");
            for make in self.service.take_makes() {
                let ready = Made::Ready(made());
                self.service.slot_made(make.number, ready, &self.wake);
            }
            tasty_utils::time::sleep(Duration::from_millis(1));
            self.service.poll(&self.wake);
        }
    }
}

/// 앞의 저장이 되었는지 모르는 칸에서는 그 뒤에 확실히 실패해도 저장하지 않았다고 하지 않는다. 다른 칸과 비우기는 상관없다.
#[test]
fn a_certain_failure_does_not_deny_an_earlier_save() {
    let not_saved = SaveEnd::NotSaved(Reason::Busy);
    let (mut rig, listed) = filled();
    rig.save_ending(&listed, not_saved.clone(), false, |_| {});
    let certain = HubSaveNotice::NotSaved(HubNotSaved::Reason(HubReason::Busy));
    assert_eq!(rig.heard(), [Heard::Told(certain.clone())]);

    let slot = SlotId::new(1).expect("a slot");
    let sent = listed.snapshot.mark();
    rig.service.held.not_known(Change::Clear, slot, sent);
    rig.save_ending(&listed, not_saved.clone(), false, |_| {});
    assert_eq!(rig.heard(), [Heard::Told(certain)], "a clear");

    let unsure = SaveEnd::Unsure {
        reason: Reason::Server,
        login_ended: false,
    };
    rig.save_ending(&listed, unsure, true, |_| {});
    rig.read_ends();
    let listed = rig.listed();
    rig.heard();
    rig.save_ending(&listed, not_saved, false, |_| {});
    let unsure = HubSaveNotice::Unsure(Some(HubReason::Busy));
    assert_eq!(rig.heard(), [Heard::Told(unsure)]);
}

/// 첫 저장은 모든 칸의 키를 정한다. 되었는지 모르면 다른 칸의 다음 저장이 확실히 실패해도 저장하지 않았다고 하지 않는다.
#[test]
fn an_unknown_first_save_leaves_every_slot_unknown() {
    let mut rig = Rig::signed_in();
    let listed = rig.listed();
    rig.hub.refuse(FIRST_SAVE, 500, "{}");
    rig.press_save(&listed, 1);
    rig.made(Made::Ready(made()));
    rig.save_ends();
    rig.read_ends();
    rig.heard();

    let listed = rig.listed();
    let (held, release) = rig.hub.hold(FIRST_SAVE);
    rig.press_save(&listed, 2);
    let number = rig.made(Made::Ready(made()));
    held.recv_timeout(WAIT).expect("the request");
    let end = Finished {
        end: SaveEnd::NotSaved(Reason::Busy),
        read_again: false,
    };
    rig.answer(Answer::Saved(rig.state().session, number, end));
    drop(release);
    let unsure = HubSaveNotice::Unsure(Some(HubReason::Busy));
    assert_eq!(rig.heard(), [Heard::Told(unsure)]);
}

/// 크레이트가 보내지 않은 저장은 스스로 다시 보내지 않는다. 그대로면 이번 시도만 되지 않았다고 한다.
#[test]
fn a_save_that_was_not_sent_waits_for_the_user() {
    let (mut rig, listed) = filled();
    rig.save_ending(&listed, SaveEnd::NotSent, true, |_| {});
    assert_eq!(rig.heard(), []);
    rig.read_ends();
    let not_sent = HubSaveNotice::NotSaved(HubNotSaved::NotSent);
    assert_eq!(rig.heard(), [Heard::Told(not_sent)]);
    assert_eq!(rig.state().saving, NO_SLOT);
    assert!(rig.service.take_makes().is_empty());
}

/// 사라지는 값의 질문이 떠 있는 동안 목록이 새로 와도 답을 기다린다. 답은 그때 본 칸에만 쓴다.
#[test]
fn the_answer_about_lost_values_is_only_for_the_slot_that_was_shown() {
    for changed in [false, true] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        rig.made(Made::Ready(made_with_a_loss()));
        assert_eq!(rig.heard(), [Heard::Loss]);
        assert_eq!(rig.state().saving, NO_SLOT, "it waits for an answer");
        let at = usize::from(!changed);
        rig.hub
            .stored(|stored| stored.other_saves(at, &document("newer", "")));
        let theirs = rig.stored_text(0);
        rig.refresh_at(SEEN);
        rig.read_ends();
        assert_eq!((rig.heard(), rig.hub.count(SAVE_1)), (vec![], 0));
        rig.at(
            SEEN,
            HubAsks {
                save_anyway: Some(SCREEN),
                ..HubAsks::default()
            },
        );
        assert!(rig.service.take_makes().is_empty(), "it is already made");
        rig.save_ends();
        if changed {
            let notice = HubSaveNotice::Conflict(HubSlotDiff::default());
            assert_eq!(rig.heard(), [Heard::Told(notice)]);
            assert_eq!(rig.stored_text(0), theirs);
        } else {
            assert_eq!(rig.events(), [HubEvent::Saved(1)]);
        }
        assert_eq!(rig.hub.count(SAVE_1), usize::from(!changed));
    }
}

/// 내용을 보일 수 없는 칸은 사라지는 값이 없어도 보내기 전에 묻는다. 동의는 본 칸에만 묶이고, 다시 누르면 다시 묻는다.
#[test]
fn a_slot_that_cannot_be_shown_is_replaced_only_after_asking() {
    use tasty_hub_account::SlotShape;
    let anyway = || HubAsks {
        save_anyway: Some(SCREEN),
        ..HubAsks::default()
    };
    for (at, hidden) in hidden_documents().iter().enumerate() {
        let (mut rig, _) = filled();
        rig.hub.stored(|stored| stored.other_saves(0, hidden));
        rig.refresh_at(SEEN);
        let listed = rig.listed();
        let shape = &listed.snapshot.slots().expect("usable")[0].shape;
        let expected = [SlotShape::Newer, SlotShape::Damaged];
        assert_eq!(
            std::mem::discriminant(shape),
            std::mem::discriminant(&expected[at])
        );
        rig.press_save(&listed, 1);
        rig.made(Made::Ready(made()));
        assert_eq!(rig.heard(), [Heard::Replace]);
        rig.refresh_at(SEEN);
        rig.read_ends();
        assert_eq!((rig.heard(), rig.hub.count(SAVE_1)), (vec![], 0));

        // 묻는 동안 다른 기기가 바꿨다.
        rig.hub.stored(|stored| stored.other_saves(0, hidden));
        let theirs = rig.stored_text(0);
        rig.refresh_at(SEEN);
        rig.read_ends();
        rig.at(SEEN, anyway());
        rig.save_ends();
        let heard = rig.heard();
        assert!(
            matches!(heard[..], [Heard::Told(HubSaveNotice::Conflict(_))]),
            "{heard:?}"
        );
        assert_eq!((rig.stored_text(0), rig.hub.count(SAVE_1)), (theirs, 0));

        let listed = rig.listed();
        rig.press_save(&listed, 1);
        rig.made(Made::Ready(made()));
        assert_eq!(rig.heard(), [Heard::Replace], "it asks again");
        assert_eq!(rig.hub.count(SAVE_1), 0);
        rig.at(SEEN, anyway());
        rig.save_ends();
        assert_eq!(rig.events(), [HubEvent::Saved(1)]);
        assert_eq!(rig.hub.count(SAVE_1), 1);
    }
}

/// 그만두거나 화면을 나가면 보내지 않는다. 답하지 않고 창을 닫으면 저장하지 않은 까닭을 남긴다.
#[test]
fn a_question_that_is_not_answered_saves_nothing() {
    let [newer, _] = hidden_documents();
    for (way, made, hidden) in [
        ("cancel", Made::Ready(made_with_a_loss()), None),
        ("leave", Made::Ready(made_with_a_loss()), None),
        ("close", Made::Ready(made_with_a_loss()), None),
        ("close", Made::LeftOut(vec!["themes".to_owned()]), None),
        ("cancel", Made::Ready(made()), Some(&newer)),
        ("leave", Made::Ready(made()), Some(&newer)),
        ("close", Made::Ready(made()), Some(&newer)),
    ] {
        let (mut rig, mut listed) = filled();
        if let Some(hidden) = hidden {
            rig.hub.stored(|stored| stored.other_saves(0, hidden));
            rig.refresh_at(SEEN);
            listed = rig.listed();
        }
        rig.press_save(&listed, 1);
        rig.made(made);
        assert_eq!(rig.heard().len(), 1);
        let answer = Some(SCREEN);
        match way {
            "cancel" => rig.at(
                SEEN,
                HubAsks {
                    cancel_save: answer,
                    ..HubAsks::default()
                },
            ),
            "leave" => rig.at(
                PAGE,
                HubAsks {
                    leave_save: answer,
                    ..HubAsks::default()
                },
            ),
            _ => rig.service.window_closed(),
        }
        // 답이 늦게 와도 보내지 않는다.
        rig.at(
            SEEN,
            HubAsks {
                save_anyway: answer,
                ..HubAsks::default()
            },
        );
        assert_eq!(rig.hub.count(SAVE_1), 0);
        assert_eq!(rig.state().saving, NO_SLOT);
        if way == "close" {
            let not_asked = HubResultKind::NotSaved(HubNotSaved::NotAsked);
            assert_eq!(rig.kinds(), [not_asked]);
            let told = HubEvent::SaveTold(SaveTitle::NotSaved, 1);
            assert_eq!(rig.events(), [told]);
        } else {
            assert_eq!((rig.kinds(), rig.events()), (vec![], vec![]));
        }
    }
}

/// 만드는 동안 창을 닫았는데 물을 것이 생기면 보내지 않는다. 물을 것이 없으면 끝까지 저장한다.
#[test]
fn a_save_goes_on_after_the_window_closed_unless_it_has_to_ask() {
    for asks in [false, true] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        rig.service.window_closed();
        let ready = if asks { made_with_a_loss() } else { made() };
        rig.made(Made::Ready(ready));
        rig.save_ends();
        let event = if asks {
            HubEvent::SaveTold(SaveTitle::NotSaved, 1)
        } else {
            HubEvent::Saved(1)
        };
        assert_eq!(rig.events(), [event]);
        assert_eq!(rig.hub.count(SAVE_1), usize::from(!asks));
    }
}

/// 설정을 만들지 못했거나 너무 크면 화면에 남아 알린다. 크기는 상한보다 작아 보이지 않는다.
#[test]
fn what_could_not_be_made_is_told_on_the_screen() {
    let words = Some("the theme folder".to_owned());
    let not_made = HubNotSaved::NotMade(words.clone());
    for (made, notice) in [
        (Made::Nothing, HubSaveNotice::NotSaved(HubNotSaved::Nothing)),
        (Made::Failed(words), HubSaveNotice::NotSaved(not_made)),
        (
            Made::TooLarge(4 * 1024 * 1024 + 1),
            HubSaveNotice::TooLarge("4.1 MiB".to_owned()),
        ),
        (
            Made::LeftOut(vec!["themes".to_owned()]),
            HubSaveNotice::LeftOut(vec!["themes".to_owned()]),
        ),
    ] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        rig.made(made);
        assert_eq!(rig.heard(), [Heard::Told(notice)]);
        assert_eq!((rig.hub.count(SAVE_1), rig.kinds()), (0, vec![]));
        assert_eq!(rig.state().saving, NO_SLOT);
    }
}

/// 저장 칸의 키를 읽지 못하면 저장 화면은 뒤에 남는다. 다시 읽은 뒤에도 사용자가 누르기 전에는 보내지 않고, 떠나면 알린다.
#[test]
fn a_blocked_key_store_keeps_the_screen_until_it_is_left() {
    for way in ["read", "changed", "left", "closed"] {
        let (mut rig, listed) = filled();
        let (_held, release) = rig.hub.hold(OVERVIEW);
        rig.refresh_at(SEEN);
        rig.press_save(&listed, 1);
        rig.fail_the_read(ReadError::KeyStore(denied()));
        drop(release);
        assert_eq!(rig.heard(), [Heard::KeyStore]);
        assert_eq!(rig.state().saving, NO_SLOT);
        match way {
            "left" => rig.at(AWAY, HubAsks::default()),
            "closed" => rig.service.window_closed(),
            _ => {
                if way == "changed" {
                    rig.hub.stored(|stored| stored.set(0, None));
                }
                rig.refresh_at(SEEN);
                rig.read_ends();
                let notice = if way == "changed" {
                    HubSaveNotice::Emptied
                } else {
                    HubSaveNotice::NotSaved(HubNotSaved::NotMade(None))
                };
                assert_eq!(rig.heard(), [Heard::Told(notice)]);
                assert_eq!((rig.events(), rig.kinds()), (vec![], vec![]));
                continue;
            }
        }
        let kind = HubResultKind::NotSaved(HubNotSaved::NotMade(None));
        assert_eq!(rig.kinds(), [kind], "{way}");
        let told = HubEvent::SaveTold(SaveTitle::NotSaved, 1);
        assert_eq!(rig.events(), [told], "{way}");
        assert_eq!(rig.hub.count(SAVE_1), 0);
    }
}

/// 로그아웃하면 만들던 설정과 고른 것을 버린다. 늦게 온 결과는 새 로그인에 보이지 않는다.
#[test]
fn signing_out_drops_a_save_and_what_comes_after_it() {
    for sent in [false, true] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        let (session, make) = (rig.state().session, rig.service.take_makes().remove(0));
        if sent {
            let (held, release) = rig.hub.hold(SAVE_1);
            let ready = Made::Ready(made());
            rig.service.slot_made(make.number, ready, &rig.wake);
            held.recv_timeout(WAIT).expect("the request");
            drop(release);
        }
        rig.sign_out();
        rig.events();
        rig.heard();
        rig.hub.stored(|stored| {
            *stored = Stored::default();
            stored.account = Some(OTHER_ACCOUNT);
        });
        rig.sign_in();
        rig.listed();
        rig.events();
        let puts = rig.hub.count(SAVE_1);
        let ready = Made::Ready(made());
        rig.service.slot_made(make.number, ready, &rig.wake);
        let end = Finished {
            end: SaveEnd::Conflict,
            read_again: true,
        };
        rig.answer(Answer::Saved(session, make.number, end));
        assert_eq!(rig.state().saving, NO_SLOT);
        assert_eq!(rig.hub.count(SAVE_1), puts);
        assert_eq!((rig.events(), rig.kinds()), (vec![], vec![]));
        assert_eq!(rig.heard(), []);
        assert!(matches!(rig.state().slots, SlotsState::Loaded(_)));
    }
}

/// 여러 칸을 함께 저장한다. 창을 닫아도 모두 끝까지 하고, 다시 연 창에 하는 중임이 보인다.
#[test]
fn several_slots_are_saved_while_the_window_is_closed() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(SAVE_1);
    rig.press_save(&listed, 1);
    rig.made(Made::Ready(made()));
    held.recv_timeout(WAIT).expect("the request");
    rig.press_save(&listed, 2);
    rig.made(Made::Ready(made()));
    assert_eq!(rig.state().saving, [1, 2]);
    // 저장하는 칸은 비우지 않는다.
    rig.begin_clear(&listed, 1);
    assert_eq!(rig.state().clearing, NO_SLOT);
    rig.service.window_closed();
    rig.at(PAGE, HubAsks::default());
    assert_eq!(rig.state().saving, [1, 2]);
    drop(release);
    rig.save_ends();
    assert_eq!(rig.events(), [HubEvent::Saved(1), HubEvent::Saved(2)]);
    assert_eq!((rig.hub.count(SAVE_1), rig.hub.count(SAVE_2)), (1, 1));
    let after = rig.listed();
    assert_eq!(rig.name_in(&after, 1).as_deref(), Some("mine"));
}

/// 로그인이 만료되면 기다리던 저장은 보내지 않은 것이다. 저장 화면을 보고 있지 않던 저장만 토스트로 알린다.
#[test]
fn an_expiry_ends_every_save_that_waits() {
    let (mut rig, listed) = filled();
    rig.press_save(&listed, 1);
    let makes = rig.service.take_makes();
    let mut ask = SaveAsk {
        screen: SCREEN,
        listed: listed.clone(),
        n: 2,
        form: form("mine"),
    };
    ask.screen += 1;
    let view = SaveScreen {
        page: true,
        screen: Some(ask.screen),
    };
    rig.at(
        view,
        HubAsks {
            save: Some(ask),
            ..HubAsks::default()
        },
    );
    rig.hub.end_login();
    rig.refresh_at(view);
    rig.until("the expiry", |state| {
        matches!(state.login, LoginState::Expired { .. })
    });
    assert_eq!(rig.state().login, LoginState::Expired { unsure: false });
    let told = HubEvent::SaveTold(SaveTitle::NotSaved, 1);
    assert_eq!(rig.events(), [told]);
    let ready = Made::Ready(made());
    rig.service.slot_made(makes[0].number, ready, &rig.wake);
    assert_eq!([rig.hub.count(SAVE_1), rig.hub.count(SAVE_2)], [0, 0]);
}

/// 로그아웃하지 못하면 그사이 버려진 저장은 되었는지 모르고, 아직 보내지 않은 저장은 이어진다.
#[test]
fn a_sign_out_that_failed_tells_or_goes_on_with_the_saves() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(SAVE_1);
    rig.hub.refuse(SAVE_1, 400, "{}");
    rig.press_save(&listed, 1);
    let first = rig.made(Made::Ready(made()));
    held.recv_timeout(WAIT).expect("the request");
    rig.press_save(&listed, 2);
    rig.service.state.sign_out = SignOutStep::Working;
    let session = rig.state().session;
    let end = Finished {
        end: SaveEnd::Dropped,
        read_again: false,
    };
    rig.answer(Answer::Saved(session, first, end));
    rig.made(Made::Ready(made()));
    drop(release);
    assert_eq!((rig.heard(), rig.events()), (vec![], vec![]));
    assert_eq!(rig.hub.count(SAVE_2), 0);
    rig.answer(Answer::SignOut(SignOutEnd::KeyKept(denied())));
    let unsure = HubSaveNotice::Unsure(Some(HubReason::Server));
    assert!(rig.heard().contains(&Heard::Told(unsure)));
    rig.save_ends();
    assert_eq!(rig.hub.count(SAVE_2), 1);
    assert!(rig.events().contains(&HubEvent::Saved(2)));
}

/// 목록을 기다리던 저장은 로그아웃하는 사이 그 목록이 옛것이 됐어도 멈추지 않는다. 로그아웃하지 못하면 다시 읽고 이어 간다.
#[test]
fn a_save_that_waits_reads_again_when_its_list_got_old() {
    let (mut rig, listed) = filled();
    let (held, release) = rig.hub.hold(SAVE_1);
    rig.hub.refuse(SAVE_1, 400, "{}");
    rig.press_save(&listed, 1);
    let first = rig.made(Made::Ready(made()));
    held.recv_timeout(WAIT).expect("the request");
    rig.refresh_at(SEEN);
    rig.press_save(&listed, 2);
    rig.service.state.sign_out = SignOutStep::Working;
    // 목록이 온 뒤에 첫 저장이 버려진다. 실제 읽기의 답은 버려진다.
    rig.service.reads += 1;
    let read = Answer::Read(rig.service.reads, Ok(listed.snapshot.clone()));
    rig.answer(read);
    let session = rig.state().session;
    let end = Finished {
        end: SaveEnd::Dropped,
        read_again: false,
    };
    rig.answer(Answer::Saved(session, first, end));
    assert!(matches!(rig.state().slots, SlotsState::Loaded(_)));
    assert_eq!(rig.state().saving, [2]);
    rig.answer(Answer::SignOut(SignOutEnd::KeyKept(denied())));
    assert_eq!(rig.state().slots, SlotsState::Loading);
    drop(release);
    rig.read_ends();
    rig.made(Made::Ready(made()));
    rig.save_ends();
    assert_eq!(rig.hub.count(SAVE_2), 1);
    assert!(rig.events().contains(&HubEvent::Saved(2)));
}

/// 거절을 말한 알림을 보았거나 닫았으면 만료 페이지가 마지막 변경을 확인하라고 하지 않는다. 보지 못했으면 한다.
#[test]
fn a_refusal_that_was_read_does_not_change_the_expiry() {
    for told in ["not seen", "seen", "closed"] {
        let (mut rig, listed) = filled();
        rig.hub.refuse(OVERVIEW, 503, "{}");
        let end = SaveEnd::Refused {
            reason: Reason::Server,
            login_ended: false,
        };
        rig.save_ending(&listed, end, false, |_| {});
        assert_eq!(rig.kinds(), [HubResultKind::NotSaved(HubNotSaved::Check)]);
        let id = rig.result_ids()[0];
        match told {
            "seen" => rig.saw_results(&[id]),
            "closed" => {
                rig.at(
                    PAGE,
                    HubAsks {
                        close_result: Some(id),
                        ..HubAsks::default()
                    },
                );
            }
            _ => {}
        }
        // 한 번 더 읽지 못해도 같다.
        rig.refresh_at(PAGE);
        rig.read_ends();
        rig.hub.end_login();
        rig.refresh_at(PAGE);
        rig.read_ends();
        let unsure = told == "not seen";
        assert_eq!(rig.state().login, LoginState::Expired { unsure }, "{told}");
    }
}

/// 키 저장소에 막혔다가 페이지에 남긴 거절의 말은, 거기서 보았거나 닫았으면 떠날 때 되풀이하지 않는다.
#[test]
fn a_refusal_that_was_read_is_not_told_again_when_the_page_is_left() {
    for told in ["not seen", "seen", "closed", "window"] {
        let (mut rig, listed) = filled();
        rig.save_ending(&listed, SaveEnd::Conflict, true, |_| {});
        rig.fail_the_read(ReadError::KeyStore(denied()));
        assert_eq!((rig.events(), rig.kinds()), (vec![], vec![]));
        rig.hub.refuse(OVERVIEW, 503, "{}");
        rig.refresh_at(PAGE);
        rig.read_ends();
        assert_eq!(
            rig.kinds(),
            [HubResultKind::SaveMoved(HubSaveMoved::Changed)]
        );
        let id = rig.result_ids()[0];
        let mut asks = HubAsks::default();
        match told {
            "seen" | "window" => {
                asks.saw.results.insert(id);
            }
            "closed" => asks.close_result = Some(id),
            _ => {}
        }
        rig.at(PAGE, asks);
        if told == "window" {
            rig.service.window_closed();
        } else {
            rig.at(SaveScreen::default(), HubAsks::default());
        }
        let toast = (told == "not seen").then_some(HubEvent::SaveTold(SaveTitle::Changed, 1));
        assert_eq!(rig.events(), Vec::from_iter(toast), "{told}");
    }
}

/// 페이지에 남긴 거절의 말을 사용자가 닫았으면, 새 목록이 와도 되살리지 않는다. 닫지 않았으면 새 목록으로 다시 정한다.
#[test]
fn a_refusal_that_was_closed_does_not_come_back_with_the_list() {
    for closed in [false, true] {
        let (mut rig, listed) = filled();
        rig.hub.refuse(OVERVIEW, 503, "{}");
        rig.save_ending(&listed, SaveEnd::Conflict, true, |_| {});
        rig.read_ends();
        let changed = HubResultKind::SaveMoved(HubSaveMoved::Changed);
        assert_eq!(rig.kinds(), [changed]);
        let id = rig.result_ids()[0];
        rig.at(
            PAGE,
            HubAsks {
                close_result: closed.then_some(id),
                ..HubAsks::default()
            },
        );
        rig.hub.accept(OVERVIEW);
        rig.hub.stored(|stored| stored.set(0, None));
        rig.refresh_at(PAGE);
        rig.read_ends();
        assert!(matches!(rig.state().slots, SlotsState::Loaded(_)));
        let emptied = HubResultKind::SaveMoved(HubSaveMoved::Emptied);
        let kept: Vec<_> = (!closed).then_some(emptied).into_iter().collect();
        assert_eq!(rig.kinds(), kept, "{closed}");
    }
}

/// 저장이 끝난 뒤의 화면, 남는 알림, 토스트. 끝, 다시 읽은 결과, 저장 화면이 있는 곳을 모두 곱한다.
#[test]
fn every_end_of_a_save_is_told_where_the_user_is() {
    use HubSaveMoved::{Changed, Emptied, Keys};
    let login_ended = false;
    let reason = Reason::Server;
    let busy = HubNotSaved::Reason(HubReason::Busy);
    let unsure = || HubResultKind::SaveUnsure(Some(HubReason::Server));
    let moved = HubResultKind::SaveMoved;
    let check = HubResultKind::NotSaved(HubNotSaved::Check);
    let size = "0.1 MiB".to_owned();
    // 거절되지 않은 끝은 스스로 말하고, 거절된 끝은 목록이 말한다. 둘째 값은 만료됐을 때 저장 칸이 바뀌었을 수 있는지다.
    let ends = [
        (SaveEnd::TooLarge, false, HubResultKind::TooLarge(size)),
        (
            SaveEnd::NotSaved(Reason::Busy),
            false,
            HubResultKind::NotSaved(busy),
        ),
        (
            SaveEnd::Unsure {
                reason,
                login_ended,
            },
            true,
            unsure(),
        ),
        (SaveEnd::Dropped, true, unsure()),
        (SaveEnd::Blocked, true, HubResultKind::SaveUnsure(None)),
        (SaveEnd::KeysChanged { login_ended }, true, moved(Keys)),
        (SaveEnd::Emptied, true, moved(Emptied)),
        (SaveEnd::Conflict, true, moved(Changed)),
        (SaveEnd::NotSent, true, moved(Keys)),
        (
            SaveEnd::Refused {
                reason,
                login_ended,
            },
            true,
            check,
        ),
    ];
    for (end, may_change, kind) in ends {
        for read in ["read", "key store", "failed", "expired"] {
            for place in ["seen", "away", "closed"] {
                let name = format!("{end:?} {read} {place}");
                let refused = Refusal::of(&end).is_some();
                // 거절됐는데 읽어 보니 그대로다.
                let told = match (read, &end) {
                    ("read", SaveEnd::NotSent) => HubResultKind::NotSaved(HubNotSaved::NotSent),
                    ("read", _) if refused => unsure(),
                    _ => kind.clone(),
                };
                let mut rig = ended(&end, read, place);
                check_told(&mut rig, told, refused, (read, place));
                let login = match read {
                    "expired" => LoginState::Expired { unsure: may_change },
                    _ => stored(),
                };
                assert_eq!(rig.state().login, login, "{name}");
                assert_eq!(rig.state().saving, NO_SLOT, "{name}");
            }
        }
    }
}

/// 저장이 `end`로 끝나고 다시 읽은 결과가 `read`인 앱. 저장 화면은 `place`에 있다.
fn ended(end: &SaveEnd, read: &str, place: &str) -> Rig {
    let (mut rig, listed) = filled();
    match read {
        "failed" => rig.hub.refuse(OVERVIEW, 500, "{}"),
        "expired" => rig.hub.end_login(),
        _ => {}
    }
    rig.save_ending(&listed, end.clone(), true, |rig| match place {
        "away" => rig.at(AWAY, HubAsks::default()),
        "closed" => rig.service.window_closed(),
        _ => {}
    });
    assert_eq!(rig.state().slots, SlotsState::Loading);
    if read == "key store" {
        rig.fail_the_read(ReadError::KeyStore(denied()));
    }
    rig.read_ends();
    rig
}

/// 저장 화면이 들은 말, 페이지에 남은 알림, 토스트가 `told`를 한 번씩만 말한다.
fn check_told(rig: &mut Rig, told: HubResultKind, refused: bool, (read, place): (&str, &str)) {
    let name = format!("{told:?} {read} {place}");
    let seen = place == "seen";
    let title = SaveTitle::of(&told).expect("a title");
    let toast = (!seen).then_some(HubEvent::SaveTold(title, 1));
    assert_eq!(rig.events(), Vec::from_iter(toast), "{name}");

    let heard = rig.heard();
    let stays = !refused || read == "read";
    // 만료되면 창이 로그인이 바뀐 것을 보고 저장 화면을 닫고, 닫은 창에는 전할 말이 없다.
    if read != "expired" && place != "closed" {
        if seen && stays {
            assert!(matches!(heard[..], [Heard::Told(_)]), "{name}: {heard:?}");
        } else {
            assert_eq!(heard, [Heard::Close], "{name}");
        }
    }
    // 저장 화면에 보인 알림은 페이지에 두지 않는다. 만료로 그 화면이 사라졌으면 둔다.
    let on_page = match read {
        "expired" => !refused,
        "key store" => !(refused || seen),
        _ => !(seen && stays),
    };
    assert_eq!(
        rig.kinds(),
        Vec::from_iter(on_page.then_some(told)),
        "{name}"
    );
}

/// 키 저장소의 안내를 보다 떠나면 그때 거절의 말로 알린다. 목록이 오면 알림을 다시 정하고 토스트는 되풀이하지 않는다.
#[test]
fn a_refusal_behind_the_key_store_is_told_when_the_page_is_left() {
    let (mut rig, listed) = filled();
    rig.save_ending(&listed, SaveEnd::Conflict, true, |_| {});
    rig.fail_the_read(ReadError::KeyStore(denied()));
    assert_eq!((rig.events(), rig.kinds()), (vec![], vec![]));
    rig.at(
        SaveScreen {
            page: false,
            screen: None,
        },
        HubAsks::default(),
    );
    let told = HubEvent::SaveTold(SaveTitle::Changed, 1);
    assert_eq!(rig.events(), [told]);
    rig.hub.stored(|stored| stored.set(0, None));
    rig.refresh_at(PAGE);
    rig.read_ends();
    assert_eq!(rig.events(), []);
    let emptied = HubResultKind::SaveMoved(HubSaveMoved::Emptied);
    assert_eq!(rig.kinds(), [emptied]);
}

/// 저장 화면에서 이미 본 알림은 창을 닫거나 만료돼도 다시 말하지 않는다. 보지 못한 알림은 페이지에 남는다.
#[test]
fn a_notice_that_was_not_seen_stays_on_the_page() {
    for saw in [false, true] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        rig.made(Made::Nothing);
        let news = rig.service.take_save_news();
        let [(_, SaveNews::Told { id, .. })] = &news[..] else {
            panic!("{} news", news.len());
        };
        rig.at(
            SEEN,
            HubAsks {
                saw_save: saw.then_some(*id),
                ..HubAsks::default()
            },
        );
        rig.service.window_closed();
        let kept = HubResultKind::NotSaved(HubNotSaved::Nothing);
        let kept: Vec<_> = (!saw).then_some(kept).into_iter().collect();
        assert_eq!(rig.kinds(), kept, "{saw}");
    }
}

/// 빠진 섹션을 다시 확인받기 전에 로그인이 만료되면 창이 닫혔다고 하지 않는다. 화면을 보고 있지 않았으면 토스트로 알린다.
#[test]
fn an_expiry_before_the_left_out_sections_are_seen_does_not_blame_the_window() {
    for (view, unknown, told) in [
        (SEEN, false, None),
        (AWAY, false, Some(SaveTitle::NotSaved)),
        (AWAY, true, Some(SaveTitle::Unsure)),
    ] {
        let (mut rig, listed) = filled();
        rig.press_save(&listed, 1);
        rig.made(Made::LeftOut(vec!["themes".to_owned()]));
        rig.at(view, HubAsks::default());
        if unknown {
            let slot = SlotId::new(1).expect("a slot");
            let sent = listed.snapshot.mark();
            rig.service.held.not_known(Change::Save, slot, sent);
        }
        rig.events();
        rig.service.expire(&rig.wake);
        assert_eq!(rig.kinds(), [], "{view:?} {unknown}");
        let told: Vec<_> = told
            .map(|title| HubEvent::SaveTold(title, 1))
            .into_iter()
            .collect();
        assert_eq!(rig.events(), told, "{view:?} {unknown}");
    }
}

/// 칸의 이름은 부탁과 상태의 `Debug`에 나오지 않는다. 만들 것에는 앞뒤 공백을 뗀 이름이 간다.
#[test]
fn the_name_of_a_save_is_not_printed() {
    let (mut rig, listed) = filled();
    let ask = SaveAsk {
        screen: SCREEN,
        listed,
        n: 1,
        form: form(" NAME-66 "),
    };
    let asks = HubAsks {
        save: Some(ask),
        ..HubAsks::default()
    };
    let printed = format!("{asks:?}");
    assert!(printed.contains("overlay") && !printed.contains("NAME-66"));
    rig.at(SEEN, asks);
    let makes = rig.service.take_makes();
    assert_eq!(makes[0].slot_name.as_deref(), Some("NAME-66"));
    assert!(makes[0].document.is_some());
}
