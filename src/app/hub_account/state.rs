//! 설정 창이 보는 상태와 창이 누른 것. 세션과 토큰은 넣지 않는다.
//!
//! 이름과 설정값은 `Debug`에 나오지 않아야 한다. 계정의 표시 이름은 `AccountProfile`째로 두고, 기기 이름은 [`PrivateText`]에
//! 담는다.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use tasty_account_hub::AccountProfile;
use tasty_hub_account::{
    Document, KeyError, LeftItems, NewKey, Pages, Reason, RecordWrite, RecordsProblem,
    SignInFailure, Snapshot, Storage,
};
use tasty_ui_widgets::{HubConflict, HubResult, HubResultKind, HubResultSlot};

use super::key_state::{KeyAsk, KeysState};
use super::saving::SaveAsk;
use crate::app::files::os_open::PrivateUri;
use crate::view::file_chooser::SaveTarget;

/// `Debug`에 나오지 않는 글.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct PrivateText(String);

impl From<String> for PrivateText {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl std::ops::Deref for PrivateText {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PrivateText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "\"\"" } else { ".." })
    }
}

/// 창이 이 프레임에 누른 것.
#[derive(Debug, Default)]
pub(crate) struct HubAsks {
    /// 이 창에서 Tasty Hub 페이지를 처음 열었거나 저장된 로그인을 다시 읽으려 한다.
    pub(crate) open: bool,
    /// 로그인을 시작한다. 브라우저에 보일 문서를 함께 준다.
    pub(crate) sign_in: Option<Pages>,
    pub(crate) cancel_sign_in: bool,
    /// 기다리는 로그인의 주소를 브라우저에서 다시 연다.
    pub(crate) open_browser_again: bool,
    pub(crate) sign_out: bool,
    /// 손상된 기록을 지운다. 사용자의 확인을 받은 뒤다.
    pub(crate) forget_records: bool,
    /// 저장 칸을 새로 읽는다.
    pub(crate) refresh: bool,
    /// 이 목록을 보고 확인한 칸을 비운다.
    pub(crate) clear: Option<(Listed, u8)>,
    /// 저장 화면에서 저장을 눌렀다.
    pub(crate) save: Option<SaveAsk>,
    /// 이 번호의 저장 화면에서, 사라지는 값을 보고 계속하기로 했다.
    pub(crate) save_anyway: Option<u64>,
    /// 그 질문에서 그만두었다.
    pub(crate) cancel_save: Option<u64>,
    /// 이 번호의 저장 화면을 나갔다.
    pub(crate) leave_save: Option<u64>,
    /// 저장 화면이 그린 알림의 번호.
    pub(crate) saw_save: Option<u64>,
    /// 지금 저장 화면이 있는 곳.
    pub(crate) save_screen: SaveScreen,
    /// 이 목록에서 고른 칸을 받는다.
    pub(crate) get: Option<(Listed, u8)>,
    /// 받는 칸을 볼 페이지를 떠났다.
    pub(crate) leave_get: bool,
    /// 받은 칸에서 고른 섹션을 이 컴퓨터에 가져오기 시작했다.
    pub(crate) importing: bool,
    /// 칸에서 가져온 결과 가운데 페이지에 남길 것.
    pub(crate) imported: Vec<(SlotOrigin, HubResultKind)>,
    /// 이 목록을 보고 확인한 계정의 기록을 이 컴퓨터에서 지운다.
    pub(crate) forget_account: Option<Listed>,
    /// 공유 암호의 작업을 눌렀다.
    pub(crate) key: Option<KeyAsk>,
    /// 처리 중이 아닌 암호 작업의 팝업을 닫았다.
    pub(crate) close_key_work: bool,
    /// 팝업에서 아무것도 누르지 않은 사이에 다른 곳에서 암호가 바뀌어, 이 목록이 보인 때 팝업을 닫았다.
    pub(crate) keys_moved: Option<Listed>,
    /// 손상된 칸을 비우고 이어 가기로 했다.
    pub(crate) clean_slots: bool,
    /// 되었는지 모르는 암호 변경을 다시 확인한다.
    pub(crate) confirm_change: bool,
    /// 이 복구 키를 여기에 쓴다.
    pub(crate) save_key: Option<(NewKey, SaveTarget)>,
    /// 이 복구 키를 간직했다고 했다.
    pub(crate) key_done: Option<NewKey>,
    /// 이 목록에서 잃은 복구 키의 알림을 닫았다.
    pub(crate) close_key_gone: Option<Listed>,
    /// 이 기기 이름을 쓴다. 비었으면 이름을 지운다.
    pub(crate) device_name: Option<PrivateText>,
    /// 페이지나 팝업이 그린 알림과 실패.
    pub(crate) saw: Seen,
    /// 지금 내용을 본 칸. 그 목록의 번호와 칸의 번호다.
    pub(crate) saw_rows: BTreeSet<(u64, u8)>,
    pub(crate) close_link_notice: bool,
    pub(crate) close_items_notice: bool,
    pub(crate) close_record_notice: bool,
    pub(crate) close_sign_out_failure: bool,
    pub(crate) close_forget_failure: bool,
    pub(crate) close_result: Option<u64>,
}

/// 열려 있는 저장 화면과, 설정 창에 Tasty Hub 페이지가 보이는지.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SaveScreen {
    pub(crate) page: bool,
    /// 다른 페이지를 보는 동안에도 남는다.
    pub(crate) screen: Option<u64>,
}

impl HubAsks {
    /// 저장 칸의 목록이나 행을 곧 바꿀 일을 App이 아직 가져가지 않았다.
    pub(crate) fn changes_the_slots(&self) -> bool {
        self.open
            || self.refresh
            || self.clear.is_some()
            || self.forget_account.is_some()
            || self.key.is_some()
    }

    /// 아직 상태에 남아 있는 알림을 닫으려 하는지.
    pub(crate) fn closes_a_notice(&self) -> bool {
        self.close_link_notice
            || self.close_items_notice
            || self.close_record_notice
            || self.close_sign_out_failure
            || self.close_forget_failure
            || self.close_result.is_some()
            || self.close_key_gone.is_some()
    }
}

/// 설정을 받은 칸. 로그인이 바뀐 뒤에는 앞 로그인의 칸이라 이름을 말하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SlotOrigin {
    /// 받을 때의 [`HubAccountState::session`].
    pub(crate) session: u64,
    /// 받을 때의 [`HubAccountState::dropped`].
    pub(crate) dropped: u64,
    pub(crate) slot: HubResultSlot,
}

/// 칸에서 받은 설정 문서.
#[derive(Clone)]
pub(crate) struct SlotDocument {
    pub(crate) origin: SlotOrigin,
    pub(crate) document: Arc<Document>,
}

/// 설정의 내용은 뺀다.
impl fmt::Debug for SlotDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SlotDocument")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// 사용자가 본 알림과 실패. 본 것은 창을 닫을 때 사라진다. 하나가 새로 생겨도 이미 본 다른 것은 본 채로 남는다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) link_left: bool,
    pub(crate) items_left: bool,
    pub(crate) sign_out: bool,
    pub(crate) forget: bool,
    pub(crate) conflict: bool,
    /// 암호 작업의 팝업에 남은 실패.
    pub(crate) key_told: bool,
    /// 본 결과의 번호.
    pub(crate) results: BTreeSet<u64>,
}

impl Seen {
    #[cfg(test)]
    pub(crate) const ALL: Self = Self {
        link_left: true,
        items_left: true,
        sign_out: true,
        forget: true,
        conflict: true,
        key_told: true,
        results: BTreeSet::new(),
    };

    pub(super) fn add(&mut self, saw: &Self) {
        self.link_left |= saw.link_left;
        self.items_left |= saw.items_left;
        self.sign_out |= saw.sign_out;
        self.forget |= saw.forget;
        self.conflict |= saw.conflict;
        self.key_told |= saw.key_told;
        self.results.extend(&saw.results);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HubAccountState {
    pub(crate) login: LoginState,
    /// 마지막으로 읽은 이름과 로그인 서비스. 저장 칸을 한 번 읽기 전에는 없고, 새로 읽는 동안에는 앞의 것이 남는다.
    pub(crate) profile: Option<AccountProfile>,
    /// 로그인했을 때만 뜻이 있다.
    pub(crate) slots: SlotsState,
    /// 저장 칸을 버린 횟수. 로그인이 바뀔 때마다 다르다.
    pub(crate) session: u64,
    /// 받은 칸을 버린 횟수. 로그인이 바뀌거나, 로그아웃이 저장 칸의 키만 지웠을 때 오른다.
    pub(crate) dropped: u64,
    /// 받는 칸.
    pub(crate) getting: Option<u8>,
    /// 비우는 칸들.
    pub(crate) clearing: Vec<u8>,
    /// 저장하는 칸들.
    pub(crate) saving: Vec<u8>,
    pub(crate) keys: KeysState,
    /// 저장 칸이나 공유 암호를 바꾸다 다른 변경을 만났다. 본 뒤에 새로 읽거나 다시 바꾸거나 창을 닫으면 사라진다. 로그인이 만료되면 보지
    /// 않은 것만 남아 같은 계정으로 다시 로그인했을 때 보인다.
    pub(crate) conflict: Option<HubConflict>,
    /// 로그인이 만료된 뒤 다시 로그인해 목록을 읽기 전이다. 그동안 `conflict`와 저장 칸에서 한 일의 결과는 그리지 않는다.
    pub(crate) returning: bool,
    /// 저장 칸에서 한 일 가운데 알릴 것. 위에 보일 것부터다.
    pub(crate) results: Vec<HubResult>,
    /// 이 컴퓨터의 기록에 있는 기기 이름. 없으면 비어 있다.
    pub(crate) device_name: PrivateText,
    pub(crate) sign_in: SignInState,
    pub(crate) sign_out: SignOutStep,
    pub(crate) forget: ForgetStep,
    /// `login`이 [`LoginState::Reading`]인 동안에는 그리지 않는다. 읽은 결과가 알림을 고치거나 없앤다.
    pub(crate) notices: HubNotices,
    /// 바뀐 기록을 파일에 쓰지 못한 까닭. 다시 쓰면 사라진다. 닫은 뒤에는 한 번 쓰고 나서 또 실패하거나, 사용자가 정한 기기
    /// 이름을 쓰지 못했을 때만 다시 있다.
    /// 로그인도 이 까닭으로 메모리에만 있으면 `login`의 `storage`가 [`Storage::MemoryNoRecord`]다.
    pub(crate) record_unsaved: Option<String>,
    /// 사용자가 정한 기기 이름을 파일에 쓰지 못한 횟수. 늘면 페이지가 그 알림이 있는 맨 위를 보인다.
    pub(crate) names_unsaved: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum LoginState {
    /// 페이지를 아직 열지 않았다. 키 저장소와 기록을 읽지 않았다.
    #[default]
    Unread,
    /// 읽는 중이다. OS가 띄운 잠금 해제 창의 답을 기다릴 수 있다.
    Reading,
    /// 메모리에만 있으면 `storage`에 까닭이 있다.
    SignedIn { storage: Storage },
    /// `key_store`가 있으면 키 저장소를 쓸 수 없다. 그래도 로그인은 된다.
    SignedOut { key_store: Option<KeyError> },
    /// Hub가 로그인이 끝났다고 했다. `unsure`면 마지막으로 바꾼 것이 되었는지 모른다. 다시 로그인할 때까지 남는다.
    Expired { unsure: bool },
    /// 키 저장소가 잠겼거나 거부해 로그인했는지 모른다.
    Locked(KeyError),
    /// 기록 파일을 쓸 수 없다. 손상된 파일을 지우다 옮기지 못한 까닭은 [`ForgetStep::FileKept`]에 있다.
    Unusable(RecordsProblem),
    /// 이 앱에서 Hub에 요청할 준비를 하지 못했다.
    Failed(String),
}

/// 저장 칸의 목록.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum SlotsState {
    #[default]
    Unread,
    Loading,
    Failed(Reason),
    /// 저장 칸의 키를 둔 키 저장소가 잠겼거나 거부했다. 칸이 암호로 잠긴 것과 다르다.
    KeyStore(KeyError),
    Loaded(Listed),
}

/// 한 번 읽은 목록. 같은 읽기에서 온 것만 같다.
#[derive(Clone)]
pub(crate) struct Listed {
    pub(crate) number: u64,
    pub(crate) snapshot: Snapshot,
}

impl Eq for Listed {}

impl PartialEq for Listed {
    fn eq(&self, other: &Self) -> bool {
        self.number == other.number
    }
}

impl fmt::Debug for Listed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Listed")
            .field(&self.number)
            .field(&self.snapshot)
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum SignInState {
    #[default]
    Idle,
    /// 브라우저의 답을 기다린다.
    Waiting {
        address: PrivateUri,
        browser: BrowserStep,
    },
    /// 로그인하지 못했다. 다시 시작하거나 창을 닫으면 사라진다.
    Ended(SignInFailure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrowserStep {
    Opening,
    Opened,
    /// 열지 못했다. 사용자가 주소를 복사해 연다.
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum SignOutStep {
    #[default]
    Idle,
    Working,
    /// 데이터 키를 지우지 못했다. 바뀐 것이 없다.
    KeyKept(KeyError),
    /// 토큰을 지우지 못했다. 로그인은 그대로고 저장 칸은 잠겼다.
    LoginKept(KeyError),
}

impl SignOutStep {
    pub(super) fn drop_failure(&mut self) {
        if *self != Self::Working {
            *self = Self::Idle;
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum ForgetStep {
    #[default]
    Idle,
    Working,
    /// 키 저장소의 항목을 읽지 못했거나 지우지 못해 멈췄다. 파일은 그대로다.
    ItemsKept(KeyError),
    /// 항목은 지웠지만 손상된 파일을 옮기지 못했다. 까닭은 시스템의 문구다. 다시 지우면 파일만 옮긴다.
    ///
    /// 다시 읽어도 기록이 손상돼 있거나 읽지 못해 손상인지 모르는 동안 남는다. 본 뒤에 창을 닫거나 직접 닫으면 사라진다.
    FileKept(String),
}

impl ForgetStep {
    pub(super) fn drop_failure(&mut self) {
        if *self != Self::Working {
            *self = Self::Idle;
        }
    }
}

/// 로그아웃이나 기록 지우기가 남긴 알림. 다시 로그인하거나, 본 뒤에 창을 닫으면 사라진다.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HubNotices {
    /// 방금 끝낸 로그인의 연결이 Hub에 남았을 수 있다.
    pub(crate) link_left: bool,
    /// 앞서 저장한 항목이 키 저장소에 남았을 수 있다.
    pub(crate) items_left: Option<ItemsLeft>,
}

/// 로그아웃한 뒤 키 저장소에 남았을 수 있는 항목. 다시 읽을 때마다 지워 본 뒤의 값으로 바뀐다.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ItemsLeft {
    /// `key_unmarked`면 그 데이터 키를 버린다고 기록 파일에 적지도 못했다.
    pub(crate) items: LeftItems,
    /// 지우지 못한 까닭.
    pub(crate) reason: KeyError,
    /// 로그아웃한 기록이 파일에 있는지. 로그인이 남았는데 끝내 쓰지 못하면 다음 실행이 그 로그인으로 시작할 수 있다. 사용자가
    /// 닫으면 비는 [`HubAccountState::record_unsaved`]와 달리 실제 결과다.
    pub(crate) record: RecordWrite,
}
