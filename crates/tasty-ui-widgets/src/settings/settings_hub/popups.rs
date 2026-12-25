//! Hub 페이지에서 되묻는 팝업의 내용. 틀과 스크림, Esc는 호출자의 팝업이 맡는다.

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use super::parts::{block, status_line};
use super::slots::{HubSlot, HubSlotState, sentences};
use crate::settings::hub_themes::hub_themes_rule as rule;
use crate::settings::settings_share::parts::{
    Face, Notice, note_press, one_line, platform_name, remember_keyboard, text, working_in,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPopupPress {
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
    let room = Rect::from_min_size(ui.max_rect().min, vec2(width, f32::INFINITY));
    let mut probe = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_hub_popup_probe")
            .max_rect(room)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    draw(&mut probe, theme, copy, popup, false, false);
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
    draw(ui, theme, copy, popup, focus, true)
}

/// `scrolls`가 거짓이면 높이를 재려고 모두 펼친다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    popup: HubPopup<'_>,
    focus: bool,
    scrolls: bool,
) -> Option<HubPopupPress> {
    let face = popup.face(copy);
    let pad = crate::margin_all(theme.spacing_md);
    ui.spacing_mut().item_spacing = vec2(theme.spacing_sm.value(), 0.0);
    egui::Frame::new()
        .inner_margin(egui::Margin { bottom: 0, ..pad })
        .show(ui, |ui| title(ui, theme, &face));
    let content = |ui: &mut egui::Ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                top: crate::margin_all(theme.spacing_sm).top,
                bottom: 0,
                ..pad
            })
            .show(ui, |ui| {
                block(ui, theme.spacing_md, |ui| popup.content(ui, theme, copy));
            });
    };
    let scrolled = if scrolls {
        let below = ControlSize::Md.height(theme) + pad.sum().y;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("settings_hub_popup")
            .auto_shrink([false, true])
            .min_scrolled_height(0.0)
            .max_height((ui.available_height() - below).max(0.0))
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL);
        if focus {
            area = area.vertical_scroll_offset(0.0);
        }
        Some(area.show(ui, content))
    } else {
        content(ui);
        None
    };
    let footer = egui::Frame::new()
        .inner_margin(pad)
        .show(ui, |ui| footer(ui, theme, copy, &face, focus))
        .inner;
    if let (Some(scrolled), Some(button)) = (scrolled, footer.focused) {
        scroll_by_key(ui, scrolled, button);
    }
    footer.pressed
}

/// 넘치는 내용을 포커스가 있는 버튼에서 키로 움직인다.
fn scroll_by_key(
    ui: &egui::Ui,
    mut scrolled: egui::scroll_area::ScrollAreaOutput<()>,
    button: egui::Id,
) {
    let page = scrolled.inner_rect.height();
    let room = scrolled.content_size.y - page;
    // 화면 배율의 어림으로 생긴 차이는 넘친 것이 아니다.
    if room < 1.0 {
        return;
    }
    // 화살표가 egui의 포커스 이동으로 새지 않게 한다.
    let filter = egui::EventFilter {
        vertical_arrows: true,
        ..Default::default()
    };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(button, filter));
    let step: f32 = ui.input(|input| {
        [
            (egui::Key::ArrowUp, -0.1),
            (egui::Key::ArrowDown, 0.1),
            (egui::Key::PageUp, -0.9),
            (egui::Key::PageDown, 0.9),
        ]
        .into_iter()
        .map(|(key, step)| step * input.num_presses(key) as f32)
        .sum()
    });
    if step != 0.0 {
        let now = scrolled.state.clamped_offset();
        let y = (now.y + step * page).clamp(0.0, room);
        scrolled.state.set_offset(vec2(now.x, y));
        scrolled.state.store(ui.ctx(), scrolled.id);
        ui.ctx().request_repaint();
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
}

impl HubPopup<'_> {
    fn step(&self) -> HubPopupStep<'_> {
        match *self {
            Self::SignOut(step) | Self::DeleteRecord(step) => step,
            Self::Clear(_) | Self::Forget(_) | Self::Loss(_) | Self::Replace(_) => {
                HubPopupStep::Ask
            }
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
        let size = vec2(ui.available_width(), Face::Body.line(theme));
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            let muted = theme.text_muted().to_egui();
            one_line(ui, theme, &source, Face::Caption, muted);
            let rest = ui.available_size();
            ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), |ui| {
                let primary = theme.text_primary().to_egui();
                let name = copy.sections(std::slice::from_ref(&row.section));
                one_line(ui, theme, &name, Face::Body, primary);
            });
        });
        let secondary = theme.text_secondary().to_egui();
        text(ui, theme, &line, Face::Caption, secondary);
    });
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

struct Footer {
    pressed: Option<HubPopupPress>,
    /// 포커스가 있는 버튼.
    focused: Option<egui::Id>,
}

fn footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    face: &PopupFace,
    focus: bool,
) -> Footer {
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
        let mut footer = Footer {
            pressed: None,
            focused: None,
        };
        let presses = [HubPopupPress::Cancel, HubPopupPress::Confirm];
        for (button, press) in buttons.into_iter().zip(presses) {
            let drawn = button.show(ui, theme);
            note_press(ui, SharePage::Hub, &drawn);
            if drawn.clicked() {
                footer.pressed = Some(press);
            }
            if drawn.has_focus() {
                footer.focused = Some(drawn.id);
            }
            if press == HubPopupPress::Cancel {
                ui.add_space(gap);
            }
        }
        footer
    })
    .inner
}
