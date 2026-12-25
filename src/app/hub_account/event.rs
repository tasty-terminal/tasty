//! 끝난 일을 알리는 토스트. 설정 창이 열려 있으면 그 창이, 아니면 메인 창이 띄운다.

use tasty_ui_widgets::{HubReason, HubResultKind, HubSaveMoved, ShareTone, hub_clear_not_sent};

use super::state::PrivateText;
use crate::adapters::ui::ToastKind;
use crate::i18n::{t, t_fmt};
use crate::settings_ui::settings_share::outcome::{Toast, copy, tone_kind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HubEvent {
    SignedIn,
    DeviceSaved,
    /// 손상된 기록을 지웠다.
    Forgotten,
    /// 로그아웃했지만 연결이 Hub에 남았을 수 있다.
    LinkLeft,
    /// 로그아웃했지만 항목이 키 저장소에 남았을 수 있다.
    ItemsLeft,
    SignOutFailed,
    /// 이 번호의 칸을 비웠다.
    Cleared(u8),
    /// 칸을 비웠는지 확인하지 못했다.
    ClearFailed(HubReason),
    /// 비우기를 보내지 않았다. `unsure`면 앞서 이 칸을 바꾼 일이 되었는지도 모르거나, 지금의 화면이 까닭을 말한다.
    ClearNotSent {
        unsure: bool,
    },
    /// 칸을 비우지 못한 채, 또는 비웠는지 모르는 채 로그인이 만료됐다.
    ClearExpired,
    /// 칸을 비우다 다른 변경을 만났다.
    Conflict,
    /// 세 칸을 모두 비우고 암호를 껐다.
    AllCleared,
    /// 이 번호의 칸에 저장했다.
    Saved(u8),
    /// 저장이 다르게 끝났고 저장 화면이 보이지 않는다.
    SaveTold(SaveTitle, u8),
    /// 칸을 받지 못했다.
    GetFailed,
    /// 받은 칸을 이 컴퓨터에 가져오지 못했다.
    ImportFailed,
    /// 가져왔지만 적용하지 않은 값이 있다.
    NotApplied,
    /// 새 복구 키를 이 파일에 썼다.
    KeySaved(PrivateText),
}

/// 끝난 저장의 제목.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveTitle {
    NotSaved,
    Unsure,
    Keys,
    Emptied,
    Changed,
    TooLarge,
}

impl SaveTitle {
    /// 저장의 끝이 아니면 없다.
    pub(super) fn of(kind: &HubResultKind) -> Option<Self> {
        Some(match kind {
            HubResultKind::NotSaved(_) => Self::NotSaved,
            HubResultKind::SaveUnsure(_) => Self::Unsure,
            HubResultKind::SaveMoved(HubSaveMoved::Keys) => Self::Keys,
            HubResultKind::SaveMoved(HubSaveMoved::Emptied) => Self::Emptied,
            HubResultKind::SaveMoved(HubSaveMoved::Changed) => Self::Changed,
            HubResultKind::TooLarge(_) => Self::TooLarge,
            _ => return None,
        })
    }

    fn toast(self, n: u8) -> Toast {
        let numbered = |key| t_fmt(key, &n.to_string());
        let (title, tone) = match self {
            Self::NotSaved => (numbered("settings.hub.not_saved"), ShareTone::Danger),
            Self::Unsure => (t("settings.hub.save_failed").to_owned(), ShareTone::Danger),
            Self::Keys => (t("settings.hub.op_conflict").to_owned(), ShareTone::Warning),
            Self::Emptied => (numbered("settings.hub.emptied"), ShareTone::Warning),
            Self::Changed => (numbered("settings.hub.conflict"), ShareTone::Warning),
            Self::TooLarge => (t("settings.hub.too_large").to_owned(), ShareTone::Danger),
        };
        let args = [title.as_str(), t("settings.hub.l2")];
        let words = (copy().text)("settings.share.toast_details", None, &args);
        (words, tone_kind(tone))
    }
}

impl HubEvent {
    /// `here`는 Tasty Hub 페이지가 보이는지다. 페이지에 알림으로 남는 일은 그때 토스트로 되풀이하지 않는다.
    pub(crate) fn toast(&self, here: bool) -> Option<Toast> {
        let done = |key| Some((t(key).to_owned(), ToastKind::Success));
        let (title, tone) = match self {
            Self::SignedIn => return done("settings.hub.signed_in"),
            Self::DeviceSaved => return done("settings.hub.device_saved"),
            Self::Forgotten => return done("settings.hub.forget_done"),
            Self::AllCleared => return done("settings.hub.reset_done"),
            Self::Cleared(n) => {
                let words = t_fmt("settings.hub.cleared", &n.to_string());
                return Some((words, ToastKind::Success));
            }
            Self::Saved(n) => {
                let words = t_fmt("settings.hub.saved", &n.to_string());
                return Some((words, ToastKind::Success));
            }
            Self::KeySaved(path) => {
                let words = t_fmt("settings.hub.key_saved", path);
                return Some((words, ToastKind::Success));
            }
            // 저장 화면이 보이면 만들지 않는다.
            Self::SaveTold(title, n) => return Some(title.toast(*n)),
            // 이 문장이 스스로 무엇이 안 됐는지 말한다.
            Self::ClearFailed(_) | Self::ClearExpired => {
                let reason = match self {
                    Self::ClearFailed(reason) => reason.words(copy()),
                    _ => t("settings.hub.expired_unsure").to_owned(),
                };
                let words = t_fmt("settings.hub.clear_failed", &reason);
                return (!here).then_some((words, tone_kind(ShareTone::Danger)));
            }
            Self::ClearNotSent { unsure } => {
                let words = hub_clear_not_sent(copy(), *unsure);
                return (!here).then_some((words, tone_kind(ShareTone::Danger)));
            }
            Self::Conflict => ("settings.hub.op_conflict", ShareTone::Warning),
            Self::GetFailed => ("settings.hub.get_failed", ShareTone::Danger),
            Self::ImportFailed => ("settings.share.import_failed", ShareTone::Danger),
            Self::NotApplied => ("settings.share.not_applied", ShareTone::Warning),
            Self::LinkLeft => ("settings.hub.sign_out_left_title", ShareTone::Warning),
            Self::ItemsLeft => ("settings.hub.sign_out_items_title", ShareTone::Warning),
            Self::SignOutFailed => ("settings.hub.sign_out_failed", ShareTone::Danger),
        };
        (!here).then(|| {
            let args = [t(title), t("settings.hub.l2")];
            let words = (copy().text)("settings.share.toast_details", None, &args);
            (words, tone_kind(tone))
        })
    }
}
