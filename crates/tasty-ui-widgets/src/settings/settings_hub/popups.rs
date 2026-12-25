//! Hub 페이지에서 되묻는 팝업의 내용. 틀과 스크림, Esc는 호출자의 팝업이 맡는다.

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;

use super::parts::{block, status_line};
use super::slots::{HubSlot, HubSlotState, sentences};
use crate::settings::settings_share::parts::{
    Face, Notice, note_press, remember_keyboard, text, working_in,
};
use crate::{Button, ButtonVariant, ControlSize, ShareCopy, SharePage, ShareTone, ShareWait};

/// 확인한 일이 어디까지 왔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPopupStep<'a> {
    Ask,
    /// 두 버튼이 모두 비활성이다.
    Working(ShareWait),
    /// 하지 못했다. 시스템이 준 문구가 있다. 같은 버튼이 다시 한다.
    Failed(&'a str),
}

/// 이 컴퓨터의 기록을 지우면 받아들이게 될 Hub의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubForget {
    Encrypted,
    Plain,
    /// 저장된 것이 없다.
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPopup<'a> {
    SignOut(HubPopupStep<'a>),
    /// 손상된 기록을 지운다.
    DeleteRecord(HubPopupStep<'a>),
    Clear(&'a HubSlot),
    Forget(HubForget),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPopupPress {
    Cancel,
    Confirm,
}

/// 폭이 `width`일 때 내용의 높이. 보이지 않게 한 번 그려서 잰다.
pub fn hub_popup_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    width: f32,
) -> f32 {
    let room = Rect::from_min_size(ui.max_rect().min, vec2(width, f32::INFINITY));
    let mut probe = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_hub_popup_probe")
            .max_rect(room)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    hub_popup(&mut probe, theme, copy, popup, false);
    probe.min_rect().height()
}

/// 팝업을 버튼이 아니라 키로 닫았다. 다음에 그리는 페이지의 [`HubPageView::focus`](super::HubPageView::focus)가 포커스를 받는다.
pub fn hub_popup_closed_by_key(ctx: &egui::Context) {
    remember_keyboard(ctx, SharePage::Hub, true);
}

/// 페이지를 떠났다. 거기서 키보드로 눌렀다는 것을 잊는다.
pub fn hub_page_left(ctx: &egui::Context) {
    remember_keyboard(ctx, SharePage::Hub, false);
}

/// 제목, 내용, 버튼 둘을 그리고 누른 것을 돌려준다. `focus`면 처음 포커스를 둘 버튼이 받는다.
pub fn hub_popup(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    focus: bool,
) -> Option<HubPopupPress> {
    let face = popup.face(copy);
    let pad = theme.spacing_md.value();
    ui.spacing_mut().item_spacing = vec2(theme.spacing_sm.value(), 0.0);
    egui::Frame::new()
        .inner_margin(crate::margin_all(theme.spacing_md))
        .show(ui, |ui| {
            title(ui, theme, &face);
            ui.add_space(theme.spacing_sm.value());
            block(ui, theme.spacing_md, |ui| popup.content(ui, theme, copy));
            ui.add_space(pad);
            footer(ui, theme, copy, &face, focus)
        })
        .inner
}

/// 팝업마다 다른 제목과 버튼.
struct PopupFace {
    title: String,
    /// 있으면 제목 앞에 경고 글리프를 둔다.
    tone: Option<ShareTone>,
    confirm: String,
    confirm_variant: ButtonVariant,
    /// 처음 포커스가 취소에 있다. 거짓이면 확인에 있다.
    cancel_first: bool,
    working: Option<ShareWait>,
}

impl HubPopup<'_> {
    fn step(&self) -> HubPopupStep<'_> {
        match *self {
            Self::SignOut(step) | Self::DeleteRecord(step) => step,
            Self::Clear(_) | Self::Forget(_) => HubPopupStep::Ask,
        }
    }

    fn face(&self, copy: ShareCopy<'_>) -> PopupFace {
        let step = self.step();
        let (title, tone, confirm) = match self {
            Self::SignOut(_) => (
                copy.get("settings.hub.sign_out_title"),
                None,
                "settings.hub.sign_out_confirm",
            ),
            Self::DeleteRecord(_) => (
                copy.get("settings.hub.record_delete_title"),
                Some(ShareTone::Warning),
                "settings.hub.record_delete_ok",
            ),
            Self::Clear(slot) => (
                copy.fill("settings.hub.clear_title", &[&slot.n.to_string()]),
                Some(ShareTone::Danger),
                "settings.hub.clear_confirm",
            ),
            Self::Forget(_) => (
                copy.get("settings.hub.forget_title"),
                Some(ShareTone::Warning),
                "settings.hub.forget_ok",
            ),
        };
        PopupFace {
            title,
            confirm: match step {
                HubPopupStep::Failed(_) => copy.get("settings.share.try_again"),
                _ => copy.get(confirm),
            },
            confirm_variant: match tone {
                Some(_) => ButtonVariant::Danger,
                None => ButtonVariant::Primary,
            },
            cancel_first: tone.is_some(),
            tone,
            working: match step {
                HubPopupStep::Working(wait) => Some(wait),
                _ => None,
            },
        }
    }

    fn content(&self, ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>) {
        let words = |ui: &mut egui::Ui, words: &str| {
            let secondary = theme.text_secondary().to_egui();
            text(ui, theme, words, Face::Body, secondary);
        };
        if let HubPopupStep::Failed(detail) = self.step() {
            let body = match self {
                Self::DeleteRecord(_) => "settings.hub.record_delete_failed",
                _ => "settings.hub.sign_out_failed_body",
            };
            let title = copy.get("settings.hub.sign_out_failed");
            note(
                ui,
                theme,
                ShareTone::Danger,
                &title,
                copy.get(body),
                Some(detail),
            );
        }
        match self {
            Self::SignOut(_) => words(ui, &copy.get("settings.hub.sign_out_body")),
            Self::DeleteRecord(_) => {
                words(ui, &copy.get("settings.hub.record_delete_body"));
                let risk = copy.get("settings.hub.record_delete_risk");
                status_line(ui, theme, ShareTone::Warning, &risk);
            }
            Self::Clear(slot) => clear(ui, theme, copy, slot, &words),
            Self::Forget(now) => forget(ui, theme, copy, *now, &words),
        }
    }
}

type Words<'a> = dyn Fn(&mut egui::Ui, &str) + 'a;

fn clear(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, slot: &HubSlot, words: &Words<'_>) {
    let body = copy.get("settings.hub.clear_body");
    let saved = match &slot.state {
        HubSlotState::Saved(saved) => Some(saved),
        _ => None,
    };
    match saved {
        Some(_) => words(ui, &body),
        None => {
            let unknown = copy.get("settings.hub.clear_unknown");
            words(ui, &sentences(copy, &body, &unknown));
        }
    }
    block(ui, theme.label_detail_gap, |ui| {
        let muted = theme.text_muted().to_egui();
        if let Some(name) = saved.and_then(|saved| saved.name.as_ref()) {
            let primary = theme.text_primary().to_egui();
            text(ui, theme, name, Face::Body, primary);
        }
        if let Some(line) = slot.saved_line(copy) {
            text(ui, theme, &line, Face::Caption, muted);
        }
        if let Some(saved) = saved {
            let names = copy.sections(&saved.sections);
            text(ui, theme, &names, Face::Caption, muted);
        }
    });
}

fn forget(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    now: HubForget,
    words: &Words<'_>,
) {
    let (body, risks, notice): (_, &[&str], _) = match now {
        HubForget::Encrypted => (
            "settings.hub.forget_body",
            &[
                "settings.hub.forget_risk_settings",
                "settings.hub.forget_risk_pass",
                "settings.hub.forget_risk_plain",
            ],
            None,
        ),
        HubForget::Plain => (
            "settings.hub.forget_body",
            &["settings.hub.forget_risk_settings"],
            Some("settings.hub.forget_now_plain"),
        ),
        HubForget::Nothing => (
            "settings.hub.forget_body_none",
            &[],
            Some("settings.hub.forget_now_none"),
        ),
    };
    words(ui, &copy.get(body));
    if !risks.is_empty() {
        block(ui, theme.spacing_xs, |ui| {
            for key in risks {
                status_line(ui, theme, ShareTone::Warning, &copy.get(key));
            }
        });
    }
    if let Some(key) = notice {
        note(ui, theme, ShareTone::Warning, "", copy.get(key), None);
    }
    let after = copy.get("settings.hub.forget_after");
    if now == HubForget::Encrypted {
        let pass = copy.get("settings.hub.forget_after_pass");
        words(ui, &sentences(copy, &after, &pass));
    } else {
        words(ui, &after);
    }
}

fn note(
    ui: &mut egui::Ui,
    theme: &Theme,
    tone: ShareTone,
    title: &str,
    body: String,
    detail: Option<&str>,
) {
    Notice {
        page: SharePage::Hub,
        tone,
        title,
        path: None,
        body: &[body],
        detail,
        buttons: &[],
        focus: None,
        refused: None,
        reveal: false,
    }
    .show(ui, theme);
}

fn title(ui: &mut egui::Ui, theme: &Theme, face: &PopupFace) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let ink = match face.tone {
            Some(ShareTone::Danger) => Some(theme.accent_danger_raised()),
            Some(_) => Some(theme.accent_warning_raised()),
            None => None,
        };
        if let Some(ink) = ink {
            let side = theme.icon_glyph_size_md.value();
            let (rect, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
            tasty_icons::ALERT_TRIANGLE
                .image(side, ink.to_egui())
                .paint_at(ui, rect);
        }
        let primary = theme.text_primary().to_egui();
        text(ui, theme, &face.title, Face::StrongTitle, primary);
    });
}

fn footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    face: &PopupFace,
    focus: bool,
) -> Option<HubPopupPress> {
    let cancel = copy.get("settings.share.cancel");
    let enabled = face.working.is_none();
    let buttons = [
        Button::new(&cancel)
            .variant(ButtonVariant::Ghost)
            .enabled(enabled)
            .request_focus(focus && face.cancel_first),
        Button::new(&face.confirm)
            .variant(face.confirm_variant)
            .enabled(enabled)
            .request_focus(focus && !face.cancel_first),
    ];
    let gap = theme.spacing_sm.value();
    let widths: f32 = buttons
        .iter()
        .map(|button| button.desired_width(ui, theme).value())
        .sum();
    let height = ControlSize::Md.height(theme);
    let size = vec2(ui.available_width(), height);
    // 버튼은 오른쪽 끝에 두되 Tab이 왼쪽부터 가도록 왼쪽부터 그린다.
    let start = ui.max_rect().left() + size.x - widths - gap;
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if face.working.is_some_and(|wait| wait.shown) {
            let word = copy.get("settings.hub.signing_out");
            working_in(ui, theme, &word, height);
        }
        ui.add_space((start - ui.cursor().left()).max(0.0));
        let mut pressed = None;
        let presses = [HubPopupPress::Cancel, HubPopupPress::Confirm];
        for (button, press) in buttons.into_iter().zip(presses) {
            let drawn = button.show(ui, theme);
            note_press(ui, SharePage::Hub, &drawn);
            if drawn.clicked() {
                pressed = Some(press);
            }
            ui.add_space(gap);
        }
        pressed
    })
    .inner
}
