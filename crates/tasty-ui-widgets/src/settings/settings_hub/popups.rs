//! Hub 페이지에서 되묻는 팝업의 내용. 틀과 스크림, Esc는 호출자의 팝업이 맡는다.

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::parts::{block, status_line};
use super::results::HubReason;
use super::slots::{HubSlot, HubSlotState, sentences};
use crate::settings::hub_themes::hub_themes_rule as rule;
use crate::settings::settings_share::parts::{
    Face, Notice, PopupScroll, note_press, one_line, platform_name, popup_scroll,
    remember_keyboard, scroll_by_key, text, working_in, working_width,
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

/// 다른 플랫폼에서 저장한, 덮어쓸 섹션 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubLoss {
    pub section: String,
    /// 저장된 플랫폼 이름.
    pub platform: String,
    /// 그 플랫폼에만 있어 사라지는 값의 수. 알 수 없으면 없다.
    pub count: Option<u64>,
    /// 사라지는 값 가운데 이름을 아는 것의 라벨.
    pub kinds: Vec<String>,
    /// 이름을 모르는 값이 더 있다.
    pub more: bool,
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
    /// 다른 플랫폼에서 저장한 섹션을 덮어쓴다.
    Loss(&'a [HubLoss]),
    /// 이 컴퓨터가 내용을 보일 수 없는 칸에 저장한다.
    Replace(&'a HubSlot),
    /// 공유 암호의 작업을 하기 전에, 열리지 않는 이 칸들을 비운다.
    Damaged {
        slots: &'a [HubSlot],
        /// 비우는 중이면 두 버튼이 모두 비활성이다.
        working: Option<ShareWait>,
        /// 앞서 확인받은 칸을 비웠는지 확인하지 못했다.
        failed: Option<HubReason>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPopupPress {
    /// 왼쪽에 따로 둔, 다른 길로 가는 버튼.
    Side,
    Cancel,
    Confirm,
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이. 보이지 않게 한 번 그려서 잰다.
pub fn hub_popup_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    width: f32,
) -> f32 {
    probe(ui, width, |ui| {
        draw(ui, theme, copy, popup, false, None, false);
    })
}

/// 보이지 않게 그려서 높이를 잰다.
pub(super) fn probe(ui: &mut egui::Ui, width: f32, content: impl FnOnce(&mut egui::Ui)) -> f32 {
    let room = Rect::from_min_size(ui.max_rect().min, vec2(width, f32::INFINITY));
    let mut probe = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_hub_popup_probe")
            .max_rect(room)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    content(&mut probe);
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

/// 제목, 내용, 버튼 둘을 그리고 누른 것을 돌려준다. `focus`면 처음 포커스를 둘 버튼이 받고 내용은 맨 위로 간다.
///
/// `ui`보다 높으면 제목과 버튼은 그대로 두고 그 사이만 스크롤한다. 버튼에 포커스가 있으면 위아래 화살표와 Page Up, Page
/// Down으로도 움직인다.
pub fn hub_popup(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    focus: bool,
) -> Option<HubPopupPress> {
    draw(ui, theme, copy, popup, focus, focus.then_some(0.0), true)
}

/// 표본에 쓴다. 넘치는 내용을 `from`만큼 내린 모습이다. 0이 맨 위, 1이 맨 끝이다.
pub fn hub_popup_scrolled(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    from: f32,
) -> Option<HubPopupPress> {
    let width = ui.available_width();
    let over = hub_popup_height(ui, theme, copy, popup, width) - ui.available_height();
    let offset = Some(from * over.max(0.0));
    draw(ui, theme, copy, popup, false, offset, true)
}

/// `scrolls`가 거짓이면 높이를 재려고 모두 펼친다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    focus: bool,
    offset: Option<f32>,
    scrolls: bool,
) -> Option<HubPopupPress> {
    let face = popup.face(copy);
    let shell = Shell {
        theme,
        title: &face.title,
        tone: face.tone,
        offset,
        scrolls,
    };
    shell.show(
        ui,
        |ui| popup.content(ui, theme, copy),
        |ui, measured| question_footer(ui, theme, copy, &face, focus && !measured),
    )
}

/// 팝업의 틀. 제목과 버튼 줄은 그대로 두고 그 사이의 내용만 스크롤한다.
pub(super) struct Shell<'a> {
    pub(super) theme: &'a Theme,
    pub(super) title: &'a str,
    /// 있으면 제목 앞에 경고 글리프를 둔다.
    pub(super) tone: Option<ShareTone>,
    /// 있으면 내용을 맨 위에서 이만큼 내린다.
    pub(super) offset: Option<f32>,
    /// 거짓이면 높이를 재려고 모두 펼친다.
    pub(super) scrolls: bool,
}

impl Shell<'_> {
    /// `footer`의 두 번째 값이 참이면 높이만 재는 것이다. 보이지 않고, 포커스를 부탁하면 안 된다.
    pub(super) fn show<P>(
        &self,
        ui: &mut egui::Ui,
        content: impl FnOnce(&mut egui::Ui),
        footer: impl Fn(&mut egui::Ui, bool) -> Footer<P>,
    ) -> Option<P> {
        let theme = self.theme;
        let pad = crate::margin_all(theme.spacing_md);
        ui.spacing_mut().item_spacing = vec2(theme.spacing_sm.value(), 0.0);
        egui::Frame::new()
            .inner_margin(egui::Margin { bottom: 0, ..pad })
            .show(ui, |ui| title(ui, theme, self.title, self.tone));
        let scroll = self.scrolls.then(|| {
            let width = ui.available_width() - pad.sum().x;
            let buttons = probe(ui, width, |ui| {
                footer(ui, true);
            });
            PopupScroll {
                id_salt: "settings_hub_popup",
                below: buttons + pad.sum().y,
                offset: self.offset,
            }
        });
        let scrolled = popup_scroll(ui, theme, scroll, |ui| {
            block(ui, theme.spacing_md, content);
        });
        let row = egui::Frame::new().inner_margin(pad);
        let footer = row.show(ui, |ui| footer(ui, false)).inner;
        if let (Some(scrolled), Some(button)) = (scrolled, footer.focused) {
            scroll_by_key(ui, scrolled, button);
        }
        footer.pressed
    }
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
    /// 처리하는 동안의 말.
    working_word: &'static str,
}

impl HubPopup<'_> {
    fn step(&self) -> HubPopupStep<'_> {
        match *self {
            Self::SignOut(step) | Self::DeleteRecord(step) => step,
            Self::Damaged {
                working: Some(wait),
                ..
            } => HubPopupStep::Working(wait),
            Self::Clear(_)
            | Self::Forget(_)
            | Self::Loss(_)
            | Self::Replace(_)
            | Self::Damaged { .. } => HubPopupStep::Ask,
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
            Self::Replace(slot) => (
                copy.fill("settings.hub.replace_title", &[&slot.n.to_string()]),
                Some(ShareTone::Warning),
                "settings.hub.loss_confirm",
            ),
            Self::Damaged { .. } => (
                copy.get("settings.hub.damaged_ask_title"),
                Some(ShareTone::Danger),
                "settings.hub.damaged_ask_confirm",
            ),
            Self::Loss(rows) => {
                // 사라지는지 알 수 없는 것도 사라질 수 있다.
                let risky = rows.iter().any(|row| row.count != Some(0));
                (
                    copy.get(match loses(rows) {
                        true => "settings.hub.loss_title",
                        false => "settings.hub.loss_title_none",
                    }),
                    risky.then_some(ShareTone::Warning),
                    match risky {
                        true => "settings.hub.loss_confirm",
                        false => "settings.hub.save_action",
                    },
                )
            }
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
            cancel_first: tone.is_some() || matches!(self, Self::Loss(_)),
            tone,
            working: match step {
                HubPopupStep::Working(wait) => Some(wait),
                _ => None,
            },
            working_word: match self {
                Self::Damaged { .. } => "settings.hub.clearing",
                _ => "settings.hub.signing_out",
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
            Self::Loss(rows) => loss(ui, theme, copy, rows, &words),
            Self::Damaged {
                slots,
                working,
                failed,
            } => {
                if let Some(reason) = failed.filter(|_| working.is_none()) {
                    let body = copy.fill("settings.hub.clear_failed", &[&reason.words(copy)]);
                    note(ui, theme, ShareTone::Danger, "", body, None);
                }
                words(ui, &copy.get("settings.hub.damaged_ask_body"));
                damaged(ui, theme, copy, slots);
            }
            Self::Replace(slot) => {
                words(ui, &copy.get("settings.hub.replace_body"));
                if let Some(line) = slot.saved_line(copy) {
                    let muted = theme.text_muted().to_egui();
                    text(ui, theme, &line, Face::Caption, muted);
                }
            }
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

/// 비울 칸과 그 저장 시각.
fn damaged(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, slots: &[HubSlot]) {
    if slots.is_empty() {
        return;
    }
    block(ui, LogicalPx(0.0), |ui| {
        rule(ui, theme);
        for slot in slots {
            ui.add_space(theme.spacing_sm.value());
            let name = copy.fill("settings.hub.slot", &[&slot.n.to_string()]);
            let saved = slot.saved_line(copy).unwrap_or_default();
            name_beside(ui, theme, &name, &saved);
            ui.add_space(theme.spacing_sm.value());
            rule(ui, theme);
        }
    });
}

/// 왼쪽 끝의 이름과 오른쪽 끝의 작은 글.
fn name_beside(ui: &mut egui::Ui, theme: &Theme, name: &str, beside: &str) {
    let size = vec2(ui.available_width(), Face::Body.line(theme));
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let muted = theme.text_muted().to_egui();
        one_line(ui, theme, beside, Face::Caption, muted);
        let rest = ui.available_size();
        ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), |ui| {
            let primary = theme.text_primary().to_egui();
            one_line(ui, theme, name, Face::Body, primary);
        });
    });
}

/// 작업이 되지 않은 까닭. 까닭을 모르면 이번 시도가 바꾼 것이 없다는 말만 한다. `cleared`면 손상된 칸은 이미 비웠다.
pub(super) fn op_failed(copy: ShareCopy<'_>, reason: Option<HubReason>, cleared: bool) -> String {
    let reason = reason.map(|reason| reason.words(copy)).unwrap_or_default();
    let key = if cleared {
        "settings.hub.op_failed_cleared"
    } else {
        "settings.hub.op_failed_desc"
    };
    // 까닭이 없으면 그 자리의 띄어쓰기가 앞에 남는다.
    copy.fill(key, &[&reason]).trim_start().to_owned()
}

/// 사라지는 값이 있다고 말할 수 있는지.
fn loses(rows: &[HubLoss]) -> bool {
    rows.iter().any(|row| row.count.is_some_and(|n| n > 0))
}

fn loss(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    rows: &[HubLoss],
    words: &Words<'_>,
) {
    words(
        ui,
        &copy.get(match loses(rows) {
            true => "settings.hub.loss_body",
            false => "settings.hub.loss_body_none",
        }),
    );
    block(ui, LogicalPx(0.0), |ui| {
        rule(ui, theme);
        for row in rows {
            ui.add_space(theme.spacing_sm.value());
            loss_row(ui, theme, copy, row);
            ui.add_space(theme.spacing_sm.value());
            rule(ui, theme);
        }
    });
}

fn loss_row(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, row: &HubLoss) {
    let platform = platform_name(&row.platform);
    let source = copy.fill("settings.hub.loss_source", &[platform]);
    let kinds = copy.list(&row.kinds);
    let line = match row.count {
        None => copy.get("settings.hub.loss_row_unknown"),
        Some(0) => copy.get("settings.hub.loss_row_none"),
        Some(n) if row.kinds.is_empty() => {
            copy.fill("settings.hub.loss_row_unnamed", &[&n.to_string()])
        }
        Some(n) if row.more => copy.fill("settings.hub.loss_row_more", &[&n.to_string(), &kinds]),
        Some(n) => copy.count("settings.hub.loss_row", n, &[&kinds]),
    };
    block(ui, theme.label_detail_gap, |ui| {
        let name = copy.sections(std::slice::from_ref(&row.section));
        name_beside(ui, theme, &name, &source);
        let secondary = theme.text_secondary().to_egui();
        text(ui, theme, &line, Face::Caption, secondary);
    });
}

pub(super) fn note(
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

fn title(ui: &mut egui::Ui, theme: &Theme, words: &str, tone: Option<ShareTone>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let ink = match tone {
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
        text(ui, theme, words, Face::StrongTitle, primary);
    });
}

/// `P`는 버튼마다 돌려줄 값이다.
pub(super) struct Footer<P = HubPopupPress> {
    pressed: Option<P>,
    /// 포커스가 있는 버튼.
    focused: Option<egui::Id>,
}

/// 버튼 줄의 왼쪽에 놓이는 것.
pub(super) enum FooterLeft<'a, P = HubPopupPress> {
    /// 처리 중 표시와 그 글.
    Working(&'a str),
    Button(P, Button<'a>),
}

fn question_footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    face: &PopupFace,
    focus: bool,
) -> Footer {
    let cancel = copy.get("settings.share.cancel");
    let working = copy.get(face.working_word);
    let enabled = face.working.is_none();
    let buttons = vec![
        (
            HubPopupPress::Cancel,
            Button::new(&cancel)
                .variant(ButtonVariant::Ghost)
                .enabled(enabled)
                .request_focus(focus && face.cancel_first),
        ),
        (
            HubPopupPress::Confirm,
            Button::new(&face.confirm)
                .variant(face.confirm_variant)
                .enabled(enabled)
                .request_focus(focus && !face.cancel_first),
        ),
    ];
    let shown = face.working.is_some_and(|wait| wait.shown);
    let left = shown.then_some(FooterLeft::Working(&working));
    footer(ui, theme, left, buttons)
}

/// `buttons`는 오른쪽 끝에 왼쪽 것부터 놓는다. 한 줄에 들어가지 않는 것부터 다음 줄로 내린다.
pub(super) fn footer<P>(
    ui: &mut egui::Ui,
    theme: &Theme,
    left: Option<FooterLeft<'_, P>>,
    buttons: Vec<(P, Button<'_>)>,
) -> Footer<P> {
    let gap = theme.spacing_sm.value();
    let has_left = left.is_some();
    let left = left.map(|left| match left {
        FooterLeft::Working(word) => FooterItem::Working(word),
        FooterLeft::Button(press, button) => FooterItem::Button(press, button),
    });
    let buttons = buttons
        .into_iter()
        .map(|(press, button)| FooterItem::Button(press, button));
    let items: Vec<_> = left.into_iter().chain(buttons).collect();
    let widths: Vec<f32> = items.iter().map(|item| item.width(ui, theme)).collect();
    let room = ui.available_width();
    let mut items = items.into_iter().zip(widths.iter().copied());
    let mut footer = Footer {
        pressed: None,
        focused: None,
    };
    for (at, (count, used)) in rows(&widths, gap, room).into_iter().enumerate() {
        if at > 0 {
            ui.add_space(gap);
        }
        let size = vec2(room, ControlSize::Md.height(theme));
        // 버튼은 오른쪽 끝에 두되 Tab이 왼쪽부터 가도록 왼쪽부터 그린다.
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let free = (room - used).max(0.0);
            let at_left = at == 0 && has_left;
            if !at_left {
                ui.add_space(free);
            }
            for (nth, (item, _)) in items.by_ref().take(count).enumerate() {
                if nth > 0 {
                    let pushed = if nth == 1 && at_left { free } else { 0.0 };
                    ui.add_space(gap + pushed);
                }
                match item {
                    FooterItem::Working(word) => working_in(ui, theme, word, size.y),
                    FooterItem::Button(press, button) => footer.show(ui, theme, press, button),
                }
            }
        });
    }
    footer
}

/// 줄마다 놓이는 것의 수와 그 폭(사이의 간격까지).
fn rows(widths: &[f32], gap: f32, room: f32) -> Vec<(usize, f32)> {
    let mut rows: Vec<(usize, f32)> = Vec::new();
    for &width in widths {
        match rows.last_mut() {
            // 폭을 더하면서 생긴 어림의 차이는 넘친 것이 아니다.
            Some((count, used)) if *used + gap + width <= room + 0.01 => {
                *count += 1;
                *used += gap + width;
            }
            _ => rows.push((1, width)),
        }
    }
    rows
}

enum FooterItem<'a, P> {
    Working(&'a str),
    Button(P, Button<'a>),
}

impl<P> FooterItem<'_, P> {
    fn width(&self, ui: &egui::Ui, theme: &Theme) -> f32 {
        match self {
            Self::Working(word) => working_width(ui, theme, word),
            Self::Button(_, button) => button.desired_width(ui, theme).value(),
        }
    }
}

impl<P> Footer<P> {
    fn show(&mut self, ui: &mut egui::Ui, theme: &Theme, press: P, button: Button<'_>) {
        let drawn = button.show(ui, theme);
        note_press(ui, SharePage::Hub, &drawn);
        if drawn.clicked() {
            self.pressed = Some(press);
        }
        if drawn.has_focus() {
            self.focused = Some(drawn.id);
        }
    }
}
