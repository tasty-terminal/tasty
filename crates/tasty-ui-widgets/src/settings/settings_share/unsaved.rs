//! 저장하지 않은 편집이 있을 때 가져오기와 내보내기 전에 묻는 팝업의 내용. 틀과 스크림, Esc는 호출자의 팝업이 맡는다.

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;

use super::parts::{Face, Notice, ShareWait, scroll_by_key, text, working};
use super::{ShareCopy, SharePage, ShareTone};
use crate::{Button, ButtonVariant, ControlSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareUnsaved {
    Cancel,
    Discard,
    Save,
}

/// 무엇을 하기 전에 묻는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareUnsavedFor {
    /// 파일에서 가져오거나 파일로 내보낸다.
    Files,
    /// Tasty Hub의 저장 칸을 쓴다.
    Slots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareUnsavedPhase<'a> {
    Ask,
    /// 저장이 끝나기를 기다린다. 버튼 셋이 모두 비활성이다.
    Saving(ShareWait),
    /// 저장하지 못했다. 편집은 창에 남아 있다.
    Failed {
        /// 일부만 저장했으면 저장하지 못한 편집의 이름. 하나도 저장하지 못했으면 비어 있다.
        left: &'a [String],
        /// 시스템이 준 문구.
        words: Option<&'a str>,
    },
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이. 보이지 않게 한 번 그려서 잰다.
pub fn share_unsaved_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
    width: f32,
) -> f32 {
    let room = Rect::from_min_size(ui.max_rect().min, vec2(width, f32::INFINITY));
    let mut probe = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_share_unsaved_probe")
            .max_rect(room)
            .layout(Layout::top_down(Align::Min))
            .invisible(),
    );
    draw(&mut probe, theme, copy, before, phase, false, false);
    probe.min_rect().height()
}

/// 제목, 설명, 버튼 셋을 그리고 누른 것을 돌려준다. `focus`면 저장 버튼이 포커스를 받고 내용은 맨 위로 간다.
///
/// `ui`보다 높으면 제목과 버튼은 그대로 두고 그 사이만 스크롤한다. 버튼에 포커스가 있으면 위아래 화살표와 Page Up, Page
/// Down으로도 움직인다.
pub fn share_unsaved(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
    focus: bool,
) -> Option<ShareUnsaved> {
    draw(ui, theme, copy, before, phase, focus, true)
}

/// `scrolls`가 거짓이면 높이를 재려고 모두 펼친다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
    focus: bool,
    scrolls: bool,
) -> Option<ShareUnsaved> {
    ui.spacing_mut().item_spacing = vec2(theme.spacing_sm.value(), 0.0);
    let pad = crate::margin_all(theme.spacing_md);
    egui::Frame::new()
        .inner_margin(egui::Margin { bottom: 0, ..pad })
        .show(ui, |ui| {
            let title = copy.get("settings.share.unsaved_title");
            let primary = theme.text_primary().to_egui();
            text(ui, theme, &title, Face::Title, primary);
        });
    let content = |ui: &mut egui::Ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                top: crate::margin_all(theme.spacing_sm).top,
                bottom: 0,
                ..pad
            })
            .show(ui, |ui| content(ui, theme, copy, before, phase));
    };
    let scrolled = if scrolls {
        let below = ControlSize::Md.height(theme) + pad.sum().y;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("settings_share_unsaved")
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
    let (pressed, focused) = egui::Frame::new()
        .inner_margin(pad)
        .show(ui, |ui| footer(ui, theme, copy, phase, focus))
        .inner;
    if let (Some(scrolled), Some(button)) = (scrolled, focused) {
        scroll_by_key(ui, scrolled, button);
    }
    pressed
}

/// 제목과 버튼 사이. 저장하지 못했으면 그 알림이 먼저 온다.
fn content(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
) {
    let [body, failed, partial] = match before {
        ShareUnsavedFor::Files => [
            "settings.share.unsaved_body",
            "settings.share.unsaved_failed_desc",
            "settings.share.unsaved_partial_desc",
        ],
        ShareUnsavedFor::Slots => [
            "settings.hub.unsaved_body",
            "settings.hub.unsaved_failed_desc",
            "settings.hub.unsaved_partial_desc",
        ],
    };
    if let ShareUnsavedPhase::Failed { left, words } = phase {
        let (title, body) = if left.is_empty() {
            let body = copy.get(failed);
            ("settings.share.unsaved_failed", body)
        } else {
            let names = copy.list(left);
            let body = copy.fill(partial, &[&names]);
            ("settings.share.unsaved_partial", body)
        };
        Notice {
            page: SharePage::Files,
            tone: ShareTone::Danger,
            title: &copy.get(title),
            path: None,
            body: &[body],
            detail: words,
            buttons: &[],
            focus: None,
            refused: None,
            reveal: false,
        }
        .show(ui, theme);
        ui.add_space(theme.spacing_md.value());
    }
    let body = copy.get(body);
    let secondary = theme.text_secondary().to_egui();
    text(ui, theme, &body, Face::Body, secondary);
}

/// 버튼 셋. 누른 것과 포커스가 있는 버튼을 준다.
fn footer(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    phase: ShareUnsavedPhase<'_>,
    focus: bool,
) -> (Option<ShareUnsaved>, Option<egui::Id>) {
    let waiting = match phase {
        ShareUnsavedPhase::Saving(wait) => Some(wait),
        _ => None,
    };
    let size = vec2(ui.available_width(), ControlSize::Md.height(theme));
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        let (mut pressed, mut focused) = (None, None);
        for (key, variant, answer) in [
            (
                "settings.share.unsaved_save",
                ButtonVariant::Primary,
                ShareUnsaved::Save,
            ),
            (
                "settings.share.unsaved_discard",
                ButtonVariant::Secondary,
                ShareUnsaved::Discard,
            ),
            (
                "settings.share.cancel",
                ButtonVariant::Ghost,
                ShareUnsaved::Cancel,
            ),
        ] {
            let drawn = Button::new(&copy.get(key))
                .variant(variant)
                .enabled(waiting.is_none())
                .request_focus(focus && answer == ShareUnsaved::Save)
                .show(ui, theme);
            if drawn.clicked() {
                pressed = Some(answer);
            }
            if drawn.has_focus() {
                focused = Some(drawn.id);
            }
        }
        if waiting.is_some_and(|wait| wait.shown) {
            let rest = ui.available_size();
            let word = copy.get("settings.share.unsaved_saving");
            ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), |ui| {
                working(ui, theme, &word);
            });
        }
        (pressed, focused)
    })
    .inner
}
