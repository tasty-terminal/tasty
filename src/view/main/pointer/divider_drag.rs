//! Pane/Surface 분할 divider 의 드래그 상태.
//!
//! `MainView::dragging_divider` 가 보관. mouse 핸들러에서 사용.

use crate::view::ui::View;
use tasty_model::DividerInfo;

/// Tracks an active divider drag operation.
#[derive(Clone, Copy)]
pub(crate) struct DividerDrag {
    pub info: DividerInfo,
    pub sequence: u64,
}

impl super::super::MainView {
    /// Losing the pointer or entering chrome ends the gesture at its last valid displayed ratio.
    /// Only stale targets and rejected commits roll back a preview.
    pub(in super::super) fn finish_divider_drag(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ) -> bool {
        let Some(drag) = self.dragging_divider.take() else {
            return false;
        };
        if let Some(commit) = self.state.layout_previews.finish(engine, drag.sequence) {
            self.state.dispatch_intent(
                crate::intent::Intent::CommitDivider(commit).from_user_menu("divider_drag"),
            );
        }
        self.mark_drag_boundary();
        self.mark_dirty();
        true
    }

    /// 끌기를 취소하고 미리보기 전 비율로 되돌린다. 되돌린 크기도 쓰로틀 간격을 기다리지 않는다.
    pub(crate) fn cancel_divider_drag(&mut self) {
        let Some(drag) = self.dragging_divider.take() else {
            return;
        };
        self.state.layout_previews.cancel(drag.sequence);
        self.mark_drag_boundary();
        self.mark_dirty();
    }

    /// 끌기의 첫 크기와 마지막 크기가 쓰로틀 간격을 기다리지 않게 한다.
    pub(in super::super) fn mark_drag_boundary(&mut self) {
        self.state.dispatch_intent(
            crate::intent::Intent::Frame(
                crate::app::frame::frame_effect::GeometryEffect::DragBoundary.into(),
            )
            .from_user_menu("divider_drag"),
        );
    }
}
