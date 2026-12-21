//! Display layout picker. The owning App resolves requests against live engine bindings.
use super::super::{PopupAction, PopupPayload, PopupScope};
use crate::app::display::Request;
use crate::i18n::{t, t_fmt};
use crate::state::MainViewState;
use crate::state::display::DisplayList;
use tasty_ui_widgets::{DisplayChoice as Choice, display_picker as picker};
pub(crate) const ID: &str = "display_windows";

pub(crate) fn open(state: &mut MainViewState) {
    state.dispatch_intent(
        crate::intent::UiIntent::OpenPopup(
            crate::intent::OpenRequest::new(ID, PopupScope::Window)
                .centered()
                .focused(),
        )
        .from_user_shortcut("display_windows"),
    );
}
pub(crate) fn size(
    state: &MainViewState,
    _: &crate::runtime::engine::engine_read::EngineRead<'_>,
    _: &PopupPayload,
) -> egui::Vec2 {
    let n = state.dialogs.displays.rows.len();
    egui::vec2(
        440.,
        if n == 0 {
            204.
        } else {
            (110. + n as f32 * 54.).clamp(164., 360.)
        },
    )
}

pub(crate) fn draw(ui: &mut egui::Ui, list: &mut DisplayList) -> PopupAction {
    let th = crate::theme::theme();
    let choice = picker(
        ui,
        &th,
        &list.rows,
        &mut list.delete,
        t,
        t_fmt,
        |ui, rect, c| {
            crate::adapters::ui::chrome::icons::TRASH
                .image(rect.height(), c)
                .paint_at(ui, rect)
        },
    );
    let Some(choice) = choice else {
        return PopupAction::None;
    };
    let (request, action) = match choice {
        Choice::Open(id) => (Request::Open(id), PopupAction::Close),
        Choice::New => (Request::New, PopupAction::Close),
        Choice::Delete(id) => (Request::Delete(id), PopupAction::None),
    };
    list.pending = Some(request);
    action
}
