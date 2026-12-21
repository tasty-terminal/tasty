//! 이동과 뗌은 버튼을 누른 노드가 계속 받는다.
use super::*;
use crate::state::mesh_frames::MeshSide;
use crate::state::pointer::pointer_grabs::{EndedPress, report_button_code};

/// 잡은 노드가 최소화한 surface 잎인지.
fn hit_body_minimized(
    engine: &EngineRead<'_>,
    hit: crate::input::tree::pointer::PointerHit,
) -> bool {
    let crate::input::tree::pointer::PointerHit::Surface(key) = hit else {
        return false;
    };
    let index = engine.tree_snapshot();
    index
        .address_of(key)
        .and_then(|address| engine.surface_at(address, key))
        .is_some_and(|leaf| engine.live.suppresses_body_input(leaf.descriptor().id))
}

impl MainView {
    pub(in crate::view::main) fn cancel_button(&mut self, button: MouseButton) {
        if button == MouseButton::Left {
            if let Some(drag) = self.dragging_divider.take() {
                self.state.layout_previews.cancel(drag.sequence);
            }
            self.left_mouse_down = false;
            self.left_select_bypass = false;
            self.link_click_consumed = false;
            if let Some(selection) = &mut self.presentation.selection.mouse {
                selection.dragging = false;
            }
        } else if button == MouseButton::Right {
            self.right_link_press = None;
        }
        self.mark_dirty();
    }

    /// 사라진 노드는 같은 id가 다시 나타나도 이 버튼을 되찾지 않는다.
    pub(super) fn discard_hidden_grab(
        &mut self,
        engine: &EngineRead<'_>,
        button: MouseButton,
    ) -> bool {
        let grabs = &self.state.pointer_grabs;
        if !matches!(grabs.of(button), Some(Grab::Content { .. } | Grab::Mesh(_))) {
            return false;
        }
        // 잡은 뒤 그 surface 를 최소화했으면 잡기를 취소한다. 본문이 사라진 것과 같다.
        if !self.mouse_overlay_open()
            && grabs.node_of(button).is_some_and(|hit| {
                hit.capture_visible(&self.state, engine) && !hit_body_minimized(engine, hit)
            })
        {
            return false;
        }
        self.state.pointer_grabs.cancel(button);
        self.cancel_button(button);
        true
    }

    pub(in crate::view::main) fn cancel_hidden_drags(&mut self, engine: &EngineRead<'_>) {
        for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            self.discard_hidden_grab(engine, button);
        }
    }

    pub(super) fn move_grab(
        &mut self,
        engine: &EngineRead<'_>,
        button: MouseButton,
        grab: Grab,
        x: f32,
        y: f32,
    ) {
        self.state.pending_resize_cursor = None;
        if self.hovered_link.take().is_some() {
            self.mark_dirty();
        }
        if self.discard_hidden_grab(engine, button) {
            self.update_mesh_hover(None);
            return;
        }
        match grab {
            Grab::Mesh(_) if self.forward_mesh_move(engine, x, y) => return,
            Grab::Content { report: Some(sid) } => {
                let mode = engine
                    .find_terminal_by_id(sid)
                    .map(|t| self.effective_click_tracking(engine, sid, t.mouse_tracking()));
                if matches!(
                    mode,
                    Some(
                        tasty_terminal::MouseTrackingMode::AllMotion
                            | tasty_terminal::MouseTrackingMode::CellMotion
                    )
                ) && let Some(code) = report_button_code(button)
                {
                    let (col, row) = self.mouse_cell_for_report(engine, sid, x, y);
                    if self.last_mouse_report_cell != Some((sid, col, row)) {
                        self.report_mouse_event(engine, sid, x, y, code, true, false);
                    }
                }
            }
            Grab::Content { report: None }
                if button == MouseButton::Left && self.left_mouse_down =>
            {
                if self.dragging_divider.is_some() {
                    self.move_divider(engine, x, y);
                } else if let Some(sid) = self
                    .presentation
                    .selection
                    .mouse
                    .as_ref()
                    .filter(|s| s.dragging)
                    .map(|s| s.surface_id)
                    && let Some((point, ..)) = self.selection_context_for_surface(
                        engine,
                        sid,
                        x,
                        y,
                        &self.compute_terminal_rect(),
                    )
                    && let Some(selection) = &mut self.presentation.selection.mouse
                {
                    selection.drag_to(point);
                    self.mark_dirty();
                }
            }
            _ => {}
        }
        self.update_mesh_hover(None);
    }

    pub(super) fn forward_mesh_move(&mut self, engine: &EngineRead<'_>, x: f32, y: f32) -> bool {
        let regions = self.mesh_regions(engine);
        let Some(region) = [MeshSide::Local, MeshSide::Attach]
            .into_iter()
            .find_map(|side| {
                crate::state::mesh_frames::motion_target(
                    &regions,
                    &self.state.pointer_grabs,
                    side,
                    x,
                    y,
                )
            })
        else {
            return false;
        };
        match region.side {
            MeshSide::Local => {
                self.update_mesh_hover(Some(MeshHoverTarget::Local(region.id)));
                self.egui_mesh_push_pointer_moved(region.id, region.rect, x, y);
            }
            MeshSide::Attach => {
                self.update_mesh_hover(Some(MeshHoverTarget::Attach(region.id)));
                self.attach_mesh_push_pointer_moved(region.id, region.rect, x, y);
            }
        }
        self.mark_dirty();
        true
    }

    pub(super) fn release_content(
        &mut self,
        engine: &EngineRead<'_>,
        button: MouseButton,
        released: Option<Grab>,
        route: PointerRoute,
    ) {
        let Some(Grab::Content { report }) = released else {
            return;
        };
        let Some(pos) = self.cursor_position.or(self.last_drag_position) else {
            self.cancel_button(button);
            return;
        };
        let (x, y) = (pos.x as f32, pos.y as f32);
        let surface = match route {
            PointerRoute::Content(Some((sid, _))) => Some(sid),
            _ => None,
        };
        if let Some(sid) = report {
            if surface == Some(sid)
                && let Some(code) = report_button_code(button)
                && engine.find_terminal_by_id(sid).is_some_and(|t| {
                    should_report_release_to_app(
                        self.effective_click_tracking(engine, sid, t.mouse_tracking()),
                        button == MouseButton::Left && self.link_click_consumed,
                    )
                })
            {
                self.report_mouse_event(engine, sid, x, y, code, false, true);
            }
            self.cancel_button(button);
        } else if button == MouseButton::Left && self.left_mouse_down {
            self.left_mouse_down = false;
            self.handle_left_release(engine, x, y, &self.compute_terminal_rect());
        } else if button == MouseButton::Right {
            self.handle_right_button(
                engine,
                ElementState::Released,
                surface.map(|sid| (sid, x, y)),
            );
        }
    }

    /// 끝낸 누름 중 터미널 앱에 보고한 것의 뗌을 마지막 포인터 자리로 보고한다. 앱이 누른 채로 남지 않는다.
    pub(in crate::view::main) fn report_ended_presses(
        &mut self,
        engine: &EngineRead<'_>,
        ended: &[EndedPress],
    ) {
        let Some(pos) = self.cursor_position.or(self.last_drag_position) else {
            return;
        };
        for press in ended {
            let Grab::Content { report: Some(sid) } = press.grab else {
                continue;
            };
            if let Some(code) = report_button_code(press.button)
                && engine.find_terminal_by_id(sid).is_some_and(|t| {
                    should_report_release_to_app(
                        self.effective_click_tracking(engine, sid, t.mouse_tracking()),
                        press.button == MouseButton::Left && self.link_click_consumed,
                    )
                })
            {
                self.report_mouse_event(engine, sid, pos.x as f32, pos.y as f32, code, false, true);
            }
        }
    }

    fn move_divider(&mut self, engine: &EngineRead<'_>, x: f32, y: f32) {
        let terminal_rect = self.compute_terminal_rect();
        if let Some(drag) = self.dragging_divider {
            let cell_w = self.base.gpu.cell_width();
            let cell_h = self.base.gpu.cell_height();
            let scale_factor = self.base.gpu.scale_factor();
            let changed = {
                let ratio = match drag.info.direction {
                    crate::model::SplitDirection::Vertical => {
                        (PhysicalPx(x) - drag.info.split_rect.x).value()
                            / drag.info.split_rect.width.value()
                    }
                    crate::model::SplitDirection::Horizontal => {
                        (PhysicalPx(y) - drag.info.split_rect.y).value()
                            / drag.info.split_rect.height.value()
                    }
                };
                let changed = self.state.update_divider_preview(
                    engine,
                    drag.sequence,
                    ratio,
                    terminal_rect,
                    scale_factor,
                );
                if changed {
                    self.state
                        .resize_all(engine, terminal_rect, cell_w, cell_h, scale_factor);
                }
                changed
            };
            if changed {
                self.mark_dirty();
            }
        }
    }
}
