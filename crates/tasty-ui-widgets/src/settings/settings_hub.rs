//! 설정 › 일반 › Tasty Hub의 화면. 본체 설정 창과 갤러리가 같은 함수를 부른다.
//!
//! 로그인, 저장 칸, 기록 파일은 호출자가 맡는다. 여기서는 받은 상태를 그리고 누른 것을 돌려준다. 문구는
//! [`ShareCopy`]로 찾는다.

mod device;
mod parts;
mod passphrase;
mod popups;
mod recover;
mod recovery_key;
mod results;
mod save;
mod sign_in;
mod slots;
mod start_over;
mod unsure;

#[cfg(test)]
mod tests;

use std::fmt;

use tasty_type_appearance::theme::Theme;

use super::settings_share::parts::{
    Face, Hidden, Notice, column, note_press, one_line, take_keyboard, text,
};
use crate::{
    Button, ButtonVariant, CenterState, ControlSize, ShareCopy, SharePage, ShareTone, ShareWait,
    hover_tooltip_above_end,
};
use parts::{beside, block, head, status_line};

pub use device::{HubDeviceCheck, HubDeviceView};
pub use passphrase::{
    HubPassphraseForm, HubPassphraseKind, HubPassphraseStep, HubPassphraseView, hub_passphrase,
    hub_passphrase_height,
};
pub use popups::{
    HubForget, HubLoss, HubPopup, HubPopupPress, HubPopupStep, hub_page_left, hub_popup,
    hub_popup_closed_by_key, hub_popup_height, hub_popup_scrolled,
};
pub use recover::{HubRecoverForm, HubRecoverStep, hub_recover, hub_recover_height};
pub use recovery_key::{
    HubKeyForm, HubKeyPress, HubKeyView, hub_recovery_key, hub_recovery_key_height,
};
pub use results::{
    HubConflict, HubHeldKey, HubMoved, HubNotSaved, HubReason, HubResult, HubResultKind,
    HubResultSlot, HubSaveMoved, hub_clear_not_sent,
};
pub use save::{
    HubSaveForm, HubSaveMode, HubSaveNotice, HubSavePress, HubSaveStep, HubSaveView, HubSlotDiff,
    hub_save,
};
pub use sign_in::{HubSignIn, HubSignInEnd};
pub use slots::{HubSharing, HubSlot, HubSlotList, HubSlotSaved, HubSlotState, HubSlots};
pub use start_over::{
    HubStartOverForm, HubStartOverStep, HubStartOverView, hub_start_over, hub_start_over_height,
};
pub use unsure::{
    HubUnsureAsk, HubUnsurePress, HubUnsureSignIn, HubUnsureView, hub_unsure, hub_unsure_height,
};

/// 페이지에서 누른 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubAction {
    CloseLinkLeft,
    CloseItemsLeft,
    CloseRecordUnsaved,
    CloseSignOutFailed,
    /// 이 번호의 결과를 닫는다.
    CloseResult(u64),
    /// 저장된 로그인이나 기록을 다시 읽는다.
    ReadAgain,
    DeleteRecord,
    SignIn,
    CancelSignIn,
    OpenBrowserAgain,
    CopyAddress,
    SignOut,
    /// 실패한 로그아웃을 다시 한다.
    SignOutAgain,
    Refresh,
    /// 되돌아간 자료를 그대로 쓰려고 이 컴퓨터의 기록을 지운다. 칸의 행에서 눌렀으면 그 번호가 있다.
    Forget(Option<u8>),
    /// 키 정보를 읽을 수 없는 계정의 칸을 모두 비운다.
    StartOver,
    /// 이 번호의 칸을 비운다.
    Clear(u8),
    /// 이 번호의 칸에 저장하는 화면을 연다.
    Save(u8),
    /// 이 번호의 칸을 받는다.
    Get(u8),
    /// 이 작업의 팝업을 연다. 누른 버튼을 함께 준다.
    Passphrase(HubPassphraseKind, HubFocus),
    /// 잃은 복구 키의 알림을 닫는다.
    CloseKeyGone,
    /// 적은 기기 이름을 쓴다.
    SetDevice,
}

/// 제목이 잘리지 않고 그려진 알림.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubNoticeId {
    LinkLeft,
    ItemsLeft,
    SignOutFailed,
    /// 기록을 쓸 수 없다는 알림. 파일을 옮기지 못한 까닭이 여기 붙는다.
    Record,
    /// 저장 칸을 바꾸다 다른 변경을 만났다는 알림.
    Conflict,
    Result(u64),
}

/// 이번에 그린 페이지.
#[derive(Debug, Default)]
pub struct HubPageDrawn {
    pub action: Option<HubAction>,
    pub shown: Vec<HubNoticeId>,
    /// 지금 내용의 첫 줄이 잘리지 않고 그려진 칸의 번호. 이전 상태인 칸, 비우거나 저장하는 칸, 잠긴 칸은 넣지 않는다.
    pub rows: Vec<u8>,
}

/// 로그아웃한 뒤 키 저장소에 남았을 수 있는 것과, 다음 실행이 그것을 쓸 수 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubItems {
    Login,
    LoginUnsaved,
    BothUnsaved,
    Key,
    KeyUnsaved,
}

impl HubItems {
    fn key(self) -> &'static str {
        match self {
            Self::Login => "settings.hub.sign_out_items_body",
            Self::LoginUnsaved => "settings.hub.sign_out_items_body_unsaved",
            Self::BothUnsaved => "settings.hub.sign_out_items_body_both_unsaved",
            Self::Key => "settings.hub.sign_out_items_body_key",
            Self::KeyUnsaved => "settings.hub.sign_out_items_body_key_unsaved",
        }
    }
}

/// 이 컴퓨터의 기록을 쓸 수 없는 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubRecordProblem {
    Unreadable,
    Newer,
    Damaged,
}

/// 쓰지 못한 기록.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubRecordUnsaved<'a> {
    pub words: &'a str,
    /// 그 때문에 로그인도 Tasty를 끌 때까지만 남는다.
    pub sign_in: bool,
}

/// 로그인한 계정.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct HubAccountView<'a> {
    pub name: Option<&'a str>,
    /// 로그인한 서비스의 이름. 모르는 서비스면 없다.
    pub service: Option<&'a str>,
    /// 키 저장소에 두지 못해 로그인이 Tasty를 끌 때까지만 남는다.
    pub memory_only: bool,
    /// 저장 칸을 연 키를 이 컴퓨터에 두지 못해 Tasty를 끌 때까지만 남는다. 로그인과 따로다. 암호가 켜져 있을 때만 그린다.
    pub key_memory_only: bool,
}

/// 이름은 뺀다.
impl fmt::Debug for HubAccountView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubAccountView")
            .field("name", &self.name.map(|_| Hidden))
            .field("service", &self.service)
            .field("memory_only", &self.memory_only)
            .field("key_memory_only", &self.key_memory_only)
            .finish()
    }
}

/// 페이지의 본문.
#[derive(Debug, Clone, Copy)]
pub enum HubBody<'a> {
    /// 기록을 쓸 수 없어 다른 것을 보일 수 없다. `words`는 시스템이 준 문구다.
    Record {
        problem: HubRecordProblem,
        words: Option<&'a str>,
    },
    /// 저장된 로그인을 읽고 있다.
    ReadingStore(ShareWait),
    /// 키 저장소가 잠겼거나 거부했다.
    StoreFailed(&'a str),
    /// 키 저장소나 기록 파일이 아닌 까닭으로 로그인했는지 읽지 못했다. 시스템이 준 문구다.
    LoginUnread(&'a str),
    SignedOut(HubSignIn),
    SignedIn {
        account: HubAccountView<'a>,
        /// 새 복구 키를 보이지 못한 채 잃었다. 목록이 보일 때만 그린다.
        key_gone: bool,
        /// 저장 칸을 바꾸다 다른 변경을 만났다.
        conflict: Option<HubConflict>,
        slots: HubSlots<'a>,
    },
}

/// 화면이 바뀐 뒤 포커스를 받을 버튼. 키보드로 눌렀을 때만 준다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubFocus {
    SignIn,
    SignOut,
    Refresh,
    /// 읽지 못한 목록이나 키 저장소의 "다시 시도".
    Again,
    /// 손상된 기록의 알림에 있는 기록 지우기.
    DeleteRecord,
    /// 저장 칸 자리의 알림이나 그 번호의 행에 있는 기록 지우기.
    Forget(Option<u8>),
    /// 키 정보를 읽을 수 없다는 알림에 있는 모두 비우기.
    StartOver,
    Clear(u8),
    Save(u8),
    Get(u8),
    /// 그 번호의 행에서 켜진 첫 버튼.
    Row(u8),
    /// 이 작업의 팝업을 여는, 암호 영역의 버튼.
    Passphrase(HubPassphraseKind),
    /// 그 번호의 잠긴 행에 있는 암호 입력.
    Unlock(u8),
    /// 잃은 복구 키의 알림에 있는 새 복구 키 만들기.
    KeyGone,
}

impl HubFocus {
    /// `wanted` 가운데 `body`에서 처음으로 누를 수 있는 버튼. 하나도 없으면 새로 고침이, 로그아웃된 페이지에서는 로그인이 받는다.
    fn first(wanted: &[Self], body: HubBody<'_>) -> Option<Self> {
        let asked = *wanted.first()?;
        Some(match body {
            HubBody::SignedOut(_) => Self::SignIn,
            HubBody::StoreFailed(_) | HubBody::LoginUnread(_) => Self::Again,
            HubBody::SignedIn {
                slots, key_gone, ..
            } => wanted
                .iter()
                .find_map(|focus| match focus {
                    Self::SignOut => Some(Self::SignOut),
                    Self::KeyGone if !key_gone => None,
                    focus => slots.button(*focus),
                })
                .unwrap_or(Self::Refresh),
            HubBody::Record { .. } | HubBody::ReadingStore(_) => asked,
        })
    }
}

pub struct HubPageView<'a> {
    pub body: HubBody<'a>,
    /// 로그아웃했지만 Hub와의 연결이 남았을 수 있다.
    pub link_left: bool,
    /// 남았을 수 있는 항목과 시스템이 준 문구.
    pub items_left: Option<(HubItems, &'a str)>,
    pub record_unsaved: Option<HubRecordUnsaved<'a>>,
    /// 창이 닫힌 사이 실패한 로그아웃의 까닭.
    pub sign_out_failed: Option<&'a str>,
    /// 보일 순서대로.
    pub results: &'a [HubResult],
    pub device: HubDeviceView<'a>,
    /// 포커스를 받을 버튼. 앞의 것이 없거나 꺼져 있으면 다음 것이 받는다.
    pub focus: &'a [HubFocus],
    /// 맨 위로 스크롤한다.
    pub to_top: bool,
}

/// 한 번 그리는 동안 모으는 것.
struct Page<'a, 'c> {
    theme: &'a Theme,
    copy: ShareCopy<'c>,
    focus: Option<HubFocus>,
    drawn: HubPageDrawn,
}

/// 페이지를 그리고 누른 것과 제목이 보인 알림을 돌려준다. `device`는 기기 이름 칸에 적은 글이다.
pub fn hub_page(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: &HubPageView<'_>,
    device: &mut String,
) -> HubPageDrawn {
    let mut page = Page {
        theme,
        copy,
        focus: HubFocus::first(view.focus, view.body).filter(|_| take_keyboard(ui, SharePage::Hub)),
        drawn: HubPageDrawn::default(),
    };
    let mut area = egui::ScrollArea::vertical()
        .id_salt("settings_hub_page")
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL);
    if view.to_top {
        area = area.vertical_scroll_offset(0.0);
    }
    area.show(ui, |ui| {
        column(ui, theme, theme.spacing_lg, |ui| {
            page.show(ui, view, device);
        });
    });
    page.drawn
}

impl Page<'_, '_> {
    fn show(&mut self, ui: &mut egui::Ui, view: &HubPageView<'_>, device: &mut String) {
        match view.body {
            HubBody::Record { problem, words } => {
                self.link_left(ui, view);
                self.record(ui, problem, words);
            }
            HubBody::ReadingStore(wait) => {
                if wait.shown {
                    let title = self.copy.get("settings.hub.store_reading");
                    CenterState::loading(&title).show(ui, self.theme, None);
                }
            }
            HubBody::StoreFailed(words) => {
                let notice = HubNotice {
                    title: "settings.hub.store_title",
                    body: &self.copy.get("settings.hub.store_body"),
                    detail: Some(words),
                    buttons: &[("settings.share.try_again", HubAction::ReadAgain)],
                    focus: self
                        .focused(HubFocus::Again)
                        .then_some(HubAction::ReadAgain),
                    ..HubNotice::DANGER
                };
                self.notice(ui, notice);
            }
            HubBody::LoginUnread(words) => {
                let notice = HubNotice {
                    title: "settings.hub.login_unread_title",
                    body: &self.copy.get("settings.hub.login_unread_body"),
                    detail: Some(words),
                    buttons: &[("settings.share.try_again", HubAction::ReadAgain)],
                    focus: self
                        .focused(HubFocus::Again)
                        .then_some(HubAction::ReadAgain),
                    ..HubNotice::DANGER
                };
                self.notice(ui, notice);
            }
            HubBody::SignedOut(sign_in) => {
                self.link_left(ui, view);
                self.items_left(ui, view);
                self.record_unsaved(ui, view);
                self.results(ui, view.results, None);
                self.intro(ui);
                self.sign_in(ui, sign_in);
                if !view.device.saved.is_empty() {
                    self.device(ui, view.device, device);
                }
            }
            HubBody::SignedIn {
                account,
                key_gone,
                conflict,
                slots,
            } => {
                self.sign_out_failed(ui, view);
                self.record_unsaved(ui, view);
                self.account(ui, account);
                self.slots(ui, slots, key_gone, conflict, view.results);
                if let HubSlots::List(list) = slots {
                    self.password(ui, list, account.key_memory_only);
                }
                self.device(ui, view.device, device);
            }
        }
    }

    fn press(&mut self, action: HubAction) {
        self.drawn.action = Some(action);
    }

    fn focused(&self, focus: HubFocus) -> bool {
        self.focus == Some(focus)
    }

    fn link_left(&mut self, ui: &mut egui::Ui, view: &HubPageView<'_>) {
        if !view.link_left {
            return;
        }
        let notice = HubNotice {
            id: Some(HubNoticeId::LinkLeft),
            title: "settings.hub.sign_out_left_title",
            body: &self.copy.get("settings.hub.sign_out_left_body"),
            buttons: &[("settings.hub.unsure_close", HubAction::CloseLinkLeft)],
            ..HubNotice::WARNING
        };
        self.notice(ui, notice);
    }

    fn items_left(&mut self, ui: &mut egui::Ui, view: &HubPageView<'_>) {
        let Some((items, words)) = view.items_left else {
            return;
        };
        let notice = HubNotice {
            id: Some(HubNoticeId::ItemsLeft),
            title: "settings.hub.sign_out_items_title",
            body: &self.copy.get(items.key()),
            detail: Some(words),
            buttons: &[("settings.hub.unsure_close", HubAction::CloseItemsLeft)],
            ..HubNotice::WARNING
        };
        self.notice(ui, notice);
    }

    fn record_unsaved(&mut self, ui: &mut egui::Ui, view: &HubPageView<'_>) {
        let Some(HubRecordUnsaved { words, sign_in }) = view.record_unsaved else {
            return;
        };
        let body = if sign_in {
            "settings.hub.record_unsaved_sign_in"
        } else {
            "settings.hub.record_unsaved_body"
        };
        let notice = HubNotice {
            title: "settings.hub.record_unsaved_title",
            body: &self.copy.get(body),
            detail: Some(words),
            buttons: &[("settings.hub.unsure_close", HubAction::CloseRecordUnsaved)],
            ..HubNotice::WARNING
        };
        self.notice(ui, notice);
    }

    fn sign_out_failed(&mut self, ui: &mut egui::Ui, view: &HubPageView<'_>) {
        let Some(words) = view.sign_out_failed else {
            return;
        };
        let notice = HubNotice {
            id: Some(HubNoticeId::SignOutFailed),
            title: "settings.hub.sign_out_failed",
            body: &self.copy.get("settings.hub.sign_out_failed_body"),
            detail: Some(words),
            buttons: &[
                ("settings.share.try_again", HubAction::SignOutAgain),
                ("settings.hub.unsure_close", HubAction::CloseSignOutFailed),
            ],
            ..HubNotice::DANGER
        };
        self.notice(ui, notice);
    }

    fn record(&mut self, ui: &mut egui::Ui, problem: HubRecordProblem, words: Option<&str>) {
        let again = ("settings.share.try_again", HubAction::ReadAgain);
        let delete = ("settings.hub.forget", HubAction::DeleteRecord);
        let (base, body) = match problem {
            HubRecordProblem::Unreadable => (HubNotice::DANGER, "settings.hub.record_body"),
            HubRecordProblem::Newer => (HubNotice::WARNING, "settings.hub.record_newer_body"),
            HubRecordProblem::Damaged => (HubNotice::DANGER, "settings.hub.record_bad_body"),
        };
        let buttons: &[_] = match problem {
            HubRecordProblem::Damaged => &[again, delete],
            _ => &[again],
        };
        let notice = HubNotice {
            id: Some(HubNoticeId::Record),
            title: "settings.hub.record_title",
            body: &self.copy.get(body),
            detail: words,
            buttons,
            focus: (self.focused(HubFocus::DeleteRecord)).then_some(HubAction::DeleteRecord),
            ..base
        };
        self.notice(ui, notice);
    }

    fn intro(&mut self, ui: &mut egui::Ui) {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_sm, |ui| {
            let (primary, secondary) = (theme.text_primary(), theme.text_secondary());
            let intro = copy.get("settings.hub.intro");
            text(ui, theme, &intro, Face::Body, primary.to_egui());
            let no_sync = copy.get("settings.hub.no_sync");
            text(ui, theme, &no_sync, Face::Caption, secondary.to_egui());
        });
    }

    fn account(&mut self, ui: &mut egui::Ui, account: HubAccountView<'_>) {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_sm, |ui| {
            head(ui, theme, &copy.get("settings.hub.account"), None);
            let label = copy.get("settings.hub.sign_out");
            let button = Button::new(&label)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .request_focus(self.focused(HubFocus::SignOut));
            let service = account
                .service
                .map(|service| copy.fill("settings.hub.signed_in_with", &[service]));
            let gap = theme.label_detail_gap;
            let line = service
                .as_ref()
                .map_or(0.0, |_| gap.value() + Face::Caption.line(theme));
            let height = Face::Body.line(theme) + line;
            let width = button.desired_width(ui, theme).value();
            let left = |ui: &mut egui::Ui| {
                ui.spacing_mut().item_spacing.y = gap.value();
                let primary = theme.text_primary().to_egui();
                match account.name {
                    Some(name) => {
                        let line = one_line(ui, theme, name, Face::Body, primary);
                        hover_tooltip_above_end(ui, theme, &line, name);
                    }
                    None => {
                        let name = copy.get("settings.hub.account_unnamed");
                        one_line(ui, theme, &name, Face::Body, primary);
                    }
                }
                if let Some(service) = &service {
                    let muted = theme.text_muted().to_egui();
                    one_line(ui, theme, service, Face::Caption, muted);
                }
            };
            let pressed = beside(ui, theme, height, width, left, |ui| {
                let drawn = button.show(ui, theme);
                note_press(ui, SharePage::Hub, &drawn);
                drawn.clicked()
            });
            if pressed {
                self.press(HubAction::SignOut);
            }
            if account.memory_only {
                let words = copy.get("settings.hub.keystore");
                status_line(ui, theme, ShareTone::Info, &words);
            }
        });
    }

    /// 읽지 못한 목록의 자리에 두는 안내.
    fn not_loaded(&mut self, ui: &mut egui::Ui, reason: HubReason) {
        let title = self.copy.get("settings.hub.load_failed");
        let label = self.copy.get("settings.share.try_again");
        let reason = reason.words(self.copy);
        let drawn = CenterState::error(&title)
            .sub_line(Some(&reason))
            .action(&label, None)
            .action_focus(self.focused(HubFocus::Again))
            .show(ui, self.theme, None);
        if drawn.action_clicked {
            self.press(HubAction::Refresh);
        }
    }

    fn notice(&mut self, ui: &mut egui::Ui, notice: HubNotice<'_>) {
        let title = match notice.title {
            "" => String::new(),
            key => self.copy.get(key),
        };
        self.titled(ui, notice, &title);
    }

    /// 제목을 이미 채운 알림. `notice.title`은 쓰지 않는다.
    fn titled(&mut self, ui: &mut egui::Ui, notice: HubNotice<'_>, title: &str) {
        let labels: Vec<String> = notice
            .buttons
            .iter()
            .map(|(key, _)| self.copy.get(key))
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let body: Vec<String> = notice
            .slot
            .into_iter()
            .chain([notice.body])
            .chain(notice.more)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        let salt = (notice.title, notice.id.map(|id| format!("{id:?}")));
        let drawn = ui
            .push_id(salt, |ui| {
                Notice {
                    page: SharePage::Hub,
                    tone: notice.tone,
                    title,
                    path: None,
                    body: &body,
                    detail: notice.detail,
                    buttons: &labels,
                    focus: notice
                        .buttons
                        .iter()
                        .position(|(_, action)| Some(action) == notice.focus.as_ref()),
                    refused: None,
                    reveal: false,
                }
                .show(ui, self.theme)
            })
            .inner;
        if let Some(id) = notice.id.filter(|_| drawn.title_shown) {
            self.drawn.shown.push(id);
        }
        if let Some((_, action)) = drawn.pressed.and_then(|at| notice.buttons.get(at)) {
            self.press(action.clone());
        }
    }
}

/// 페이지의 알림 하나. 제목과 버튼은 문구의 키다.
struct HubNotice<'a> {
    id: Option<HubNoticeId>,
    tone: ShareTone,
    title: &'static str,
    /// 본문 위의 칸 줄.
    slot: Option<&'a str>,
    body: &'a str,
    /// 본문 다음 줄.
    more: Option<&'a str>,
    /// 시스템이 준 문구.
    detail: Option<&'a str>,
    buttons: &'a [(&'static str, HubAction)],
    /// 포커스를 받을 버튼이 하는 일.
    focus: Option<HubAction>,
}

impl HubNotice<'static> {
    const DANGER: Self = Self {
        id: None,
        tone: ShareTone::Danger,
        title: "",
        slot: None,
        body: "",
        more: None,
        detail: None,
        buttons: &[],
        focus: None,
    };
    const INFO: Self = Self {
        tone: ShareTone::Info,
        ..Self::DANGER
    };
    const WARNING: Self = Self {
        tone: ShareTone::Warning,
        ..Self::DANGER
    };
}
