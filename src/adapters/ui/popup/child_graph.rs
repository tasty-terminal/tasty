use super::{PopupAction, PopupCx, PopupDef, PopupPayload};
use crate::runtime::engine::engine_read::EngineRead;
pub(crate) const ID: super::PopupId = "child_graph";

pub(crate) fn draw(
    ui: &mut egui::Ui,
    catalog: std::sync::Arc<crate::adapters::ui::surface::child_graph::catalog::Catalog>,
    handle: impl FnOnce(crate::adapters::ui::surface::workflow_graph::WorkflowAction) -> bool,
    engine: &EngineRead<'_>,
    cx: &mut PopupCx<'_>,
) -> PopupAction {
    let PopupPayload::ChildGraph(view) = cx.payload else {
        return PopupAction::Close;
    };
    if view.takes_escape()
        && !super::child_popup_open(ui.ctx(), cx.instance)
        && cx.keys.consume(super::key_input::keys::BasicKey::Escape)
    {
        view.back();
        return PopupAction::None;
    }
    if let Some(action) = view.draw(ui, engine, false, &catalog)
        && handle(action)
    {
        return PopupAction::Close;
    }
    PopupAction::None
}

pub(crate) fn request(sid: u32, full_tree: bool) -> crate::intent::OpenRequest {
    crate::intent::OpenRequest::new(ID, super::PopupScope::Surface(sid))
        .with_payload(PopupPayload::ChildGraph(Box::new(
            crate::adapters::ui::surface::child_graph::ChildView::new(Some(sid), full_tree),
        )))
        .centered()
        .focused()
}

pub(super) fn definition(unzoomed: &crate::theme::Theme) -> PopupDef {
    use super::defs::host_decl;
    use super::{
        PopupChrome, PopupDecl, PopupDragHandle, PopupKeyboard, PopupOutsideClick, PopupShell,
        popup_size,
    };
    PopupDef {
        id: super::child_graph::ID,
        keymap: None,
        decl: PopupDecl {
            // 그래프 pan 드래그가 창 밖에서 끝나는 일이 흔하다 — 바깥 클릭으로
            // 닫으면 보던 그래프가 사라진다.
            outside_click: PopupOutsideClick::Unfocus,
            sticky_focus: false,
            chrome: PopupChrome::TitleBar,
            drag_handle: PopupDragHandle::TitleBar,
            resizable: true,
            min_size: Some(graph_popup_min_size()),
            // 시안 바탕이 bg-panel 이다. surface-raised 위에서는 검색 칸의 input-bg·input-border 가 바탕과 같아진다.
            shell: PopupShell::Panel,
            // 검색 입력칸이 글자를 편집한다.
            keyboard: PopupKeyboard::Text,
            instances: super::PopupInstances::PerScopeTarget,
            // sizer가 배율을 적용한 토큰으로 크기를 계산한다.
            ..host_decl(popup_size(egui::vec2(
                unzoomed.graph_child_popup_width().value(),
                unzoomed.graph_child_popup_height().value(),
            )))
        },
        title_key: "child_graph.title",
        fullscreen_stage: None,
        title_fn: None,
        sizer: Some(|_, _, _| {
            let th = crate::theme::theme();
            egui::vec2(
                th.graph_child_popup_width().value(),
                th.graph_child_popup_height().value(),
            )
        }),
        drag_region: None,
        on_open: None,
        draw_fn: |ui, state, engine, cx| {
            super::child_graph::draw(
                ui,
                state.child_graph_catalog.clone(),
                |action| {
                    use crate::adapters::ui::surface::workflow_graph::WorkflowAction;
                    match action {
                        WorkflowAction::OpenSession(id) => state.reveal_surface(engine, id),
                        WorkflowAction::Answer(intent) => {
                            state.dispatch_intent(intent.from_user_menu("child_graph"));
                            false
                        }
                    }
                },
                engine,
                cx,
            )
        },
        #[cfg(debug_assertions)]
        debug_payload: None,
        on_close: None,
    }
}

pub(super) fn graph_popup_min_size() -> super::PopupSize {
    let (w, h) = tasty_ui_widgets::GRAPH_POPUP_MINIMUM;
    super::popup_size(egui::vec2(w.value(), h.value()))
}
