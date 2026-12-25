//! egui collapses a TextEdit's preedit selection when it loses widget focus. Keep that
//! range for a continuation addressed to the same live node, without moving window focus.
use crate::state::{MainViewState, focusing::focus_node::FocusedNode};
use egui::{Context, Event, ImeEvent, text::CCursorRange, text_edit::TextEditState};

impl super::GpuState {
    /// End the composition of a field that no longer receives it. Its letters stay as a selection.
    pub(crate) fn discard_ime_end(&mut self) {
        if let Some(field) = self.ime_field.take() {
            end_composition(&self.egui_ctx, field.widget);
        }
    }
}

/// egui ends a composition by itself only with an empty preedit, which deletes the letters, or when
/// the field loses focus. A field that keeps its focus gets a state without the composition here,
/// so a late empty preedit cannot delete them.
fn end_composition(ctx: &Context, widget: egui::Id) {
    let Some(old) = TextEditState::load(ctx, widget) else {
        return;
    };
    let mut state = TextEditState::default();
    state.cursor = old.cursor;
    state.set_undoer(old.undoer());
    state.store(ctx, widget);
}

/// What egui-winit does with the window's IME when a text field reports its caret. Two things stay
/// as they were before egui 0.37:
/// - a focus request does not restart the IME. [`draw`] and the popups ask for focus on passes in
///   the middle of a composition, and a restart would drop the letters being composed.
/// - the candidate window stands at the field, not at the caret inside it.
///
/// The purpose passes through as the field set it: `Password` from a
/// [`tasty_ui_widgets::SecretInput`], hidden or shown, and `Normal` from every other field.
pub(super) fn keep_ime_output(output: &mut egui::PlatformOutput) {
    if let Some(ime) = &mut output.ime {
        ime.should_interrupt_composition = false;
        ime.cursor_rect = ime.rect;
    }
}

pub(super) struct Field {
    owner: FocusedNode,
    widget: egui::Id,
    range: CCursorRange,
}

pub(super) fn draw(
    field: &mut Option<Field>,
    ctx: &Context,
    state: &mut MainViewState,
    ui: &mut impl FnMut(&Context, &mut MainViewState),
) {
    let Some((owner, focus_moved)) = state.segment_ime else {
        return ui(ctx, state);
    };
    // One pass can contain a commit immediately followed by the next syllable.
    let composing = ctx.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            Event::Ime(ImeEvent::Preedit { .. }) => Some(true),
            Event::Ime(ImeEvent::Commit(_)) => Some(false),
            _ => None,
        })
    });
    let Some(composing) = composing else {
        return ui(ctx, state);
    };
    let previous = ctx.memory(|m| m.focused());
    let held = field.as_ref().filter(|f| f.owner == owner && focus_moved);
    let restore = held.map(|f| f.widget);
    if let Some(f) = held
        && let Some(mut text) = TextEditState::load(ctx, f.widget)
    {
        text.cursor.set_char_range(Some(f.range));
        text.store(ctx, f.widget);
        ctx.memory_mut(|m| m.request_focus(f.widget));
    }
    ui(ctx, state);
    if composing {
        *field = ctx.memory(|m| m.focused()).and_then(|widget| {
            let range = TextEditState::load(ctx, widget)?.cursor.char_range()?;
            Some(Field {
                owner,
                widget,
                range,
            })
        });
    } else {
        *field = None;
    }
    if let Some(widget) = restore
        && previous != Some(widget)
    {
        ctx.memory_mut(|m| {
            m.surrender_focus(widget);
            if let Some(previous) = previous {
                m.request_focus(previous);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preedit(text: &str) -> Event {
        Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            active_range_chars: None,
        })
    }

    fn pass(ctx: &Context, widget: egui::Id, text: &mut String, event: Option<Event>) {
        let input = egui::RawInput {
            events: event.into_iter().collect(),
            ..Default::default()
        };
        let mut output = ctx.run_pass(input, |ctx| {
            ctx.root_ui(|ui| {
                ui.add(egui::TextEdit::singleline(text).id(widget))
                    .request_focus();
            });
        });
        output.textures_delta.clear();
    }

    /// 받을 곳을 잃은 조합은 글자를 남기고 끝난다. 늦게 온 빈 조합이 그 글자를 지우지 않고, 다음 입력은
    /// 선택된 글자를 바꾼다.
    #[test]
    fn a_dropped_composition_leaves_its_letters_selected() {
        for discard in [false, true] {
            let ctx = tasty_egui_theme::new_context();
            let widget = egui::Id::unique("field");
            let mut text = String::from("가");
            pass(&ctx, widget, &mut text, None);
            pass(&ctx, widget, &mut text, Some(preedit("나")));
            let before = text.clone();
            assert!(before.contains('나') && before.contains('가'), "{before}");
            if discard {
                end_composition(&ctx, widget);
            }
            pass(&ctx, widget, &mut text, Some(preedit("")));
            if discard {
                assert_eq!(text, before, "a late empty preedit deletes nothing");
                pass(&ctx, widget, &mut text, Some(Event::Text("x".into())));
                assert_eq!(text, before.replace('나', "x"));
            } else {
                assert_eq!(text, "가", "egui itself deletes the letters");
            }
        }
    }

    #[test]
    fn the_caret_output_neither_restarts_nor_moves_the_ime() {
        let field = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 18.0));
        let caret = egui::Rect::from_min_size(egui::pos2(70.0, 20.0), egui::vec2(1.0, 18.0));
        let mut output = egui::PlatformOutput {
            ime: Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Password,
                rect: field,
                cursor_rect: caret,
                should_interrupt_composition: true,
            }),
            ..Default::default()
        };
        keep_ime_output(&mut output);
        let ime = output.ime.expect("the field still reports its caret");
        assert!(!ime.should_interrupt_composition);
        assert_eq!(ime.cursor_rect, field);
    }

    /// The purpose of the last IME output for the platform, with `focus` focused among an ordinary
    /// field, a secret field and another ordinary field.
    fn purpose_with_focus(focus: &str, shown: bool) -> Option<egui::IMEPurpose> {
        use tasty_ui_widgets::{Input, SecretField, SecretInput};
        let id = |name: &str| egui::Id::unique(name);
        let ctx = tasty_egui_theme::new_context();
        let theme = tasty_themes::mocha_fallback();
        let (mut before, mut after) = (String::from("a"), String::from("b"));
        let mut secret = SecretField::new(id("secret"));
        secret.fill("correct horse");
        secret.set_shown(shown);
        ctx.memory_mut(|m| m.request_focus(id(focus)));
        let mut last = None;
        for _ in 0..2 {
            let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|ui| {
                    Input::new().id(id("before")).show(ui, &theme, &mut before);
                    SecretInput::new("Show", "Hide").show(ui, &theme, &mut secret);
                    Input::new().id(id("after")).show(ui, &theme, &mut after);
                });
            });
            output.textures_delta.clear();
            let mut platform = output.platform_output;
            keep_ime_output(&mut platform);
            last = platform.ime;
        }
        last.map(|ime| ime.purpose)
    }

    #[test]
    fn only_a_secret_field_tells_the_ime_it_is_a_password() {
        for shown in [false, true] {
            assert_eq!(
                purpose_with_focus("secret", shown),
                Some(egui::IMEPurpose::Password),
                "shown: {shown}"
            );
            for ordinary in ["before", "after"] {
                assert_eq!(
                    purpose_with_focus(ordinary, shown),
                    Some(egui::IMEPurpose::Normal),
                    "{ordinary}, shown: {shown}"
                );
            }
        }
    }
}
