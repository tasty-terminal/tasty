//! 저장하지 않은 편집이 있을 때 가져오기와 내보내기 전에 묻는 팝업의 내용. 틀과 스크림, Esc는 호출자의 팝업이 맡는다.

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;

use super::parts::{Face, Notice, ShareWait, text, working};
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

/// 폭이 `width`일 때 내용의 높이. 보이지 않게 한 번 그려서 잰다.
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
    share_unsaved(&mut probe, theme, copy, before, phase, false);
    probe.min_rect().height()
}

/// 제목, 설명, 버튼 셋을 그리고 누른 것을 돌려준다. `focus`면 저장 버튼이 포커스를 받는다.
pub fn share_unsaved(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    before: ShareUnsavedFor,
    phase: ShareUnsavedPhase<'_>,
    focus: bool,
) -> Option<ShareUnsaved> {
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
    let waiting = match phase {
        ShareUnsavedPhase::Saving(wait) => Some(wait),
        _ => None,
    };
    ui.spacing_mut().item_spacing = vec2(theme.spacing_sm.value(), 0.0);
    let pad = crate::margin_all(theme.spacing_md);
    egui::Frame::new()
        .inner_margin(pad)
        .show(ui, |ui| {
            let title = copy.get("settings.share.unsaved_title");
            let primary = theme.text_primary().to_egui();
            text(ui, theme, &title, Face::Title, primary);
            ui.add_space(theme.spacing_sm.value());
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
            ui.add_space(theme.spacing_md.value());
            let size = vec2(ui.available_width(), ControlSize::Md.height(theme));
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let mut pressed = None;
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
                    let clicked = Button::new(&copy.get(key))
                        .variant(variant)
                        .enabled(waiting.is_none())
                        .request_focus(focus && answer == ShareUnsaved::Save)
                        .show(ui, theme)
                        .clicked();
                    if clicked {
                        pressed = Some(answer);
                    }
                }
                if waiting.is_some_and(|wait| wait.shown) {
                    let rest = ui.available_size();
                    let word = copy.get("settings.share.unsaved_saving");
                    ui.allocate_ui_with_layout(rest, Layout::left_to_right(Align::Center), |ui| {
                        working(ui, theme, &word);
                    });
                }
                pressed
            })
            .inner
        })
        .inner
}
