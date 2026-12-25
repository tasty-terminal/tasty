//! 설정 창이 보는 상태와 창이 누른 것. 세션과 토큰은 넣지 않는다.
//!
//! 계정의 표시 이름(`AccountProfile`)은 `Debug`에 그대로 나온다. 여기에 옮길 때는 `Debug`에서 가리는 타입에 담는다.

use tasty_hub_account::{KeyError, LeftItems, Pages, RecordsProblem, SignInFailure, Storage};

use crate::app::files::os_open::PrivateUri;

/// 창이 이 프레임에 누른 것.
#[derive(Debug, Default)]
pub(crate) struct HubAsks {
    /// 이 창에서 Tasty Hub 페이지를 처음 열었거나 "다시 시도"를 눌렀다.
    pub(crate) open: bool,
    /// 로그인을 시작한다. 브라우저에 보일 문서를 함께 준다.
    pub(crate) sign_in: Option<Pages>,
    pub(crate) cancel_sign_in: bool,
    pub(crate) sign_out: bool,
    /// 손상된 기록을 지운다. 사용자의 확인을 받은 뒤다.
    pub(crate) forget_records: bool,
    /// 페이지나 팝업이 지금의 알림과 실패를 모두 그렸다.
    pub(crate) saw_notices: bool,
    pub(crate) close_link_notice: bool,
    pub(crate) close_items_notice: bool,
    pub(crate) close_record_notice: bool,
    pub(crate) close_sign_out_failure: bool,
    pub(crate) close_forget_failure: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HubAccountState {
    pub(crate) login: LoginState,
    pub(crate) sign_in: SignInState,
    pub(crate) sign_out: SignOutStep,
    pub(crate) forget: ForgetStep,
    /// `login`이 [`LoginState::Reading`]인 동안에는 그리지 않는다. 읽은 결과가 알림을 고치거나 없앤다.
    pub(crate) notices: HubNotices,
    /// 바뀐 기록을 파일에 쓰지 못한 까닭. 다시 쓰면 사라진다. 닫은 뒤에는 한 번 쓰고 나서 또 실패할 때만 다시 있다.
    /// 로그인도 이 까닭으로 메모리에만 있으면 `login`의 `storage`가 [`Storage::MemoryNoRecord`]다.
    pub(crate) record_unsaved: Option<String>,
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
    /// 키 저장소가 잠겼거나 거부해 로그인했는지 모른다.
    Locked(KeyError),
    /// 기록 파일을 쓸 수 없다. `file_kept`는 지우다 파일을 옮기지 못한 까닭이다.
    Unusable {
        problem: RecordsProblem,
        file_kept: Option<String>,
    },
    /// 이 앱에서 Hub에 요청할 준비를 하지 못했다.
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum SignInState {
    #[default]
    Idle,
    /// 브라우저의 답을 기다린다.
    Waiting {
        address: PrivateUri,
        /// 브라우저를 열지 못했다. 사용자가 주소를 복사해 연다.
        browser_failed: bool,
    },
    /// 로그인하지 못했다. 다시 시작하거나 창을 닫으면 사라진다.
    Ended(SignInFailure),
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
    /// 앞서 저장한 항목이 키 저장소에 남았을 수 있다. 둘째 값은 지우지 못한 까닭이다. `key_unmarked`면 그 데이터 키를
    /// 버린다고 적지도 못했다.
    pub(crate) items_left: Option<(LeftItems, KeyError)>,
}
