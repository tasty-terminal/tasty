//! 내보낼 섹션을 고르는 화면.

use std::collections::BTreeSet;

use egui::{Align, Layout, vec2};
use tasty_type_appearance::theme::Theme;

use super::parts::{
    Face, Lead, Notice, Screen, ScreenAction, ScreenFocus, SectionRow, ShareWait, head_line,
    select_all_box, text,
};
use super::{SHARE_GROUPS, ShareCopy, ShareExportCause, SharePage, ShareTone, share_sections};

pub struct ShareExportView<'a> {
    pub phase: ShareExportPhase<'a>,
    /// 화면을 새로 열 때마다 다른 값.
    pub session: u64,
    /// 방금 나온 결과가 보이도록 맨 위로 스크롤한다.
    pub reveal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareExportPhase<'a> {
    Choose,
    Writing(ShareWait),
    /// 쓰지 못했다. 아무것도 남지 않았다.
    Failed {
        path: &'a str,
        cause: &'a ShareExportCause,
    },
    /// 썼는지 알 수 없다.
    Unsure {
        path: &'a str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareExportAction {
    Back,
    /// 저장할 자리를 고른다.
    Export,
    /// 같은 자리에 다시 쓴다.
    Retry,
}

/// 화면을 그리고 누른 것을 돌려준다. `selected`는 고른 섹션의 id다.
pub fn share_export(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: ShareExportView<'_>,
    selected: &mut BTreeSet<String>,
) -> Option<ShareExportAction> {
    let writing = match view.phase {
        ShareExportPhase::Writing(wait) => Some(wait),
        _ => None,
    };
    let none = selected
        .is_empty()
        .then(|| copy.get("settings.share.none_selected"));
    let screen = Screen {
        page: SharePage::Files,
        id: "settings_share_export",
        session: view.session,
        title: copy.get("settings.share.export_screen"),
        action: Some(ScreenAction {
            label: copy.get("settings.share.export_button"),
            busy: writing.is_some(),
            working: writing
                .filter(|wait| wait.shown)
                .map(|_| copy.get("settings.share.exporting")),
            refused: none.clone(),
        }),
        working: None,
        focus: ScreenFocus::Back,
        to_top: false,
    };
    let mut from_notice = None;
    let pressed = screen.show(ui, theme, copy, |ui| {
        from_notice = notice(ui, theme, copy, &view, none.as_deref());
        let secondary = theme.text_secondary().to_egui();
        let note = copy.get("settings.share.plain_note");
        text(ui, theme, &note, Face::Caption, secondary);
        picker(ui, theme, copy, selected, writing.is_none());
        if let Some(none) = &none {
            text(ui, theme, none, Face::Caption, theme.text_muted().to_egui());
        }
    });
    if pressed.back {
        Some(ShareExportAction::Back)
    } else if pressed.action {
        Some(ShareExportAction::Export)
    } else {
        from_notice
    }
}

fn notice(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: &ShareExportView<'_>,
    refused: Option<&str>,
) -> Option<ShareExportAction> {
    let again = copy.get("settings.share.try_again");
    let pressed = match view.phase {
        ShareExportPhase::Choose | ShareExportPhase::Writing(_) => None,
        ShareExportPhase::Failed { path, cause } => {
            let (why, detail) = cause.reason(copy);
            Notice {
                page: SharePage::Files,
                tone: ShareTone::Danger,
                title: &copy.get("settings.share.export_failed"),
                path: Some(path),
                body: &[why],
                detail,
                buttons: &[&again, &copy.get("settings.share.other_location")],
                focus: None,
                refused,
                reveal: view.reveal,
            }
            .show(ui, theme)
            .pressed
        }
        ShareExportPhase::Unsure { path } => {
            Notice {
                page: SharePage::Files,
                tone: ShareTone::Warning,
                title: &copy.get("settings.share.export_unsure"),
                path: Some(path),
                body: &[copy.get("settings.share.export_unsure_desc")],
                detail: None,
                buttons: &[&again],
                focus: None,
                refused,
                reveal: view.reveal,
            }
            .show(ui, theme)
            .pressed
        }
    }?;
    Some(if pressed == 0 {
        ShareExportAction::Retry
    } else {
        ShareExportAction::Export
    })
}

/// 섹션 목록. 저장 칸에 저장하는 화면도 쓴다.
pub(in crate::settings) fn picker(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    selected: &mut BTreeSet<String>,
    enabled: bool,
) {
    let base = ui.scope_id().with("settings_share_picker");
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let all: Vec<&str> = share_sections().collect();
        let count = copy.fill(
            "settings.share.selected_count",
            &[&selected.len().to_string(), &all.len().to_string()],
        );
        let label = copy.get("settings.share.select_all");
        let lead = |ui: &mut egui::Ui| {
            select_all_box(ui, theme, &all, selected, (&label, &label), enabled);
        };
        head_line(ui, theme, lead, &count, Face::Caption);
        for (group, ids) in SHARE_GROUPS {
            ui.add_space(theme.spacing_md.value());
            let heading = copy.get(group);
            let height = theme.button_height_sm().value();
            let size = vec2(ui.available_width(), height);
            // 섹션이 하나인 묶음은 한꺼번에 고를 것이 없어 상자도 들여쓰기도 없다.
            let several = ids.len() > 1;
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_height(height);
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                if several {
                    let name = copy.fill("settings.share.select_group", &[&heading]);
                    select_all_box(ui, theme, ids, selected, ("", &name), enabled);
                }
                group_heading(ui, theme, &heading);
            });
            let indent = if several {
                theme.checkbox_size().value() + theme.spacing_sm.value()
            } else {
                0.0
            };
            let margin = egui::Margin {
                left: indent.round() as i8,
                ..egui::Margin::ZERO
            };
            egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                for id in ids {
                    let mut checked = selected.contains(*id);
                    let desc: Vec<String> = copy.section_desc(id).into_iter().collect();
                    SectionRow {
                        lead: Lead::Pick {
                            id: base.with(*id),
                            checked: &mut checked,
                            enabled,
                        },
                        name: &copy.section(id),
                        tags: &[],
                        source: None,
                        reason: None,
                        lines: &desc,
                    }
                    .show(ui, theme);
                    super::parts::select_all(&[id], checked, selected);
                }
            });
        }
    });
}

fn group_heading(ui: &mut egui::Ui, theme: &Theme, heading: &str) {
    let size = theme.font_size_micro;
    ui.add(
        egui::Label::new(
            egui::RichText::new(heading.to_uppercase())
                .size(size.value())
                .family(crate::label_font_family())
                .extra_letter_spacing(theme.letter_spacing_caps(size).value())
                .color(theme.text_muted().to_egui()),
        )
        .selectable(false),
    );
}
