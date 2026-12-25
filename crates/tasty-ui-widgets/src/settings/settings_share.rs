//! 설정 › 일반 › 가져오기 / 내보내기의 화면. 본체 설정 창과 갤러리가 같은 함수를 부른다.
//!
//! 파일 선택과 읽기, 쓰기, 적용은 호출자가 맡는다. 여기서는 받은 상태를 그리고 누른 것을 돌려준다. 문구는
//! 호출자가 넘긴 [`ShareCopy`]로 찾는다. 같은 화면을 갤러리가 여러 언어로 그리므로 전역 언어를 읽지 않는다.

pub(in crate::settings) mod export;
mod import;
mod notices;
pub(in crate::settings) mod parts;
mod unsaved;

#[cfg(test)]
mod tests;

use egui::{Align, Layout, Rect, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

use crate::settings::hub_themes::hub_themes_rule as rule;
use crate::{Button, ButtonVariant, ControlSize};
use parts::{Face, note_press, take_keyboard, text, working};

pub use export::{ShareExportAction, ShareExportPhase, ShareExportView, share_export};
pub use import::{
    ShareFileErrorView, ShareImportAction, ShareImportKind, ShareImportPhase, ShareImportRow,
    ShareImportView, SharePluginValues, ShareReady, ShareTheme, ShareUnreadable, share_file_error,
    share_import,
};
pub use notices::{
    ShareExportCause, ShareFileError, ShareImportCause, ShareNotice, ShareThemeFolder, ShareTone,
};
pub use parts::{SharePage, ShareSource, ShareWait};
pub use unsaved::{
    ShareUnsaved, ShareUnsavedFor, ShareUnsavedPhase, share_unsaved, share_unsaved_height,
};

/// 섹션 묶음(이름의 카탈로그 키, 섹션 id). 순서와 이름은 그 섹션이 나온 설정 탭을 따르고, 섹션 id는 파일에 쓰는 이름이다.
pub const SHARE_GROUPS: [(&str, &[&str]); 6] = [
    (
        "settings.share.group_general",
        &[
            "language",
            "general",
            "notification",
            "accessibility",
            "modifier_hint",
            "overlay",
            "remote_attach",
        ],
    ),
    (
        "settings.share.group_terminal",
        &["terminal_input", "performance"],
    ),
    (
        "settings.share.group_appearance",
        &["theme", "appearance", "bars"],
    ),
    ("settings.share.group_keybindings", &["keybindings"]),
    (
        "settings.share.group_misc",
        &["task_pipeline", "anomaly_detection", "child_graph"],
    ),
    ("settings.share.group_plugins", &["plugin_settings"]),
];

/// 다른 플랫폼의 Tasty만 쓰는 섹션.
const OTHER_PLATFORM_SECTIONS: [&str; 3] = ["easy_controls", "key_remote", "layouts"];

/// 이름만으로 어느 화면의 값인지 알 수 없어 고르는 화면에서 설명 줄이 붙는 섹션.
const DESCRIBED: [&str; 4] = ["general", "performance", "appearance", "keybindings"];

/// 내보낼 수 있는 섹션을 화면의 순서로 늘어놓는다.
pub fn share_sections() -> impl Iterator<Item = &'static str> {
    SHARE_GROUPS.iter().flat_map(|(_, ids)| ids.iter().copied())
}

/// 화면에서의 순서. 이 앱이 이름을 모르는 섹션은 `None`이고 마지막에 온다.
pub fn share_section_rank(id: &str) -> Option<usize> {
    share_sections()
        .chain(OTHER_PLATFORM_SECTIONS)
        .position(|known| known == id)
}

/// 카탈로그 키, 단수와 복수를 가르는 수, 채울 값을 받아 문구를 돌려주는 함수.
pub type ShareText<'a> = dyn Fn(&str, Option<u64>, &[&str]) -> String + 'a;

/// 화면이 문구를 찾는 곳.
#[derive(Clone, Copy)]
pub struct ShareCopy<'a> {
    pub text: &'a ShareText<'a>,
    /// 문구의 언어. 이름을 늘어놓을 때 쓰는 부호가 언어마다 다르다.
    pub lang: &'a str,
}

impl ShareCopy<'_> {
    pub(in crate::settings) fn get(&self, key: &str) -> String {
        (self.text)(key, None, &[])
    }

    pub(in crate::settings) fn fill(&self, key: &str, args: &[&str]) -> String {
        (self.text)(key, None, args)
    }

    pub(in crate::settings) fn count(&self, key: &str, n: u64, rest: &[&str]) -> String {
        let number = n.to_string();
        let args: Vec<&str> = std::iter::once(number.as_str())
            .chain(rest.iter().copied())
            .collect();
        (self.text)(key, Some(n), &args)
    }

    /// 섹션의 이름. 이 앱이 모르는 섹션은 파일에 적힌 키다.
    fn section(&self, id: &str) -> String {
        match share_section_rank(id) {
            Some(_) => self.get(&format!("settings.share.section.{id}")),
            None => id.to_owned(),
        }
    }

    fn section_desc(&self, id: &str) -> Option<String> {
        DESCRIBED
            .contains(&id)
            .then(|| self.get(&format!("settings.share.section.{id}_desc")))
    }

    /// 가져온 뒤의 토스트. `restart`면 다시 시작해야 적용되는 값이 있다.
    pub fn imported(&self, sections: u64, restart: bool) -> String {
        if restart {
            self.count("settings.share.imported_restart", sections, &[])
        } else {
            self.count("settings.share.imported", sections, &[])
        }
    }
}

/// 내보내기와 가져오기 가운데 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareDirection {
    Export,
    Import,
}

/// 첫 화면에서 누른 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareHomeAction {
    Open(ShareDirection),
    /// 이 번호의 알림을 닫는다.
    Dismiss(u64),
}

/// 이번에 그린 첫 화면.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ShareHomeDrawn {
    pub action: Option<ShareHomeAction>,
    /// 제목이 스크롤 밖으로 잘리지 않고 그려진 알림의 번호.
    pub shown: Vec<u64>,
}

#[derive(Default)]
pub struct ShareHomeView<'a> {
    /// 맨 위에 순서대로 놓는 알림과, 호출자가 알림을 가리는 번호.
    pub notices: &'a [(u64, &'a ShareNotice)],
    /// 고른 파일을 읽고 있다는 문구를 보인다. 버튼은 끄지 않는다.
    pub reading: bool,
    /// 방금 떠난 화면이나 닫은 알림의 방향. 키보드로 눌렀으면 그 방향의 버튼이 포커스를 받는다.
    pub return_to: Option<ShareDirection>,
    /// 새 알림이 보이도록 맨 위로 스크롤한다.
    pub reveal: bool,
}

/// 첫 화면을 그리고 누른 것과 제목이 보인 알림을 돌려준다.
pub fn share_home(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: ShareHomeView<'_>,
) -> ShareHomeDrawn {
    let focus = view
        .return_to
        .filter(|_| take_keyboard(ui, SharePage::Files));
    let reading = view.reading.then(|| copy.get("settings.share.reading"));
    let mut drawn = ShareHomeDrawn::default();
    let action = &mut drawn.action;
    egui::ScrollArea::vertical()
        .id_salt("settings_share_home")
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            if view.reveal {
                ui.scroll_to_cursor(Some(Align::TOP));
            }
            parts::column(ui, theme, theme.spacing_lg, |ui| {
                for (id, notice) in view.notices {
                    let notice = ui.push_id(id, |ui| notice.show(ui, theme, copy)).inner;
                    if notice.title_shown {
                        drawn.shown.push(*id);
                    }
                    if notice.pressed.is_some() {
                        *action = Some(ShareHomeAction::Dismiss(*id));
                    }
                }
                if let Some(direction) =
                    direction_rows(ui, theme, copy, HOME, focus, reading.as_deref())
                {
                    *action = Some(ShareHomeAction::Open(direction));
                }
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width().min(theme.measure_xl.value()));
                    let muted = theme.text_muted().to_egui();
                    let never = copy.get("settings.share.not_included");
                    text(ui, theme, &never, Face::Caption, muted);
                });
            });
        });
    drawn
}

/// 단축키 › 가져오기 / 내보내기. 설정 파일의 화면으로 가는 두 길이며 누른 것을 돌려준다.
pub fn share_shortcuts_entry(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
) -> Option<ShareDirection> {
    let mut pressed = None;
    egui::ScrollArea::vertical()
        .id_salt("settings_share_shortcuts")
        .auto_shrink([false, false])
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            parts::column(ui, theme, theme.spacing_lg, |ui| {
                pressed = direction_rows(ui, theme, copy, SHORTCUTS, None, None);
            });
        });
    pressed
}

/// 소개와 두 방향의 행에 쓰는 카탈로그 키.
struct RowKeys {
    intro: &'static str,
    /// 제목, 설명, 버튼.
    export: [&'static str; 3],
    import: [&'static str; 3],
}

const HOME: RowKeys = RowKeys {
    intro: "settings.share.intro",
    export: [
        "settings.share.export_title",
        "settings.share.export_desc",
        "settings.share.export_button",
    ],
    import: [
        "settings.share.import_title",
        "settings.share.import_desc",
        "settings.share.import_button",
    ],
};

const SHORTCUTS: RowKeys = RowKeys {
    intro: "settings.share.kb_intro",
    export: [
        "settings.share.kb_export_title",
        "settings.share.kb_export_desc",
        "settings.share.kb_export_button",
    ],
    import: [
        "settings.share.kb_import_title",
        "settings.share.kb_import_desc",
        "settings.share.kb_import_button",
    ],
};

/// 소개 한 줄과 두 방향의 행. `reading`은 가져오기 버튼 옆의 진행 문구다.
fn direction_rows(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    keys: RowKeys,
    focus: Option<ShareDirection>,
    reading: Option<&str>,
) -> Option<ShareDirection> {
    let secondary = theme.text_secondary().to_egui();
    text(ui, theme, &copy.get(keys.intro), Face::Body, secondary);
    let mut pressed = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        rule(ui, theme);
        for (glyph, words, direction) in [
            (tasty_icons::DOWNLOAD, keys.export, ShareDirection::Export),
            (tasty_icons::FILE, keys.import, ShareDirection::Import),
        ] {
            let [title, desc, button] = words.map(|key| copy.get(key));
            let row = ActionRow {
                glyph,
                title: &title,
                desc: &desc,
                button: &button,
                focus: focus == Some(direction),
                working: reading.filter(|_| direction == ShareDirection::Import),
            };
            if row.show(ui, theme) {
                pressed = Some(direction);
            }
            rule(ui, theme);
        }
    });
    pressed
}

/// 글리프, 제목과 설명, 오른쪽 버튼.
struct ActionRow<'a> {
    glyph: tasty_icons::Icon,
    title: &'a str,
    desc: &'a str,
    button: &'a str,
    focus: bool,
    /// 버튼 왼쪽의 진행 문구.
    working: Option<&'a str>,
}

impl ActionRow<'_> {
    /// 버튼을 눌렀으면 참이다.
    fn show(self, ui: &mut egui::Ui, theme: &Theme) -> bool {
        let button = Button::new(self.button)
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .request_focus(self.focus);
        let (icon, gap) = (theme.icon_glyph_size_md.value(), theme.spacing_md.value());
        let between = theme.spacing_sm.value();
        let working_w = self
            .working
            .map_or(0.0, |word| parts::working_width(ui, theme, word) + between);
        let button_w = button.desired_width(ui, theme).value();
        let right_w = button_w + working_w;
        ui.add_space(gap);
        let (top, width) = (ui.cursor().min, ui.available_width());
        let left = top.x + icon + gap;
        let text_w = (width - icon - right_w - gap * 2.0).max(0.0);
        let mut words = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(pos2(left, top.y), vec2(text_w, 0.0)))
                .layout(Layout::top_down(Align::Min)),
        );
        words.spacing_mut().item_spacing.y = theme.label_detail_gap.value();
        text(
            &mut words,
            theme,
            self.title,
            Face::Body,
            theme.text_primary().to_egui(),
        );
        words.set_max_width(text_w.min(theme.measure_md.value()));
        text(
            &mut words,
            theme,
            self.desc,
            Face::Caption,
            theme.text_muted().to_egui(),
        );
        let height = words.min_rect().height().max(ControlSize::Sm.height(theme));
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
        self.glyph
            .image(icon, theme.text_muted().to_egui())
            .paint_at(ui, Rect::from_min_size(rect.min, vec2(icon, icon)));
        let mut right = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.right() - right_w, rect.top()),
                    rect.max,
                ))
                .layout(Layout::left_to_right(Align::Min)),
        );
        right.spacing_mut().item_spacing.x = between;
        if let Some(word) = self.working {
            working(&mut right, theme, word);
        }
        let pressed = button.show(&mut right, theme);
        ui.add_space(gap);
        note_press(ui, SharePage::Files, &pressed);
        pressed.clicked()
    }
}
