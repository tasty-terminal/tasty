//! 암호와 복구 키를 넣는 한 줄 입력칸. 공용 [`Input`] 뒤에 글자를 보이고 숨기는 버튼을 둔다.
//!
//! 글자가 밖으로 나가는 길:
//! - 입력기: 글자를 가렸을 때와 보일 때 모두 egui 출력의 목적을 `Password`로 둔다. winit 포크는 이것을 Wayland에
//!   보통 목적과 민감 정보 힌트로 보내 한글 조합을 막지 않는다. X11·macOS·Windows에서는 winit이 목적을 쓰지 않는다.
//! - 클립보드: 가린 동안 복사와 잘라내기를 하지 않는다. 보이는 동안은 보통 입력칸과 같다.
//! - `Debug`: [`SecretField`]는 글자를 찍지 않는다.
//!
//! 지우지 못하는 것: egui는 그리는 동안 글자의 사본을 만든다(바뀌기 전 글자, 되돌리기 지점, 보이는 글자의
//! 배치, 붙여 넣기·입력기 사건, 바뀐 값을 알리는 출력). [`SecretField::wipe`]는 버퍼를 덮어쓰고 되돌리기
//! 기록을 버리지만, 그 사본들이 있던 메모리는 덮어쓰지 못하고 할당자에 돌려줄 뿐이다. 글자가 늘어 버퍼를
//! 다시 할당할 때 남는 옛 버퍼도 같다.

use egui::text_edit::TextEditState;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use zeroize::Zeroize as _;

use crate::controls::control::{ControlSize, Ground};
use crate::controls::icon_button::IconButton;
use crate::controls::input::Input;
use crate::controls::tooltip::{TooltipPlacement, hover_tooltip_toward};

/// 비밀 입력칸 하나의 글자와 보임 상태. 처음에는 가린다.
///
/// 버리면 스스로 [`wipe`](Self::wipe)한다. 그때 egui 문맥을 잠그므로 egui 메모리 안에 넣어 두지 않는다.
pub struct SecretField {
    id: egui::Id,
    text: String,
    shown: bool,
    /// 이 칸을 그린 문맥. 되돌리기 기록이 여기에 있다.
    drawn_in: Option<egui::Context>,
}

impl SecretField {
    /// `id`는 글자 칸의 고정 id다. 포커스를 요청할 때도 이 값을 쓴다.
    pub fn new(id: egui::Id) -> Self {
        Self {
            id,
            text: String::new(),
            shown: false,
            drawn_in: None,
        }
    }

    pub fn id(&self) -> egui::Id {
        self.id
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// 앞 글자를 덮어쓴 뒤 `text`를 넣는다.
    pub fn fill(&mut self, text: &str) {
        self.text.zeroize();
        self.text.push_str(text);
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    /// 글자를 덮어써 지우고, 되돌리기 기록을 버리고, 다시 가린다. 지울 수 없는 사본은 모듈 설명에 있다.
    pub fn wipe(&mut self) {
        self.text.zeroize();
        self.shown = false;
        let Some(ctx) = self.drawn_in.take() else {
            return;
        };
        if let Some(mut state) = TextEditState::load(&ctx, self.id) {
            // 기록은 상태의 사본끼리 함께 쓴다. 먼저 비워 다른 사본에서도 없앤다.
            state.clear_undoer();
            ctx.data_mut(|d| d.remove::<TextEditState>(self.id));
        }
    }
}

impl Drop for SecretField {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl std::fmt::Debug for SecretField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretField")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// SecretInput 빌더. 글자와 보임 상태는 호출자의 [`SecretField`]가 가진다.
pub struct SecretInput<'a> {
    input: Input<'a>,
    enabled: bool,
    width: Option<f32>,
    show_label: &'a str,
    hide_label: &'a str,
    always_shown: bool,
}

impl<'a> SecretInput<'a> {
    /// `show_label`과 `hide_label`은 글자를 가린 때와 보인 때의 버튼 이름이자 툴팁이다.
    pub fn new(show_label: &'a str, hide_label: &'a str) -> Self {
        Self {
            input: Input::new(),
            enabled: true,
            width: None,
            show_label,
            hide_label,
            always_shown: false,
        }
    }

    /// 글자를 늘 보이고 버튼을 두지 않는다. 모양은 [`Input`]과 같고, 입력기 목적과 지우기는 비밀 입력칸이다.
    /// 복구 키처럼 보면서 옮겨 적는 값에 쓴다.
    pub fn always_shown() -> Self {
        Self {
            always_shown: true,
            ..Self::new("", "")
        }
    }

    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.input = self.input.placeholder(placeholder);
        self
    }

    pub fn mono(mut self, mono: bool) -> Self {
        self.input = self.input.mono(mono);
        self
    }

    pub fn font_size(mut self, size: LogicalPx) -> Self {
        self.input = self.input.font_size(size);
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.input = self.input.invalid(invalid);
        self
    }

    /// 고치지 못하게 한다. 고르고 복사할 수는 있다.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.input = self.input.read_only(read_only);
        self
    }

    pub fn align(mut self, align: egui::Align) -> Self {
        self.input = self.input.align(align);
        self
    }

    /// 거짓이면 글자 칸과 버튼을 함께 끈다.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.input = self.input.enabled(enabled);
        self.enabled = enabled;
        self
    }

    /// 놓인 바탕. 글자 칸의 상자에만 쓴다. 버튼은 바탕에 따라 바뀌지 않는다.
    pub fn ground(mut self, ground: Ground) -> Self {
        self.input = self.input.ground(ground);
        self
    }

    /// 포커스가 없어도 글자 칸에 포커스 테두리를 그린다.
    pub fn focus_look(mut self, focus_look: bool) -> Self {
        self.input = self.input.focus_look(focus_look);
        self
    }

    /// 버튼을 포함한 줄 전체의 폭. 주지 않으면 남은 폭을 채운다.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// 그리고 글자 칸의 응답을 돌려준다. `changed()`와 `lost_focus()`는 [`Input::show`]와 같다.
    pub fn show(self, ui: &mut egui::Ui, theme: &Theme, field: &mut SecretField) -> egui::Response {
        let width = self.width.unwrap_or_else(|| ui.available_width());
        field.drawn_in = Some(ui.ctx().clone());
        if self.always_shown {
            let input = self.input.id(field.id).width(width);
            return show_secret_text(ui, theme, input, field, true);
        }

        let side = ControlSize::Md.height(theme);
        let gap = theme.spacing_xs.value();
        let height = theme.input_height().value().max(side);
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let text_rect = row.with_max_x(row.right() - side - gap);
        let button_rect = row.with_min_x(row.right() - side);
        let layout = egui::Layout::left_to_right(egui::Align::Center);

        // 버튼 id를 글자 칸보다 먼저 정해, 이 패스의 누름이 버튼의 것인지 글자 칸을 그리기 전에 안다.
        let mut button_ui = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(field.id.with("reveal"))
                .max_rect(button_rect)
                .layout(layout),
        );
        let button_pressed = ui
            .ctx()
            .read_response(button_ui.next_auto_id())
            .is_some_and(|r| r.is_pointer_button_down_on() || r.clicked());

        let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(text_rect).layout(layout));
        let input = self.input.id(field.id).width(text_rect.width());
        let shown = field.shown;
        let response = if button_pressed {
            keep_focus(ui.ctx(), || {
                show_secret_text(&mut text_ui, theme, input, field, shown)
            })
        } else {
            show_secret_text(&mut text_ui, theme, input, field, shown)
        };

        let label = if shown {
            self.hide_label
        } else {
            self.show_label
        };
        let button = IconButton::new().enabled(self.enabled).show(
            &mut button_ui,
            theme,
            &|ui, rect, color| {
                let icon = if shown {
                    tasty_icons::EYE_OFF
                } else {
                    tasty_icons::EYE
                };
                icon.image(rect.height(), color).paint_at(ui, rect);
            },
        );
        button.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, self.enabled, shown, label)
        });
        // 버블을 띄운 자리는 쓰지 않는다.
        hover_tooltip_toward(ui, theme, &button, label, TooltipPlacement::Top);
        if button.clicked() {
            field.shown = !shown;
            ui.ctx().request_repaint();
        }
        response
    }
}

/// 버튼을 누르는 패스에 글자 칸이 포커스를 놓지 않게 한다. egui는 칸 밖을 누르면 포커스를 푼다.
fn keep_focus<R>(ctx: &egui::Context, draw: impl FnOnce() -> R) -> R {
    let kept = ctx.options_mut(|o| {
        std::mem::replace(
            &mut o.input_options.surrender_focus_on,
            egui::SurrenderFocusOn::Never,
        )
    });
    let out = draw();
    ctx.options_mut(|o| o.input_options.surrender_focus_on = kept);
    out
}

fn show_secret_text(
    ui: &mut egui::Ui,
    theme: &Theme,
    input: Input<'_>,
    field: &mut SecretField,
    shown: bool,
) -> egui::Response {
    if !shown && takes_keys(ui.ctx(), field.id) {
        // egui의 가린 칸은 잘라내기에서 복사만 빼고 고른 글자를 지운다. OS의 암호 칸처럼 아무 일도 하지 않게 한다.
        ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Cut)));
    }
    // egui는 가린 칸만 `Password`로 알린다. 이 칸이 낸 출력만 고치도록 앞서 다른 칸이 낸 것은 빼 두었다 되돌린다.
    let earlier = ui.output_mut(|o| o.ime.take());
    let response = input.masked(!shown).show(ui, theme, &mut field.text);
    ui.output_mut(|o| match &mut o.ime {
        Some(ime) => ime.purpose = egui::IMEPurpose::Password,
        None => o.ime = earlier,
    });
    response
}

/// 이 패스의 키가 `id` 칸으로 간다. 누름은 같은 패스의 키보다 먼저 포커스를 옮긴다.
fn takes_keys(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.memory(|m| m.has_focus(id))
        || ctx
            .read_response(id)
            .is_some_and(|r| r.is_pointer_button_down_on() || r.clicked())
}

#[cfg(test)]
#[path = "tests/secret_input_tests.rs"]
mod tests;
