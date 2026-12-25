//! 공유 암호를 바꾸는 요청의 답을 잃어, 바뀌었는지 확인할 때까지 두는 팝업의 내용. 로그인이 만료됐으면 여기서 다시 로그인한다.

use std::fmt;

use tasty_type_appearance::theme::Theme;

use super::parts::status_line;
use super::popups::{Footer, FooterLeft, Shell, note};
use super::results::{HubHeldKey, HubReason};
use super::sign_in::{HubSignInEnd, copy_icon, opening, waits};
use crate::settings::settings_share::parts::{Face, Hidden, text};
use crate::{Button, ButtonVariant, ShareCopy, ShareTone, ShareWait};

/// 확인하려면 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubUnsureAsk {
    /// 다시 확인한다. 앞서 확인하지 못한 까닭이 있다.
    Check(HubReason),
    /// 로그인이 만료됐다. 변경을 시작한 계정으로 다시 로그인한다.
    SignIn(HubUnsureSignIn),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubUnsureSignIn {
    /// 마지막 시도가 끝났으면 어떻게 끝났는지.
    Out(Option<HubSignInEnd>),
    Opening,
    Waiting,
    /// 브라우저를 열지 못했다. 그래도 답을 기다린다.
    OpenFailed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HubUnsureView<'a> {
    pub ask: HubUnsureAsk,
    /// 확인하는 중이다. 버튼이 모두 비활성이다.
    pub checking: Option<ShareWait>,
    /// 들고 있는 새 복구 키. 있으면 답이 올 때까지 닫을 수 없다.
    pub held: Option<HubHeldKey>,
    /// 변경을 시작한 계정의 표시 이름.
    pub name: Option<&'a str>,
    /// 그 계정으로 로그인한 서비스. 모르는 서비스면 없다.
    pub service: Option<&'a str>,
}

/// 이름은 뺀다.
impl fmt::Debug for HubUnsureView<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubUnsureView")
            .field("ask", &self.ask)
            .field("checking", &self.checking)
            .field("held", &self.held)
            .field("name", &self.name.map(|_| Hidden))
            .field("service", &self.service)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubUnsurePress {
    Close,
    Again,
    SignIn,
    CancelSignIn,
    OpenBrowserAgain,
    CopyAddress,
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이.
pub fn hub_unsure_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubUnsureView<'_>,
    width: f32,
) -> f32 {
    super::popups::probe(ui, width, |ui| {
        draw(ui, theme, copy, view, false, false);
    })
}

/// `focus`면 단계의 주된 버튼이 포커스를 받는다.
pub fn hub_unsure(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubUnsureView<'_>,
    focus: bool,
) -> Option<HubUnsurePress> {
    draw(ui, theme, copy, view, focus, true)
}

/// `scrolls`가 거짓이면 높이를 재려고 모두 펼친다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubUnsureView<'_>,
    focus: bool,
    scrolls: bool,
) -> Option<HubUnsurePress> {
    let title = copy.get("settings.hub.unsure_title");
    let shell = Shell {
        theme,
        title: &title,
        tone: Some(ShareTone::Warning),
        offset: focus.then_some(0.0),
        scrolls,
    };
    shell.show(
        ui,
        |ui| view.content(ui, theme, copy),
        |ui, measured| view.footer(ui, theme, copy, focus && !measured),
    )
}

impl HubUnsureView<'_> {
    fn words(&self, copy: ShareCopy<'_>) -> String {
        match (self.ask, self.name, self.service) {
            (HubUnsureAsk::Check(reason), ..) => {
                let desc = copy.fill("settings.hub.unsure_desc", &[&reason.words(copy)]);
                // 표본은 어느 언어에서나 두 문장 사이를 띄운다.
                format!("{desc} {}", copy.get("settings.hub.unsure_check"))
            }
            (_, Some(name), Some(service)) => {
                copy.fill("settings.hub.unsure_expired", &[name, service])
            }
            (_, Some(name), None) => copy.fill("settings.hub.unsure_expired_name", &[name]),
            (_, None, _) => copy.get("settings.hub.unsure_expired_same"),
        }
    }

    fn content(&self, ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>) {
        let secondary = theme.text_secondary().to_egui();
        text(ui, theme, &self.words(copy), Face::Body, secondary);
        if let HubUnsureAsk::SignIn(sign_in) = self.ask {
            match sign_in {
                HubUnsureSignIn::Out(end) => {
                    let end = end.filter(|_| self.checking.is_none());
                    if let Some((tone, key)) = end.map(HubSignInEnd::line) {
                        status_line(ui, theme, tone, &copy.get(key));
                    }
                }
                HubUnsureSignIn::Opening => opening(ui, theme, copy),
                HubUnsureSignIn::Waiting => waits(ui, theme, copy),
                HubUnsureSignIn::OpenFailed => {
                    let title = copy.get("settings.hub.open_failed");
                    let body = copy.get("settings.hub.open_failed_desc");
                    note(ui, theme, ShareTone::Warning, &title, body, None);
                    waits(ui, theme, copy);
                }
            }
        }
        if let Some(held) = self.held {
            let words = copy.get(held.key());
            note(ui, theme, ShareTone::Warning, "", words, None);
        }
    }

    /// 버튼을 왼쪽부터. 문구의 키, 모양, 처음 포커스를 받는지다.
    fn buttons(&self) -> Vec<(HubUnsurePress, &'static str, ButtonVariant, bool)> {
        use ButtonVariant::{Ghost, Primary, Secondary};
        use HubUnsurePress as Press;
        let cancel = |first| {
            let key = "settings.share.cancel";
            (Press::CancelSignIn, key, Ghost, first)
        };
        let address = |variant, first| {
            let key = "settings.hub.copy_address";
            (Press::CopyAddress, key, variant, first)
        };
        let open = |first| {
            let key = "settings.hub.open_again";
            (Press::OpenBrowserAgain, key, Secondary, first)
        };
        let main = match self.ask {
            HubUnsureAsk::SignIn(HubUnsureSignIn::Opening) => return vec![cancel(true)],
            HubUnsureAsk::SignIn(HubUnsureSignIn::Waiting) => {
                return vec![cancel(false), address(Ghost, false), open(true)];
            }
            HubUnsureAsk::SignIn(HubUnsureSignIn::OpenFailed) => {
                return vec![cancel(false), open(false), address(Primary, true)];
            }
            HubUnsureAsk::SignIn(HubUnsureSignIn::Out(_)) => {
                let key = "settings.hub.sign_in_again";
                (Press::SignIn, key, Primary, true)
            }
            HubUnsureAsk::Check(_) => (Press::Again, "settings.hub.unsure_again", Primary, true),
        };
        let close = (Press::Close, "settings.hub.unsure_close", Ghost, false);
        let close = self.held.is_none().then_some(close);
        close.into_iter().chain([main]).collect()
    }

    fn footer(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        copy: ShareCopy<'_>,
        focus: bool,
    ) -> Footer<HubUnsurePress> {
        let working = copy.get("settings.hub.checking");
        let shown = self.checking.is_some_and(|wait| wait.shown);
        let left = shown.then_some(FooterLeft::Working(&working));
        let buttons = self.buttons();
        let labels: Vec<_> = buttons.iter().map(|(_, key, ..)| copy.get(key)).collect();
        let buttons = buttons
            .iter()
            .zip(&labels)
            .map(|((press, _, variant, first), label)| {
                let mut button = Button::new(label)
                    .variant(*variant)
                    .enabled(self.checking.is_none())
                    .request_focus(focus && *first && self.checking.is_none());
                if *press == HubUnsurePress::CopyAddress && *variant == ButtonVariant::Primary {
                    button = button
                        .leading_icon(&copy_icon)
                        .leading_icon_size(theme.icon_glyph_size_xs);
                }
                (*press, button)
            })
            .collect();
        super::popups::footer(ui, theme, left, buttons)
    }
}
