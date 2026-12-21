//! egui 0.37이 바꾼 기본값 중 Tasty가 따르지 않는 것. 모양과 입력 동작을 egui 0.31.1 때와 같게 둔다.
//!
//! egui `Context`를 만드는 곳(본체 창, 갤러리, egui-mesh 플러그인)은 [`keep_defaults`]를 한 번 부른다.
//! `Visuals::dark`·`light`에서 다시 시작하는 곳은 [`keep_visuals`]도 부른다.

use egui::scroll_area::{DragScroll, ScrollSource};
use egui::{Color32, CornerRadius, FontFamily, FontId, TextStyle, epaint};

/// 내용을 끌어 스크롤하지 않는 `ScrollArea` 설정. 휠과 스크롤바는 그대로 쓴다. 글자·행 선택과 파일 끌기가
/// 스크롤과 겹치지 않게 한다.
pub const NO_DRAG_SCROLL: ScrollSource = ScrollSource {
    scroll_bar: true,
    drag: DragScroll::Never,
    mouse_wheel: true,
};

/// 기본값을 되돌린 새 `Context`. 시험도 이것으로 만들어 제품과 같은 설정에서 잰다.
pub fn new_context() -> egui::Context {
    let ctx = egui::Context::default();
    keep_defaults(&ctx);
    ctx
}

/// 새 `Context`의 입력·스타일 기본값을 되돌린다. 테마는 이 뒤에 적용한다.
pub fn keep_defaults(ctx: &egui::Context) {
    ctx.options_mut(|options| {
        // 종료 단축키와 창 테마는 Tasty가 처리한다. egui가 키를 먼저 쓰거나 창 테마를 바꾸지 않게 한다.
        options.quit_shortcuts.clear();
        options.sync_window_theme = false;
        // 바깥을 누르는 순간 입력란이 포커스를 놓는다. 클릭이 끝날 때까지 기다리지 않는다.
        options.input_options.surrender_focus_on = egui::SurrenderFocusOn::Presses;
    });
    ctx.style_mut_of(egui::Theme::Dark, |style| keep_style(style, true));
    ctx.style_mut_of(egui::Theme::Light, |style| keep_style(style, false));
}

fn keep_style(style: &mut egui::Style, dark: bool) {
    for (text_style, size, family) in [
        (TextStyle::Body, 12.5, FontFamily::Proportional),
        (TextStyle::Button, 12.5, FontFamily::Proportional),
        (TextStyle::Monospace, 12.0, FontFamily::Monospace),
    ] {
        style
            .text_styles
            .insert(text_style, FontId::new(size, family));
    }
    style.animation_time = 1.0 / 12.0;
    style.compact_menu_style = false;
    style.interaction.resize_grab_radius_side = 5.0;

    let spacing = &mut style.spacing;
    spacing.button_padding = egui::vec2(4.0, 1.0);
    spacing.interact_size.y = 18.0;
    // 스크롤 영역 끝을 흐리지 않고, 끝을 넘겨 끌리지도 않는다.
    spacing.scroll.fade.strength = 0.0;
    spacing.scroll.kinetic.rubber_band = false;

    keep_visuals(&mut style.visuals, dark);
}

/// `Visuals::dark`·`light`의 새 기본값을 되돌린다.
pub fn keep_visuals(visuals: &mut egui::Visuals, dark: bool) {
    visuals.handle_shape = egui::style::HandleShape::Circle;
    // 조합 중인 글자는 선택한 글자와 같은 모양으로 보인다.
    visuals.ime_composition.legacy_visuals = true;
    // 끈 위젯과 약한 글자는 투명해지지 않고 배경색 쪽으로 흐려진다.
    visuals.fade_towards_background = true;
    // 글리프를 힌팅하지 않고 정수 픽셀에 둔다. 글자 크기와 폭, 커닝과 합자가 없는 것, 농도 곡선도 이전과 같다.
    visuals.text_options.font_hinting = false;
    visuals.text_options.subpixel_binning = false;
    visuals.text_options.legacy_layout = true;
    visuals.text_options.color_transfer_function = epaint::FontColorTransferFunction::Gamma(0.55);

    let widgets = &mut visuals.widgets;
    for (widget, radius, expansion) in [
        (&mut widgets.noninteractive, 2, 0.0),
        (&mut widgets.inactive, 2, 0.0),
        (&mut widgets.hovered, 3, 1.0),
        (&mut widgets.active, 2, 1.0),
        (&mut widgets.open, 2, 0.0),
    ] {
        widget.corner_radius = CornerRadius::same(radius);
        widget.expansion = expansion;
    }
    if dark {
        #[expect(
            clippy::disallowed_methods,
            reason = "egui's own defaults of 0.31, not a theme color"
        )]
        let gray = Color32::from_gray;
        widgets.inactive.weak_bg_fill = gray(60);
        widgets.inactive.fg_stroke.color = gray(180);
        widgets.hovered.weak_bg_fill = gray(70);
        widgets.hovered.fg_stroke.color = gray(240);
        widgets.active.weak_bg_fill = gray(55);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.31.1의 값이다. 판을 올리면 egui가 새로 바꾼 값이 여기에 들어오는지 함께 본다.
    #[test]
    fn a_new_context_keeps_the_input_and_style_values_tasty_was_built_on() {
        let ctx = egui::Context::default();
        keep_defaults(&ctx);
        ctx.options(|o| {
            assert!(o.quit_shortcuts.is_empty());
            assert!(!o.sync_window_theme);
            assert_eq!(
                o.input_options.surrender_focus_on,
                egui::SurrenderFocusOn::Presses
            );
        });
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let style = ctx.style_of(theme);
            assert_eq!(style.animation_time, 1.0 / 12.0);
            assert_eq!(style.spacing.button_padding, egui::vec2(4.0, 1.0));
            assert_eq!(style.spacing.interact_size, egui::vec2(40.0, 18.0));
            assert_eq!(style.interaction.resize_grab_radius_side, 5.0);
            assert_eq!(style.spacing.scroll.fade.strength, 0.0);
            assert_eq!(style.text_styles[&TextStyle::Body].size, 12.5);
            assert_eq!(style.visuals.widgets.hovered.expansion, 1.0);
            assert_eq!(style.visuals.widgets.hovered.corner_radius.nw, 3);
            assert!(!style.visuals.text_options.font_hinting);
            assert!(style.visuals.text_options.legacy_layout);
            assert!(style.visuals.ime_composition.legacy_visuals);
            assert!(style.visuals.fade_towards_background);
        }
    }

    /// Cmd/Ctrl+Q는 egui가 먼저 쓰지 않고 Tasty의 단축키 판정까지 간다.
    #[test]
    fn egui_neither_takes_the_quit_key_nor_asks_to_close() {
        let ctx = egui::Context::default();
        keep_defaults(&ctx);
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Q,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..Default::default()
        };
        let mut output = ctx.run_pass(input, |_| {});
        output.textures_delta.clear();
        assert!(ctx.input(|i| i.key_pressed(egui::Key::Q)));
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(commands.is_empty(), "{commands:?}");
    }
}
