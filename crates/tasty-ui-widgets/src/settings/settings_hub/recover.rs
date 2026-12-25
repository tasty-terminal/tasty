//! 암호를 잊었을 때 복구 키를 넣는 팝업의 내용. 맞으면 새 암호를 정하는
//! [`HubPassphraseKind::Recover`](super::HubPassphraseKind::Recover)로 이어진다.

use tasty_type_appearance::theme::Theme;

use super::parts::{block, status_line};
use super::passphrase::entered;
use super::popups::{Footer, FooterLeft, HubPopupPress, Shell};
use crate::settings::settings_share::parts::{Face, remember_keyboard, text};
use crate::{
    Button, ButtonVariant, SecretField, SecretInput, ShareCopy, SharePage, ShareTone, ShareWait,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubRecoverStep {
    Ask,
    /// 칸과 버튼이 모두 비활성이다.
    Working(ShareWait),
    /// 복구 키의 형식이 아니다. 키를 다시 적으면 말이 사라진다.
    Typo,
    /// 형식은 맞지만 열리지 않는다. 키를 다시 적으면 말이 사라진다.
    Wrong,
}

/// 칸에 적은 복구 키. 버리면 지워진다.
#[derive(Debug)]
pub struct HubRecoverForm {
    key: SecretField,
    /// 틀렸다는 말을 들은 뒤 키를 다시 적었다.
    retyped: bool,
}

impl Default for HubRecoverForm {
    fn default() -> Self {
        Self::with_id(egui::Id::unique("settings_hub_recover"))
    }
}

impl HubRecoverForm {
    /// 한 화면에 팝업을 여럿 그리는 표본은 칸의 id를 서로 다르게 준다.
    pub fn with_id(id: egui::Id) -> Self {
        Self {
            key: SecretField::new(id),
            retyped: false,
        }
    }

    pub fn key(&self) -> &str {
        self.key.as_str()
    }

    /// 표본과 시험이 칸을 채운다.
    pub fn fill(&mut self, key: &str) {
        self.key.fill(key);
    }
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이. 보이는 오류에 따라 달라지므로 그릴 때마다 잰다.
pub fn hub_recover_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    step: HubRecoverStep,
    form: &mut HubRecoverForm,
    width: f32,
) -> f32 {
    super::popups::probe(ui, width, |ui| {
        let popup = Popup {
            theme,
            copy,
            step,
            probe: true,
        };
        popup.show(ui, form, false);
    })
}

/// 팝업의 내용을 그리고 누른 것을 돌려준다. [`HubPopupPress::Side`]는 복구 키가 없다는 것이다. `focus`면 키의 칸이 포커스를
/// 받는다.
pub fn hub_recover(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    step: HubRecoverStep,
    form: &mut HubRecoverForm,
    focus: bool,
) -> Option<HubPopupPress> {
    let popup = Popup {
        theme,
        copy,
        step,
        probe: false,
    };
    popup.show(ui, form, focus)
}

struct Popup<'a> {
    theme: &'a Theme,
    copy: ShareCopy<'a>,
    step: HubRecoverStep,
    /// 높이만 잰다. 입력칸은 같은 크기의 빈자리로 둔다.
    probe: bool,
}

impl Popup<'_> {
    fn is_working(&self) -> bool {
        matches!(self.step, HubRecoverStep::Working(_))
    }

    fn show(
        &self,
        ui: &mut egui::Ui,
        form: &mut HubRecoverForm,
        focus: bool,
    ) -> Option<HubPopupPress> {
        let title = self.copy.get("settings.hub.recover_title");
        let shell = Shell {
            theme: self.theme,
            title: &title,
            tone: None,
            offset: focus.then_some(0.0),
            scrolls: !self.probe,
        };
        let mut enter = None;
        // 버튼은 칸을 그린 뒤의 글로 정한다.
        let state = std::cell::RefCell::new(form);
        let pressed = shell.show(
            ui,
            |ui| enter = self.content(ui, &mut state.borrow_mut()),
            |ui, _| {
                let ready = !state.borrow().key().is_empty() && !self.is_working();
                self.footer(ui, ready)
            },
        );
        let form = state.into_inner();
        if self.probe {
            return None;
        }
        let field = form.key.id();
        if focus && !self.is_working() {
            ui.memory_mut(|memory| memory.request_focus(field));
        }
        // 버튼에 포커스가 없을 때의 Enter는 켜져 있는 주 버튼이다.
        let enter = enter.or_else(|| {
            let none = ui.memory(|memory| memory.focused().is_none());
            let pressed = none && ui.input(|input| input.key_pressed(egui::Key::Enter));
            pressed.then_some(field)
        });
        let ready = !form.key().is_empty() && !self.is_working();
        let press = pressed.or_else(|| enter.filter(|_| ready).map(|_| HubPopupPress::Confirm));
        if enter.is_some() {
            // egui는 Enter에서 포커스를 놓는다. 보내지 않으면 적던 칸에 남는다.
            ui.memory_mut(|memory| memory.request_focus(field));
        }
        if press == Some(HubPopupPress::Confirm) {
            form.retyped = false;
            if enter.is_some() {
                remember_keyboard(ui.ctx(), SharePage::Hub, true);
            }
        }
        press
    }

    /// Enter를 눌렀으면 키의 칸을 돌려준다.
    fn content(&self, ui: &mut egui::Ui, form: &mut HubRecoverForm) -> Option<egui::Id> {
        let (theme, copy) = (self.theme, self.copy);
        let secondary = theme.text_secondary().to_egui();
        let desc = copy.get("settings.hub.recover_desc");
        text(ui, theme, &desc, Face::Body, secondary);
        let error = match self.step {
            _ if form.retyped => None,
            HubRecoverStep::Typo => Some(copy.get("settings.hub.recover_typo")),
            HubRecoverStep::Wrong => Some(copy.get("settings.hub.recover_wrong")),
            HubRecoverStep::Ask | HubRecoverStep::Working(_) => None,
        };
        block(ui, theme.spacing_xs, |ui| {
            let label = copy.get("settings.hub.recover_field");
            text(ui, theme, &label, Face::Caption, secondary);
            let response = self.field(ui, &mut form.key, &label, error.is_some());
            if let Some(error) = &error {
                status_line(ui, theme, ShareTone::Danger, error);
            } else {
                let hint = copy.get("settings.hub.recover_hint");
                let muted = theme.text_muted().to_egui();
                text(ui, theme, &hint, Face::Caption, muted);
            }
            let response = response?;
            form.retyped |= response.changed();
            entered(ui, &response)
        })
    }

    /// 높이만 잴 때는 응답이 없다.
    fn field(
        &self,
        ui: &mut egui::Ui,
        key: &mut SecretField,
        label: &str,
        invalid: bool,
    ) -> Option<egui::Response> {
        let theme = self.theme;
        if self.probe {
            let size = egui::vec2(ui.available_width(), theme.input_height().value());
            ui.allocate_space(size);
            return None;
        }
        let enabled = !self.is_working();
        let response = SecretInput::always_shown()
            .mono(true)
            .font_size(theme.font_size_body)
            .invalid(invalid)
            .enabled(enabled)
            .show(ui, theme, key);
        // 적은 키는 접근성 정보에 넣지 않는다.
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::PasswordInput, enabled, label)
        });
        Some(response)
    }

    fn footer(&self, ui: &mut egui::Ui, ready: bool) -> Footer {
        let (theme, copy) = (self.theme, self.copy);
        let checking = copy.get("settings.hub.checking");
        let lost = copy.get("settings.hub.lost_both");
        let left = match self.step {
            HubRecoverStep::Working(wait) => wait.shown.then_some(FooterLeft::Working(&checking)),
            _ => Some(FooterLeft::Button(
                HubPopupPress::Side,
                Button::new(&lost).variant(ButtonVariant::Ghost),
            )),
        };
        let cancel = copy.get("settings.share.cancel");
        let next = copy.get("settings.hub.next");
        let buttons = vec![
            (
                HubPopupPress::Cancel,
                Button::new(&cancel)
                    .variant(ButtonVariant::Ghost)
                    .enabled(!self.is_working()),
            ),
            (
                HubPopupPress::Confirm,
                Button::new(&next)
                    .variant(ButtonVariant::Primary)
                    .enabled(ready),
            ),
        ];
        super::popups::footer(ui, theme, left, buttons)
    }
}
