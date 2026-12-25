//! 저장 칸을 모두 비우고 처음부터 다시 시작할지 묻는 팝업의 내용. 되찾을 수 없다는 확인란을 켜야 비울 수 있다.

use tasty_type_appearance::theme::Theme;

use super::popups::{Footer, FooterLeft, HubPopupPress, Shell, note, op_failed};
use super::results::HubReason;
use crate::settings::settings_share::parts::{Face, text};
use crate::{Button, ButtonVariant, Ground, ShareCopy, ShareTone, ShareWait, checkbox_wrapping};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubStartOverStep {
    Ask,
    /// 확인란과 버튼이 모두 비활성이다.
    Working(ShareWait),
    /// 비우지 못한 것이 확실하다. 까닭을 모르면 비어 있다.
    Failed(Option<HubReason>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubStartOverView {
    pub step: HubStartOverStep,
    /// 이 컴퓨터에서 아직 칸을 열 수 있어 먼저 설정을 받을 수 있다.
    pub readable: bool,
}

/// 확인란.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HubStartOverForm {
    pub understood: bool,
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이.
pub fn hub_start_over_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubStartOverView,
    width: f32,
) -> f32 {
    super::popups::probe(ui, width, |ui| {
        draw(ui, theme, copy, view, None, false);
    })
}

/// `focus`면 취소가 포커스를 받는다.
pub fn hub_start_over(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubStartOverView,
    form: &mut HubStartOverForm,
    focus: bool,
) -> Option<HubPopupPress> {
    draw(ui, theme, copy, view, Some(form), focus)
}

/// `form`이 없으면 높이만 잰다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubStartOverView,
    form: Option<&mut HubStartOverForm>,
    focus: bool,
) -> Option<HubPopupPress> {
    let title = copy.get("settings.hub.reset_title");
    let shell = Shell {
        theme,
        title: &title,
        tone: Some(ShareTone::Danger),
        offset: focus.then_some(0.0),
        scrolls: form.is_some(),
    };
    let understood = std::cell::Cell::new(form.as_ref().is_some_and(|form| form.understood));
    let pressed = shell.show(
        ui,
        |ui| {
            let mut checked = understood.get();
            content(ui, theme, copy, view, &mut checked);
            understood.set(checked);
        },
        |ui, measured| {
            let focus = focus && !measured;
            footer(ui, theme, copy, view.step, understood.get(), focus)
        },
    );
    if let Some(form) = form {
        form.understood = understood.get();
    }
    pressed
}

fn content(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubStartOverView,
    understood: &mut bool,
) {
    if let HubStartOverStep::Failed(reason) = view.step {
        let title = copy.get("settings.hub.reset_failed");
        let body = op_failed(copy, reason, false);
        note(ui, theme, ShareTone::Danger, &title, body, None);
    }
    let secondary = theme.text_secondary().to_egui();
    let body = copy.get("settings.hub.reset_body");
    text(ui, theme, &body, Face::Body, secondary);
    if view.readable {
        let words = copy.get("settings.hub.reset_readable");
        note(ui, theme, ShareTone::Info, "", words, None);
    }
    let label = copy.get("settings.hub.reset_ack");
    let id = ui.scope_id().with("settings_hub_start_over");
    let enabled = !matches!(view.step, HubStartOverStep::Working(_));
    checkbox_wrapping(
        ui,
        theme,
        id,
        understood,
        &label,
        enabled,
        Ground::default(),
    );
}

fn footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    step: HubStartOverStep,
    understood: bool,
    focus: bool,
) -> Footer {
    let working = copy.get("settings.hub.clearing");
    let wait = match step {
        HubStartOverStep::Working(wait) => Some(wait),
        _ => None,
    };
    let left = wait
        .is_some_and(|wait| wait.shown)
        .then_some(FooterLeft::Working(&working));
    let cancel = copy.get("settings.share.cancel");
    let confirm = copy.get("settings.hub.reset_confirm");
    let buttons = vec![
        (
            HubPopupPress::Cancel,
            Button::new(&cancel)
                .variant(ButtonVariant::Ghost)
                .enabled(wait.is_none())
                .request_focus(focus),
        ),
        (
            HubPopupPress::Confirm,
            Button::new(&confirm)
                .variant(ButtonVariant::Danger)
                .enabled(wait.is_none() && understood),
        ),
    ];
    super::popups::footer(ui, theme, left, buttons)
}
