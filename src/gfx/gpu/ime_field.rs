//! egui collapses a TextEdit's preedit selection when it loses widget focus. Keep that
//! range for a continuation addressed to the same live node, without moving window focus.
use crate::state::{MainViewState, focusing::focus_node::FocusedNode};
use egui::{Context, Event, ImeEvent, text::CCursorRange, text_edit::TextEditState};

impl super::GpuState {
    /// End egui-winit's composition even when the addressed field has disappeared.
    pub(crate) fn discard_ime_end(&mut self) {
        let queued = self.egui_state.egui_input().events.len();
        self.egui_state.ime_event_disable();
        self.egui_state.egui_input_mut().events.truncate(queued);
        self.ime_field = None;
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
            Event::Ime(ImeEvent::Preedit(_)) => Some(true),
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
