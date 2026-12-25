//! 새 복구 키를 한 번 보이는 팝업의 내용. 확인란을 켜고 "완료"를 눌러야만 끝난다.

use egui::text::{CCursor, CCursorRange};
use tasty_type_appearance::theme::Theme;

use super::parts::status_line;
use super::popups::{Footer, HubPopupPress, Shell};
use super::slots::sentences;
use crate::settings::settings_share::parts::{Face, note_press, text};
use crate::{
    Button, ButtonVariant, Ground, SecretField, SecretInput, ShareCopy, SharePage, ShareTone,
    checkbox_wrapping,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubKeyView {
    /// 앞의 복구 키가 쓸 수 없게 됐다.
    pub replaced: bool,
    /// 파일에 쓰지 못했다.
    pub save_failed: bool,
    /// 파일의 자리를 고르거나 쓰는 중이다. 그동안 "파일로 저장…"과 "완료"를 누를 수 없다.
    pub saving: bool,
}

/// 보이는 키와 확인란. 버리면 키를 지운다.
#[derive(Debug)]
pub struct HubKeyForm {
    key: SecretField,
    kept: bool,
}

impl HubKeyForm {
    pub fn new(key: &str) -> Self {
        Self::with_id(egui::Id::unique("settings_hub_recovery_key"), key)
    }

    /// 한 화면에 팝업을 여럿 그리는 표본은 칸의 id를 서로 다르게 준다.
    pub fn with_id(id: egui::Id, key: &str) -> Self {
        let mut field = SecretField::new(id);
        field.fill(key);
        Self {
            key: field,
            kept: false,
        }
    }

    /// 표본이 확인란을 켠다.
    pub fn kept(mut self, kept: bool) -> Self {
        self.kept = kept;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubKeyPress {
    Copy,
    Save,
    Done,
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이.
pub fn hub_recovery_key_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubKeyView,
    width: f32,
) -> f32 {
    super::popups::probe(ui, width, |ui| {
        draw(ui, theme, copy, view, None, false);
    })
}

/// `focus`면 "복사"가 포커스를 받는다.
pub fn hub_recovery_key(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubKeyView,
    form: &mut HubKeyForm,
    focus: bool,
) -> Option<HubKeyPress> {
    draw(ui, theme, copy, view, Some(form), focus)
}

/// `form`이 없으면 높이만 잰다.
fn draw(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubKeyView,
    form: Option<&mut HubKeyForm>,
    focus: bool,
) -> Option<HubKeyPress> {
    let title = copy.get("settings.hub.key_title");
    let shell = Shell {
        theme,
        title: &title,
        tone: None,
        offset: focus.then_some(0.0),
        scrolls: form.is_some(),
    };
    let form = std::cell::RefCell::new(form);
    let mut pressed = None;
    let done = shell.show(
        ui,
        |ui| {
            let mut form = form.borrow_mut();
            pressed = content(ui, theme, copy, view, form.as_deref_mut(), focus);
        },
        |ui, _| {
            let kept = form.borrow().as_ref().is_some_and(|form| form.kept);
            footer(ui, theme, copy, kept && !view.saving)
        },
    );
    pressed.or(done.map(|_| HubKeyPress::Done))
}

fn content(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubKeyView,
    form: Option<&mut HubKeyForm>,
    focus: bool,
) -> Option<HubKeyPress> {
    let mut desc = copy.get("settings.hub.key_desc");
    if view.replaced {
        desc = sentences(copy, &desc, &copy.get("settings.hub.key_old"));
    }
    let secondary = theme.text_secondary().to_egui();
    text(ui, theme, &desc, Face::Body, secondary);
    let mut unseen = false;
    let kept = match form {
        Some(form) => {
            key_field(ui, theme, copy, &mut form.key);
            &mut form.kept
        }
        None => {
            let size = egui::vec2(ui.available_width(), theme.input_height().value());
            ui.allocate_space(size);
            &mut unseen
        }
    };
    let pressed = buttons(ui, theme, copy, view, focus);
    if view.save_failed {
        let words = copy.get("settings.hub.key_save_failed");
        status_line(ui, theme, ShareTone::Danger, &words);
    }
    let label = copy.get("settings.hub.key_ack");
    let id = ui.scope_id().with("settings_hub_key_kept");
    checkbox_wrapping(ui, theme, id, kept, &label, true, Ground::default());
    pressed
}

/// 포커스를 받으면 모두 고른다.
fn key_field(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, key: &mut SecretField) {
    let response = SecretInput::always_shown()
        .mono(true)
        .font_size(theme.font_size_max)
        .read_only(true)
        .align(egui::Align::Center)
        .show(ui, theme, key);
    let label = copy.get("settings.hub.recover_field");
    // 키는 접근성 이름에 넣지 않는다. 칸의 글로는 읽힌다.
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label);
        info.current_text_value = Some(key.as_str().to_owned());
        info
    });
    if response.gained_focus()
        && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), key.id())
    {
        let end = CCursor::new(key.as_str().chars().count());
        let all = CCursorRange::two(CCursor::new(0), end);
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), key.id());
    }
}

fn buttons(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubKeyView,
    focus: bool,
) -> Option<HubKeyPress> {
    let mut pressed = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::splat(theme.spacing_sm.value());
        let size = theme.icon_glyph_size_xs;
        for (key, icon, press, enabled) in [
            (
                "settings.hub.key_copy",
                tasty_icons::COPY,
                HubKeyPress::Copy,
                true,
            ),
            (
                "settings.hub.key_save",
                tasty_icons::DOWNLOAD,
                HubKeyPress::Save,
                !view.saving,
            ),
        ] {
            let label = copy.get(key);
            let drawn = Button::new(&label)
                .variant(ButtonVariant::Secondary)
                .leading_icon(&|ui, rect, ink| {
                    icon.image(rect.height(), ink).paint_at(ui, rect);
                })
                .leading_icon_size(size)
                .enabled(enabled)
                .request_focus(focus && press == HubKeyPress::Copy)
                .show(ui, theme);
            note_press(ui, SharePage::Hub, &drawn);
            if drawn.clicked() {
                pressed = Some(press);
            }
        }
    });
    pressed
}

fn footer(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, enabled: bool) -> Footer {
    let done = copy.get("settings.hub.done");
    let button = Button::new(&done)
        .variant(ButtonVariant::Primary)
        .enabled(enabled);
    super::popups::footer(ui, theme, None, vec![(HubPopupPress::Confirm, button)])
}
