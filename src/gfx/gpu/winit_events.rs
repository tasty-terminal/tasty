//! Hands window events to egui-winit and settles what it adds with
//! [`tasty_key_match::egui_events`], which brings egui-winit 0.37's events back to 0.31's.
use tasty_key_match::egui_events::{is_unused_window_event, settle_window_event};

/// Hands a window event to egui-winit and settles the events it adds.
pub(super) fn feed(
    state: &mut egui_winit::State,
    window: &winit::window::Window,
    event: &winit::event::WindowEvent,
) -> (bool, bool) {
    if is_unused_window_event(event) {
        return (false, false);
    }
    let from = state.egui_input().events.len();
    let response = state.on_window_event(window, event);
    let mut events = std::mem::take(&mut state.egui_input_mut().events);
    settle_window_event(&mut events, from, event, || state.clipboard_text());
    state.egui_input_mut().events = events;
    (response.consumed, response.repaint)
}

/// egui가 지금 누른 것으로 보는 수식 키. 아직 넘기지 않은 입력의 마지막 변경이 우선한다.
/// 그 뒤에 창 포커스 상실이 있으면 다음 패스의 egui처럼 비운 것으로 본다.
pub(crate) fn egui_modifiers(ctx: &egui::Context, input: &egui::RawInput) -> egui::Modifiers {
    let pending = input.events.iter().rev().find_map(|event| match event {
        egui::Event::ModifiersChanged(modifiers) => Some(*modifiers),
        egui::Event::WindowFocused(false) => Some(egui::Modifiers::NONE),
        _ => None,
    });
    pending.unwrap_or_else(|| ctx.input(|i| i.modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers};

    /// egui-winit clears its own modifiers on a focus loss but queues only `WindowFocused(false)`;
    /// egui clears its copy when the next pass reads that event.
    #[test]
    fn a_pending_focus_loss_clears_the_modifiers_seen_before_the_pass() {
        let ctx = tasty_egui_theme::new_context();
        let input = |events| egui::RawInput {
            events,
            ..Default::default()
        };
        let cmd = Modifiers::COMMAND;
        ctx.run_pass(input(vec![Event::ModifiersChanged(cmd)]), |_| {})
            .textures_delta
            .clear();
        assert_eq!(egui_modifiers(&ctx, &input(vec![])), cmd);
        let away_and_back = input(vec![
            Event::WindowFocused(false),
            Event::WindowFocused(true),
        ]);
        assert_eq!(egui_modifiers(&ctx, &away_and_back), Modifiers::NONE);
        let after_change = input(vec![
            Event::ModifiersChanged(cmd),
            Event::WindowFocused(false),
            Event::WindowFocused(true),
        ]);
        assert_eq!(egui_modifiers(&ctx, &after_change), Modifiers::NONE);
        let pressed_again = input(vec![
            Event::WindowFocused(false),
            Event::ModifiersChanged(cmd),
        ]);
        assert_eq!(egui_modifiers(&ctx, &pressed_again), cmd);
    }
}
