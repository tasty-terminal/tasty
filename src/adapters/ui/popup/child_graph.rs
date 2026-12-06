use super::{PopupAction, PopupCx, PopupPayload};
use crate::runtime::engine_read::EngineRead;
pub(crate) const ID: super::PopupId = "child_graph";

pub(crate) fn draw(
    ui: &mut egui::Ui,
    state: &mut crate::state::MainViewState,
    engine: &EngineRead<'_>,
    cx: &mut PopupCx<'_>,
) -> PopupAction {
    let PopupPayload::ChildGraph(view) = cx.payload else {
        return PopupAction::Close;
    };
    if view.takes_escape()
        && !super::child_popup_open(ui.ctx(), cx.instance)
        && cx.keys.consume(super::keys::BasicKey::Escape)
    {
        view.back();
        return PopupAction::None;
    }
    if let Some(sid) = view.draw(ui, engine, false)
        && state.reveal_surface(engine, sid)
    {
        return PopupAction::Close;
    }
    PopupAction::None
}

pub(crate) fn request(sid: u32) -> crate::intent::OpenRequest {
    crate::intent::OpenRequest::new(ID, super::PopupScope::Surface(sid))
        .with_payload(PopupPayload::ChildGraph(Box::new(
            crate::adapters::ui::surface::child_graph::ChildView::new(Some(sid), false),
        )))
        .centered()
        .focused()
}
