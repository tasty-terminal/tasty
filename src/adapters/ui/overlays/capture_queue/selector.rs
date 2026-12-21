//! Crop the frozen desktop, never the rendered stage. The controls use a separate hit layer.
use super::*;
use crate::adapters::ui::overlays::fullscreen::StageAction;
use crate::app::screenshot::screenshot_queue::SessionId;
use std::sync::Arc;

pub(crate) const ID: &str = "screenshot_selector";

pub(crate) struct Selector {
    pub(crate) session: SessionId,
    pixels: Arc<image::RgbaImage>,
    preview: Option<egui::ColorImage>,
    texture: Option<egui::TextureHandle>,
    anchor: Option<egui::Pos2>,
    pub(crate) pending: Option<[u32; 4]>,
    pub(crate) saving: bool,
    panel: Option<egui::Pos2>,
}

impl Selector {
    pub(crate) fn new(
        session: SessionId,
        pixels: image::RgbaImage,
        preview: egui::ColorImage,
    ) -> Self {
        Self {
            session,
            pixels: Arc::new(pixels),
            preview: Some(preview),
            texture: None,
            anchor: None,
            pending: None,
            saving: false,
            panel: None,
        }
    }

    pub(crate) fn take_crop(&mut self) -> Option<(Arc<image::RgbaImage>, [u32; 4])> {
        let rect = self.pending.take()?;
        self.saving = true;
        Some((self.pixels.clone(), rect))
    }

    fn paint(&mut self, ui: &mut egui::Ui, viewing: bool) {
        if let Some(preview) = self.preview.take() {
            self.texture = Some(ui.ctx().load_texture(ID, preview, Default::default()));
        }
        let Some(tex) = self.texture.as_ref() else {
            return;
        };
        let room = ui.available_rect_before_wrap();
        let size = tex.size_vec2();
        let scale = (room.width() / size.x).min(room.height() / size.y);
        let frame = egui::Rect::from_center_size(room.center(), size * scale);
        egui::Image::new(tex).paint_at(ui, frame);
        let hit = ui.interact(frame, ui.scope_id().with("region"), egui::Sense::drag());
        if self.saving || viewing {
            return;
        }
        if hit.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if hit.drag_started_by(egui::PointerButton::Primary) {
            self.anchor = ui
                .input(|i| i.pointer.press_origin())
                .filter(|p| frame.contains(*p));
        }
        if let Some(anchor) = self.anchor {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            if let Some(point) = pointer {
                let area = egui::Rect::from_two_pos(anchor, frame.clamp(point));
                let th = crate::theme::theme();
                ui.painter().rect_stroke(
                    area,
                    0.,
                    egui::Stroke::new(th.capq_drop_mark_width().value(), th.accent_primary()),
                    egui::StrokeKind::Inside,
                );
                if hit.drag_stopped_by(egui::PointerButton::Primary) {
                    self.pending = crop(frame, area, self.pixels.dimensions());
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.anchor = None;
            }
        }
    }
}

fn crop(frame: egui::Rect, selection: egui::Rect, (w, h): (u32, u32)) -> Option<[u32; 4]> {
    let rect = frame.intersect(selection);
    if !frame.is_positive() || rect.width() < 2. || rect.height() < 2. {
        return None;
    }
    let map = |p: egui::Pos2| {
        let uv = (p - frame.min) / frame.size();
        [
            (uv.x * w as f32).round() as u32,
            (uv.y * h as f32).round() as u32,
        ]
    };
    let [x, y] = map(rect.min);
    let [r, b] = map(rect.max);
    (r > x && b > y && r <= w && b <= h).then(|| [x, y, r - x, b - y])
}

pub(crate) fn draw(
    ui: &mut egui::Ui,
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> StageAction {
    let panel = &mut state.dialogs.capture_queue;
    let Some(selector) = panel.selector.as_mut() else {
        return StageAction::Close;
    };
    selector.paint(ui, panel.viewer.is_some());
    if selector.anchor.is_some() {
        return StageAction::None;
    }
    let th = crate::theme::theme();
    let room = ui.available_rect_before_wrap();
    let width = th.capq_popup_width().value().min(room.width());
    let start = selector
        .panel
        .unwrap_or(room.min + egui::vec2(th.capq_pad().value(), th.capq_pad().value()));
    let mut close = false;
    let shown = egui::Area::new(egui::Id::unique(ID))
        .order(egui::Order::Foreground)
        .movable(true)
        .constrain_to(room)
        .current_pos(start)
        .show(ui.ctx(), |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            egui::Frame::new()
                .fill(th.bg_panel().to_egui())
                .inner_margin(th.capq_pad().value())
                .show(ui, |ui| {
                    ui.set_width((width - 2. * th.capq_pad().value()).max(1.));
                    ui.strong(t("screenshot_queue.capture_title"));
                    if panel.viewer.is_some() {
                        ui.set_height((room.height() * 0.5).min(width));
                        panel.draw(ui);
                    } else {
                        ui.label(t("screenshot_queue.capture_hint"));
                        panel.strip(ui, false);
                        ui.horizontal(|ui| {
                            panel.delete_button(ui);
                            close = Button::new(t("screenshot_queue.end_capture"))
                                .size(ControlSize::Sm)
                                .show(ui, &th)
                                .clicked();
                        });
                    }
                });
        });
    ui.ctx().move_to_top(shown.response.layer_id);
    state.toasts.draw(
        ui.ctx(),
        &crate::adapters::ui::LayoutContext::window_only(),
        engine.settings.accessibility.reduced_motion,
    );
    if let Some(s) = panel.selector.as_mut() {
        s.panel = Some(shown.response.rect.min);
    }
    if close {
        StageAction::Close
    } else {
        StageAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_clipped_reverse_drag_to_original_pixels() {
        let frame = egui::Rect::from_min_size(egui::pos2(30., 80.), egui::vec2(1200., 500.));
        let select = egui::Rect::from_two_pos(egui::pos2(990., 580.), egui::pos2(-50., 90.));
        assert_eq!(crop(frame, select, (3000, 1250)), Some([0, 25, 2400, 1225]));
        assert_eq!(crop(frame, frame, (3840, 1600)), Some([0, 0, 3840, 1600]));
        assert_eq!(crop(frame, egui::Rect::NOTHING, (3000, 1250)), None);
    }

    #[test]
    fn screenshot_selection_crosses_displays_at_fractional_zoom() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let frame =
                egui::Rect::from_min_size(egui::pos2(-480., 27.5), egui::vec2(1792., 576.) / scale);
            let point = |x, y| frame.min + egui::vec2(x, y) / scale;
            let selection = egui::Rect::from_two_pos(point(792., 32.), point(760., 20.));
            assert_eq!(
                crop(frame, selection, (4480, 1440)),
                Some([1900, 50, 80, 30])
            );
            let sliver = egui::Rect::from_two_pos(point(0., 0.), point(1., 100.));
            assert_eq!(crop(frame, sliver, (4480, 1440)), None);
        }
    }
}
