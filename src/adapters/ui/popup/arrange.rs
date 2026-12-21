//! 선언이 정하는 배치·포커스 규칙: 포커스를 받지 않는 팝업, 그립으로만 바꾸는 크기, 안내 열,
//! 위에 붙은 팝업이 차지한 띠.

use super::key_input::occlusion::PluginClip;
use super::{
    PopupAnchor, PopupDecl, PopupFit, PopupInstanceId, PopupKeyboard, PopupManager,
    PopupResizeHandle, PopupState, ResizeEdges,
};
use crate::state::pointer::webview_overlay::painted_box;
use tasty_type_geometry::length::LogicalPx;

/// 인스턴스가 선언에서 받아 두는 배치·포커스 값.
#[derive(Debug, Clone, Copy)]
pub(super) struct Arrange {
    /// 거짓이면 열거나 눌러도 키보드 포커스를 받지 않고 맨 앞으로 올라오지 않으며 다른 팝업 아래에 그린다.
    pub(super) takes_focus: bool,
    pub(super) resize_handle: PopupResizeHandle,
    pub(super) anchor: PopupAnchor,
    /// 범위가 좁을 때 접을지(Collapse), 줄일지(Shrink).
    pub(super) fit: PopupFit,
    /// 접힘 판정 경계를 범위 안쪽으로 띄우는지.
    pub(super) scope_inset: bool,
}

impl Arrange {
    /// 선언 없이 만든 팝업의 값.
    pub(super) const PLAIN: Self = Self {
        takes_focus: true,
        resize_handle: PopupResizeHandle::Edges,
        anchor: PopupAnchor::ScopeCenter,
        // 정의 없이 만든 시험용 팝업은 접지 않고 범위에 맞춰 줄인다.
        fit: PopupFit::Shrink,
        scope_inset: true,
    };

    pub(super) fn of(decl: &PopupDecl) -> Self {
        Self {
            takes_focus: decl.keyboard != PopupKeyboard::None,
            resize_handle: decl.resize_handle,
            anchor: decl.anchor,
            fit: decl.fit,
            scope_inset: decl.scope_inset,
        }
    }
}

/// 안내 열의 자리. 위쪽 경계와 가로 범위는 `rect`의 왼쪽·위·폭이다. 호출자가 프레임마다 정한다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoticeColumn {
    pub rect: egui::Rect,
    /// 안내 사이 간격.
    pub gap: LogicalPx,
}

impl PopupState {
    /// 이 위치에서 크기 조절을 시작하면 움직일 변. 그립만 쓰는 팝업은 오른쪽 아래 그립 안에서만 잡힌다.
    pub(super) fn resize_edges_at(&self, pos: egui::Pos2, band: LogicalPx) -> Option<ResizeEdges> {
        let rect = self.popup_rect();
        match self.arrange.resize_handle {
            PopupResizeHandle::Edges => super::draw::resize_edges_at(rect, pos, band.value()),
            PopupResizeHandle::Grip { size } => {
                let grip =
                    egui::Rect::from_min_max(rect.max - egui::Vec2::splat(size.value()), rect.max);
                grip.contains(pos).then_some(ResizeEdges {
                    left: false,
                    right: true,
                    top: false,
                    bottom: true,
                })
            }
        }
    }

    /// 같은 선언의 새 인스턴스를 만들 바탕. 위치·크기·선언 값은 복사하고 인스턴스 데이터는 비운다.
    /// 인스턴스 데이터는 진행 중인 읽기처럼 복제할 수 없는 값을 담을 수 있다.
    pub(super) fn fresh_copy(&self) -> Self {
        Self {
            id: self.id,
            instance: self.instance,
            instances: self.instances,
            ticket: None,
            title: self.title.clone(),
            open: self.open,
            scope_visible: self.scope_visible,
            painted: None,
            pos: self.pos,
            size: self.size,
            needed_size: self.needed_size,
            dragging: self.dragging,
            drag_offset: self.drag_offset,
            layout: self.layout.clone(),
            passive: self.passive,
            child_open: false,
            close_on_outside_click: self.close_on_outside_click,
            headless: self.headless,
            sticky_focus: self.sticky_focus,
            request_center: self.request_center,
            request_top: self.request_top,
            drag_handle: self.drag_handle,
            resizable: self.resizable,
            min_size: self.min_size,
            resizing: self.resizing,
            z_seq: self.z_seq,
            #[cfg(debug_assertions)]
            debug_z_seq: self.debug_z_seq,
            resize_start_rect: self.resize_start_rect,
            size_user_overridden: self.size_user_overridden,
            fullscreen_stage: self.fullscreen_stage,
            look: self.look,
            declared_look: self.declared_look,
            arrange: self.arrange,
            escape: self.escape,
            keyboard: self.keyboard,
            keymap: self.keymap,
            display: self.display,
            payload: super::PopupPayload::None,
        }
    }
}

impl PopupManager {
    /// 안내 열의 자리를 정한다. `None`이면 열에 놓을 팝업을 지금 위치에 둔다.
    pub fn set_notice_column(&mut self, column: Option<NoticeColumn>) {
        self.notice_column = column;
    }

    /// 열에 놓는 보이는 인스턴스를 연 순서로 위에서부터 쌓고, 차지한 사각형의 합을 돌려준다.
    /// 높이는 인스턴스의 지금 크기(직전 프레임에 잰 값)다.
    pub(super) fn place_column(&mut self, open_indices: &[usize]) -> Option<egui::Rect> {
        let column = self.notice_column?;
        let mut stacked: Vec<usize> = open_indices
            .iter()
            .copied()
            .filter(|&i| self.popups[i].arrange.anchor == PopupAnchor::Column)
            .collect();
        stacked.sort_by_key(|&i| self.popups[i].instance);
        let mut top = column.rect.top();
        let mut occupied: Option<egui::Rect> = None;
        for i in stacked {
            let popup = &mut self.popups[i];
            popup.pos = egui::pos2(column.rect.left(), top);
            // 폭은 열이 정한다. 그린 크기는 매 프레임 필요 크기에서 다시 구하므로 필요 크기의 폭을 바꾼다.
            popup.needed_size.x = column.rect.width();
            popup.size.x = column.rect.width();
            popup.request_center = false;
            popup.request_top = false;
            let rect = popup.popup_rect();
            occupied = Some(occupied.map_or(rect, |r| r.union(rect)));
            top = rect.bottom() + column.gap.value();
        }
        occupied
    }

    /// 범위 위쪽에 붙은 보이는 팝업이 차지한 사각형. 다른 배치(안내 열)가 이 띠를 피한다.
    pub fn reserved_top_bands(&self) -> Vec<egui::Rect> {
        self.popups
            .iter()
            .filter(|p| p.open && p.scope_visible && p.arrange.anchor == PopupAnchor::ScopeTop)
            .map(|p| p.popup_rect())
            .collect()
    }

    /// 포커스를 받지 않는 보이는 팝업이 이 논리 위치를 덮는지. 직전 프레임에 그린 자리로 판정한다.
    /// 멈춘 창은 이 팝업(복원 안내)에만 포인터를 준다. 평소 포인터 대상은 `MainViewState::pointer_layer`가 정한다.
    pub fn quiet_popup_covers(&self, pos: egui::Pos2) -> bool {
        self.popups.iter().any(|p| {
            p.open && p.scope_visible && !p.arrange.takes_focus && p.popup_rect().contains(pos)
        })
    }

    /// plugin 팝업을 WebView의 구멍으로 보이는지. 참이면 WebView를 숨기지 않고 오버레이 대상에도 넣지 않는다.
    /// 구멍·오버레이 대상·가림 캐시(`MainViewState::plugin_popup_open`)가 모두 이 판정을 쓴다.
    ///
    /// 열린 인스턴스의 선언이 키를 받지 않고, 바깥 클릭으로 닫히지 않으며, 마지막 배치(`paint`)에서 범위를 덮지 않을
    /// 때만 참이다. 구멍 밖의 페이지는 입력을 직접 받으므로, 덮거나 바깥 클릭으로 닫히는 팝업은 페이지의 입력을
    /// host로 돌리는 오버레이 대상이어야 한다.
    pub(crate) fn plugin_cuts_webview_hole(
        &self,
        id: u64,
        paint: &super::key_input::occlusion::PopupPaint,
    ) -> bool {
        let node = super::key_input::focus::PopupNode::Plugin(id);
        let Some(input) = self.input_node(node, paint) else {
            return false;
        };
        let owner = self.plugin_node_key(id).map(|key| (node, key));
        !input.takes_focus
            && !input.policy.close_outside
            && !paint.plugin.covers.iter().any(|cover| cover.owner == owner)
    }

    /// WebView에 구멍으로 보이는 팝업의 그림 사각형(logical px). host 팝업은 포커스를 받지 않는 것, plugin 팝업은
    /// [`Self::plugin_cuts_webview_hole`]이 고른 것이다. native WebView는 숨김·bounds·키보드 포커스를 그대로 두고
    /// 이 부분만 그림과 포인터에서 빼서 팝업이 보이게 한다. host 팝업은 마지막으로 그린 상자를 읽는다. plugin 팝업의 자리는 마지막 배치(`paint`)에서 읽고, 그
    /// 뒤에 닫힌 인스턴스는 뺀다. 아직 보이게 그리지 않은 팝업도 뺀다. 그 프레임에 페이지를 먼저 잘라 내면 팝업 대신
    /// 창의 바탕색이 드러난다.
    ///
    /// 상자 바깥에 테두리를 그리는 팝업은 소속 범위로 자른 테두리까지 넣는다(`outlined_box`). 접힌 plugin 팝업은 범위보다
    /// 큰 프레임을 범위에서 잘라 그리므로 사각형도 자르고, 남는 부분이 없으면 뺀다. host의 포인터 판정에는 쓰지 않는다.
    /// `pixels_per_point`는 그릴 때의 배율이다.
    pub(crate) fn quiet_popup_rects(
        &self,
        paint: &super::key_input::occlusion::PopupPaint,
        pixels_per_point: f32,
    ) -> Vec<egui::Rect> {
        let border = crate::theme::theme().border_width;
        let painted = |rect: egui::Rect, outline_scope: Option<egui::Rect>| match outline_scope {
            Some(scope) => crate::state::pointer::webview_overlay::outlined_box(
                rect,
                border,
                scope,
                pixels_per_point,
            ),
            None => rect,
        };
        let plugin = paint.plugin.boxes.iter().filter_map(|shown| {
            let (super::key_input::focus::PopupNode::Plugin(id), _) = shown.live_owner(self)?
            else {
                return None;
            };
            if !self.plugin_cuts_webview_hole(id, paint) {
                return None;
            }
            match *paint.plugin_clips.get(&id)? {
                PluginClip::Outlined(scope) => Some(painted(shown.rect, Some(scope))),
                PluginClip::Collapsed(scope) => {
                    let shown = painted_box(shown.rect, pixels_per_point)
                        .intersect(painted_box(scope, pixels_per_point));
                    shown.is_positive().then_some(shown)
                }
            }
        });
        self.popups
            .iter()
            .filter(|p| p.open && p.scope_visible && !p.arrange.takes_focus)
            .filter_map(|p| {
                // 접힌 팝업은 보기 버튼 프레임의 테두리를 안쪽에 그린다.
                let collapsed = matches!(p.display, super::display::PopupDisplay::Collapsed(_));
                let scope = paint.host_outline_scopes.get(&p.instance);
                let scope = scope.copied().filter(|_| !collapsed);
                Some(painted(p.painted?, scope))
            })
            .chain(plugin)
            .collect()
    }

    /// 포커스를 받지 않는 인스턴스인지. 없는 인스턴스는 거짓이다.
    pub(super) fn never_focused(&self, iid: PopupInstanceId) -> bool {
        self.instance(iid).is_some_and(|p| !p.arrange.takes_focus)
    }
}
