//! 로그인하지 않은 페이지의 로그인 자리. 어디까지 왔는지를 버튼이 있던 자리에 보인다.

use egui::vec2;
use tasty_type_appearance::theme::Theme;

use super::parts::{block, measured, status_line};
use super::{HubAction, HubFocus, HubNotice, Page};
use crate::settings::settings_share::parts::{Face, working_in};
use crate::{Button, ButtonVariant, ControlSize, ShareCopy, ShareTone};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSignIn {
    /// 마지막 시도가 끝났으면 어떻게 끝났는지.
    Out(Option<HubSignInEnd>),
    /// 브라우저를 여는 중이다.
    Opening,
    Waiting,
    /// 브라우저를 열지 못했다. 그래도 답을 기다린다.
    OpenFailed,
    /// 로그인이 만료됐다. `unsure`면 마지막 변경이 되었는지 모른다.
    Expired {
        unsure: bool,
    },
}

/// 로그인하지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSignInEnd {
    Canceled,
    Denied,
    TimedOut,
    Failed,
    /// 브라우저의 답을 받을 준비를 하지 못해 브라우저를 열지 않았다.
    Port,
    /// 확인하지 못한 변경을 시작한 계정이 아니라 받지 않았다.
    OtherAccount,
}

impl HubSignInEnd {
    pub(super) fn line(self) -> (ShareTone, &'static str) {
        match self {
            Self::Canceled => (ShareTone::Info, "settings.hub.canceled"),
            Self::Denied => (ShareTone::Warning, "settings.hub.denied"),
            Self::TimedOut => (ShareTone::Warning, "settings.hub.timeout"),
            Self::Failed => (ShareTone::Danger, "settings.hub.sign_failed"),
            Self::Port => (ShareTone::Danger, "settings.hub.port_failed"),
            Self::OtherAccount => (ShareTone::Warning, "settings.hub.unsure_other"),
        }
    }
}

/// 브라우저를 여는 중이라는 말.
pub(super) fn opening(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>) {
    let word = copy.get("settings.hub.opening");
    working_in(ui, theme, &word, ControlSize::Md.height(theme));
}

/// 브라우저의 답을 기다린다는 말.
pub(super) fn waits(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>) {
    block(ui, theme.spacing_xs, |ui| {
        let word = copy.get("settings.hub.waiting");
        let height = Face::Caption
            .line(theme)
            .max(theme.icon_glyph_size_sm.value());
        working_in(ui, theme, &word, height);
        let words = copy.get("settings.hub.waiting_desc");
        let muted = theme.text_muted().to_egui();
        measured(ui, theme, &words, Face::Caption, muted, theme.measure_md);
    });
}

pub(super) fn copy_icon(ui: &mut egui::Ui, rect: egui::Rect, ink: egui::Color32) {
    tasty_icons::COPY
        .image(rect.height(), ink)
        .paint_at(ui, rect);
}

impl Page<'_, '_> {
    pub(super) fn sign_in(&mut self, ui: &mut egui::Ui, sign_in: HubSignIn) {
        let theme = self.theme;
        match sign_in {
            HubSignIn::Out(end) => block(ui, theme.spacing_md, |ui| {
                if let Some((tone, key)) = end.map(HubSignInEnd::line) {
                    status_line(ui, theme, tone, &self.copy.get(key));
                }
                self.start(ui);
            }),
            HubSignIn::Opening => opening(ui, theme, self.copy),
            HubSignIn::Waiting => self.waiting(ui, false),
            HubSignIn::OpenFailed => self.waiting(ui, true),
            HubSignIn::Expired { unsure } => self.expired(ui, unsure),
        }
    }

    /// 로그인 버튼과 그 옆의 설명. 설명이 `measure-sm`보다 좁아지면 아래로 내려간다.
    fn start(&mut self, ui: &mut egui::Ui) {
        let (theme, copy) = (self.theme, self.copy);
        let label = copy.get("settings.hub.sign_in");
        let button = Button::new(&label)
            .variant(ButtonVariant::Primary)
            .request_focus(self.focused(HubFocus::SignIn));
        let words = copy.get("settings.hub.sign_in_desc");
        let muted = theme.text_muted().to_egui();
        let gap = theme.spacing_md.value();
        let rest = ui.available_width() - button.desired_width(ui, theme).value() - gap;
        let pressed = if rest < theme.measure_sm.value() {
            let pressed = button.show(ui, theme).clicked();
            measured(ui, theme, &words, Face::Caption, muted, theme.measure_xl);
            pressed
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let pressed = button.show(ui, theme).clicked();
                super::text(ui, theme, &words, Face::Caption, muted);
                pressed
            })
            .inner
        };
        if pressed {
            self.press(HubAction::SignIn);
        }
    }

    fn waiting(&mut self, ui: &mut egui::Ui, open_failed: bool) {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_md, |ui| {
            if open_failed {
                let notice = HubNotice {
                    title: "settings.hub.open_failed",
                    body: &copy.get("settings.hub.open_failed_desc"),
                    ..HubNotice::WARNING
                };
                self.notice(ui, notice);
            }
            waits(ui, theme, copy);
            let copy_address = (
                "settings.hub.copy_address",
                HubAction::CopyAddress,
                open_failed,
            );
            let again = (
                "settings.hub.open_again",
                HubAction::OpenBrowserAgain,
                false,
            );
            let cancel = ("settings.share.cancel", HubAction::CancelSignIn, false);
            let buttons = if open_failed {
                [copy_address, again, cancel]
            } else {
                [again, copy_address, cancel]
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing =
                    vec2(theme.spacing_sm.value(), theme.spacing_sm.value());
                for (key, action, primary) in buttons {
                    let label = copy.get(key);
                    let variant = match action {
                        _ if primary => ButtonVariant::Primary,
                        HubAction::OpenBrowserAgain => ButtonVariant::Secondary,
                        _ => ButtonVariant::Ghost,
                    };
                    let mut button = Button::new(&label).variant(variant);
                    if primary {
                        button = button
                            .leading_icon(&copy_icon)
                            .leading_icon_size(theme.icon_glyph_size_xs);
                    }
                    if button.show(ui, theme).clicked() {
                        self.press(action);
                    }
                }
            });
        });
    }

    fn expired(&mut self, ui: &mut egui::Ui, unsure: bool) {
        let (theme, copy) = (self.theme, self.copy);
        let body = if unsure {
            "settings.hub.expired_unsure"
        } else {
            "settings.hub.expired_desc"
        };
        block(ui, theme.spacing_sm, |ui| {
            let notice = HubNotice {
                title: "settings.hub.expired",
                body: &copy.get(body),
                ..HubNotice::WARNING
            };
            self.notice(ui, notice);
            let label = copy.get("settings.hub.sign_in_again");
            let pressed = Button::new(&label)
                .variant(ButtonVariant::Primary)
                .request_focus(self.focused(HubFocus::SignIn))
                .show(ui, theme)
                .clicked();
            if pressed {
                self.press(HubAction::SignIn);
            }
        });
    }
}
