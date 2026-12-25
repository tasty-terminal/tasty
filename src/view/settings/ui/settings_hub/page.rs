//! App의 상태를 화면이 그릴 값으로 바꾼다.

use std::borrow::Cow;

use tasty_account_hub::LoginProvider;
use tasty_hub_account::{
    Block, CancelReason, RecordWrite, RecordsProblem, Sharing, SignInFailure, Slot, SlotShape,
    Snapshot, Storage,
};
use tasty_settings_share::current_platform;
use tasty_settings_share::doc::Target;
use tasty_ui_widgets::{
    HubAccountView, HubBody, HubItems, HubRecordProblem, HubRecordUnsaved, HubResult,
    HubResultKind, HubSharing, HubSignIn, HubSignInEnd, HubSlot, HubSlotList, HubSlotSaved,
    HubSlotState, HubSlots, HubUnsureSignIn, ShareWait,
};

use super::super::settings_share::local_time;
use crate::app::hub_account::{
    BrowserStep, ForgetStep, HubAccountState, Listed, LoginState, SignInState, SignOutStep,
    SlotsState, hub_reason, is_about_slots,
};

/// 목록의 행과, 비우거나 저장하거나 받는 칸의 표시.
#[derive(Clone, Copy)]
pub(super) struct Rows<'a> {
    pub(super) slots: &'a [HubSlot],
    pub(super) clearing: &'a [(u8, ShareWait)],
    pub(super) saving: &'a [(u8, ShareWait)],
    pub(super) getting: Option<(u8, ShareWait)>,
}

pub(super) fn listed(state: &HubAccountState) -> Option<&Listed> {
    match &state.slots {
        SlotsState::Loaded(listed) => Some(listed),
        _ => None,
    }
}

/// 키 저장소를 읽지 못한 까닭. 로그인을 읽지 못한 것과 저장 칸의 키를 읽지 못한 것이 있다.
pub(super) fn store_failure(state: &HubAccountState) -> Option<String> {
    match (&state.login, &state.slots) {
        (LoginState::Locked(error), _)
        | (LoginState::SignedIn { .. }, SlotsState::KeyStore(error)) => Some(error.to_string()),
        _ => None,
    }
}

/// `wait`는 저장된 로그인을 읽는 동안의 표시, `list`는 [`listed`]의 칸, `store`는 [`store_failure`]다.
pub(super) fn body<'a>(
    state: &'a HubAccountState,
    wait: ShareWait,
    list: Rows<'a>,
    store: Option<&'a str>,
) -> HubBody<'a> {
    // 키를 읽지 못한 것은 칸이 암호로 잠긴 것이 아니다. 로그인을 읽지 못한 때와 같은 화면이다.
    if let Some(words) = store {
        return HubBody::StoreFailed(words);
    }
    let storage = match &state.login {
        LoginState::Unread | LoginState::Reading | LoginState::Locked(_) => {
            return HubBody::ReadingStore(wait);
        }
        LoginState::SignedOut { .. } => return HubBody::SignedOut(sign_in(&state.sign_in)),
        LoginState::Expired { unsure } => {
            // 확인하지 못한 변경의 팝업이 다시 로그인하게 한다. 뒤의 페이지는 그 단계를 되풀이하지 않는다.
            if state.keys.unsure().is_some() {
                return HubBody::SignedOut(HubSignIn::Expired { unsure: true });
            }
            return HubBody::SignedOut(match &state.sign_in {
                SignInState::Idle => HubSignIn::Expired {
                    // 위의 알림이 일부는 적용했다고 하는데 설정이 그대로라고 하지 않는다.
                    unsure: *unsure || not_applied(state),
                },
                started => sign_in(started),
            });
        }
        LoginState::Unusable(problem) => return record(problem, &state.forget),
        LoginState::Failed(words) => return HubBody::LoginUnread(words),
        LoginState::SignedIn { storage } => storage,
    };
    let profile = state.profile.as_ref();
    HubBody::SignedIn {
        account: HubAccountView {
            name: profile.and_then(|profile| profile.display_name.as_deref()),
            service: profile.and_then(|profile| service(profile.login_provider)),
            memory_only: login_unsaved(storage),
            key_memory_only: key_unsaved(state),
        },
        key_gone: state.keys.gone && !state.returning,
        conflict: state.conflict.filter(|_| !state.returning),
        slots: slots(&state.slots, list),
    }
}

fn login_unsaved(storage: &Storage) -> bool {
    matches!(storage, Storage::MemoryNoKeyStore(_))
}

/// 이 컴퓨터가 가진 키가 메모리에만 있다. 키 저장소와 기록 파일 가운데 무엇 때문이든 같다.
fn key_unsaved(state: &HubAccountState) -> bool {
    let storage = state.keys.storage.as_ref();
    storage.is_some_and(|storage| *storage != Storage::System)
}

/// 암호로 연 키를 이 컴퓨터가 기억한다고 말할 수 있는지. 바뀌기 전의 키를 저장하지 못했어도 그렇게 말하지 않는다.
pub(super) fn remembers_keys(state: &HubAccountState) -> bool {
    let login = matches!(&state.login, LoginState::SignedIn { storage } if login_unsaved(storage));
    !login && !key_unsaved(state)
}

fn not_applied(state: &HubAccountState) -> bool {
    let mut kinds = state.results.iter().map(|result| &result.kind);
    kinds.any(|kind| matches!(kind, HubResultKind::NotApplied(_)))
}

/// 지금 그릴 결과. 저장 칸에서 한 일의 결과는 만료된 뒤 목록을 다시 읽을 때까지 그리지 않는다.
pub(super) fn results(state: &HubAccountState) -> Cow<'_, [HubResult]> {
    if !state.returning {
        return Cow::Borrowed(&state.results);
    }
    let kept = state.results.iter();
    Cow::Owned(
        kept.filter(|result| !is_about_slots(&result.kind))
            .cloned()
            .collect(),
    )
}

/// 이름은 어느 언어에서나 같다.
pub(super) fn service(provider: LoginProvider) -> Option<&'static str> {
    match provider {
        LoginProvider::Github => Some("GitHub"),
        LoginProvider::Google => Some("Google"),
        LoginProvider::Naver => Some("Naver"),
        _ => None,
    }
}

fn record<'a>(problem: &'a RecordsProblem, forget: &'a ForgetStep) -> HubBody<'a> {
    let (problem, words) = match problem {
        RecordsProblem::Unreadable(words) => (HubRecordProblem::Unreadable, Some(words)),
        RecordsProblem::Newer => (HubRecordProblem::Newer, None),
        RecordsProblem::Damaged => (
            HubRecordProblem::Damaged,
            match forget {
                ForgetStep::FileKept(words) => Some(words),
                _ => None,
            },
        ),
    };
    HubBody::Record {
        problem,
        words: words.map(String::as_str),
    }
}

fn sign_in(state: &SignInState) -> HubSignIn {
    match state {
        SignInState::Idle => HubSignIn::Out(None),
        SignInState::Waiting { browser, .. } => match browser {
            BrowserStep::Opening => HubSignIn::Opening,
            BrowserStep::Opened => HubSignIn::Waiting,
            BrowserStep::Failed => HubSignIn::OpenFailed,
        },
        SignInState::Ended(failure) => HubSignIn::Out(match failure {
            SignInFailure::Canceled(CancelReason::User) => Some(HubSignInEnd::Canceled),
            SignInFailure::Canceled(CancelReason::Timeout) => Some(HubSignInEnd::TimedOut),
            SignInFailure::Canceled(_) => None,
            SignInFailure::Denied => Some(HubSignInEnd::Denied),
            SignInFailure::Port => Some(HubSignInEnd::Port),
            SignInFailure::OtherAccount => Some(HubSignInEnd::OtherAccount),
            SignInFailure::Failed => Some(HubSignInEnd::Failed),
        }),
    }
}

/// 확인하지 못한 변경의 팝업에서 하는 로그인의 단계.
pub(super) fn unsure_sign_in(state: &SignInState) -> HubUnsureSignIn {
    match sign_in(state) {
        HubSignIn::Out(end) => HubUnsureSignIn::Out(end),
        HubSignIn::Opening => HubUnsureSignIn::Opening,
        HubSignIn::Waiting => HubUnsureSignIn::Waiting,
        HubSignIn::OpenFailed => HubUnsureSignIn::OpenFailed,
        HubSignIn::Expired { .. } => HubUnsureSignIn::Out(None),
    }
}

fn slots<'a>(state: &'a SlotsState, list: Rows<'a>) -> HubSlots<'a> {
    let snapshot = match state {
        SlotsState::Failed(reason) => return HubSlots::Failed(hub_reason(*reason)),
        SlotsState::Loaded(listed) => &listed.snapshot,
        SlotsState::Unread | SlotsState::Loading | SlotsState::KeyStore(_) => {
            return HubSlots::Loading;
        }
    };
    match snapshot.block() {
        Some(Block::KeyStateMissing) => HubSlots::Missing,
        Some(Block::KeyStateNewer) => HubSlots::KeyNewer,
        Some(Block::KeyStateBad) => HubSlots::KeyBad,
        Some(Block::Stale) => HubSlots::Stale,
        Some(Block::Refused) => HubSlots::Refused,
        None => HubSlots::List(HubSlotList {
            slots: list.slots,
            sharing: match snapshot.sharing() {
                Some(Sharing::Encrypted) => HubSharing::On,
                Some(Sharing::Locked) => HubSharing::Locked,
                Some(Sharing::Unused | Sharing::Plain) | None => HubSharing::Off,
            },
            clearing: list.clearing,
            saving: list.saving,
            getting: list.getting,
        }),
    }
}

/// 문서의 섹션을 살펴보므로 읽을 때마다 한 번만 부른다.
pub(super) fn rows(snapshot: &Snapshot) -> Vec<HubSlot> {
    snapshot
        .slots()
        .into_iter()
        .flatten()
        .zip(1..)
        .map(|(slot, n)| row(slot, n))
        .collect()
}

fn row(slot: &Slot, n: u8) -> HubSlot {
    let zone = crate::clock::local_zone();
    HubSlot {
        n,
        at: slot
            .saved_at
            .as_deref()
            .map(|at| local_time(at, &zone))
            .unwrap_or_default(),
        state: match &slot.shape {
            SlotShape::Older => HubSlotState::Older,
            SlotShape::Empty => HubSlotState::Empty,
            SlotShape::Newer => HubSlotState::Newer,
            SlotShape::Damaged => HubSlotState::Damaged,
            SlotShape::Locked => HubSlotState::Locked,
            SlotShape::Open(document) => {
                let target = Target {
                    platform: current_platform(),
                    knows_icon: None,
                    knows_key: None,
                    accepts_svg: None,
                };
                let sections = document.list(&target);
                // 마지막 저장이 쓴 섹션이 그 저장의 플랫폼을 안다. 앞선 저장이 남긴 섹션은 더 옛 시각을 가진다.
                let last = sections
                    .iter()
                    .max_by_key(|entry| entry.provenance.saved_at.as_str().trim_end_matches('Z'));
                HubSlotState::Saved(HubSlotSaved {
                    name: document.header().slot_name.clone(),
                    platform: last
                        .map(|entry| entry.provenance.platform.as_str().to_owned())
                        .unwrap_or_default(),
                    device: document.header().device_name.clone(),
                    sections: sections.iter().map(|entry| entry.name.to_owned()).collect(),
                })
            }
        },
    }
}

/// 남은 항목의 알림. 기록도 쓰지 못했으면 다음 실행이 그 항목을 쓸 수 있다.
pub(super) fn items_left(state: &HubAccountState) -> Option<(HubItems, String)> {
    let left = state.notices.items_left.as_ref()?;
    let unsaved = matches!(left.record, RecordWrite::InMemory(_));
    let items = match (left.items.login, left.items.key_unmarked) {
        (true, true) if unsaved => HubItems::BothUnsaved,
        (true, _) if unsaved => HubItems::LoginUnsaved,
        (true, _) => HubItems::Login,
        (false, true) => HubItems::KeyUnsaved,
        (false, false) => HubItems::Key,
    };
    Some((items, left.reason.to_string()))
}

pub(super) fn record_unsaved(state: &HubAccountState) -> Option<HubRecordUnsaved<'_>> {
    let words = state.record_unsaved.as_deref()?;
    let sign_in = matches!(
        &state.login,
        LoginState::SignedIn {
            storage: Storage::MemoryNoRecord(_)
        }
    );
    Some(HubRecordUnsaved { words, sign_in })
}

/// 로그아웃하지 못한 까닭.
pub(super) fn sign_out_failure(state: &HubAccountState) -> Option<String> {
    match &state.sign_out {
        SignOutStep::KeyKept(error) | SignOutStep::LoginKept(error) => Some(error.to_string()),
        SignOutStep::Idle | SignOutStep::Working => None,
    }
}
