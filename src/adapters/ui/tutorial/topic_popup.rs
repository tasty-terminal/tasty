//! Register the topic picker with the host popup and keyboard routes.
use crate::adapters::ui::popup::{PopupAction, PopupCx, key_input::keys::BasicKey};
use crate::state::MainViewState;
pub use tasty_tutorial::tutorial_topics_default_size;

pub const TUTORIAL_TOPICS_POPUP_ID: &str = "tutorial_topics";

pub fn draw_tutorial_topics_popup(
    ui: &mut egui::Ui,
    tutorial: &mut tasty_tutorial::TutorialRuntime,
    history: &mut super::History,
    cx: &mut PopupCx<'_>,
) -> PopupAction {
    if !tutorial.catalog_loaded {
        history.open_catalog(tutorial);
    }
    let keys = tasty_tutorial::TopicKeys {
        left: cx.keys.consume(BasicKey::Left),
        right: cx.keys.consume(BasicKey::Right),
        down: cx.keys.consume(BasicKey::Down),
        up: cx.keys.consume(BasicKey::Up),
        confirm: cx.keys.consume(BasicKey::Confirm),
    };
    if tasty_tutorial::draw_topics(ui, &crate::theme::theme(), tutorial, keys) {
        PopupAction::Close
    } else {
        PopupAction::None
    }
}

/// Every catalog close path clears only its load latch, never a queued start.
pub fn on_close(
    _ctx: &egui::Context,
    state: &mut MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    _closed: &crate::adapters::ui::popup::ClosedPopup,
) {
    state.tutorial.catalog_loaded = false;
}

#[cfg(test)]
#[path = "tests/topic_popup_tests.rs"]
mod tests;
