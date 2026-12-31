//! Design LoadingOverlay and PendingIndicator. Callers own time, layout and focus.
use crate::Spinner;
use crate::controls::tooltip::{Tooltip, TooltipPlacement, tooltip_hover_delay_elapsed};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

#[derive(Clone, Copy)]
pub enum LoadingPlacement {
    Surface,
    Tab,
    Lnb,
}

/// Paint-only overlay: neither allocates layout nor takes keyboard/pointer input.
pub fn paint_loading_overlay(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    placement: LoadingPlacement,
    bed: egui::Color32,
) {
    let (slot, size) = match placement {
        LoadingPlacement::Surface => {
            let inset = theme.loading_overlay_surface_inset();
            let bed_size = theme.loading_overlay_surface_bed_size();
            let slot = egui::Rect::from_min_size(
                rect.right_bottom() - egui::Vec2::splat((inset + bed_size).value()),
                egui::Vec2::splat(bed_size.value()),
            );
            ui.painter().rect(
                slot,
                theme.corner_radius.value(),
                theme.loading_overlay_surface_bed_bg().to_egui(),
                egui::Stroke::new(
                    theme.border_width.value(),
                    theme.loading_overlay_surface_bed_border().to_egui(),
                ),
                egui::StrokeKind::Inside,
            );
            (slot, theme.loading_overlay_surface_size().value())
        }
        LoadingPlacement::Tab => (rect, theme.loading_overlay_tab_size().value()),
        LoadingPlacement::Lnb => (rect, theme.loading_overlay_lnb_size().value()),
    };
    if matches!(placement, LoadingPlacement::Tab | LoadingPlacement::Lnb) {
        ui.painter().rect_filled(slot, 0.0, bed);
    }
    Spinner::new()
        .size(size)
        .color(theme.loading_overlay_indicator().to_egui())
        .still_arc()
        .paint_in(ui, theme, slot);
}

pub struct PendingIndicator<'a> {
    pub label: &'a str,
    pub time: &'a str,
    pub compact: bool,
    /// One line per pending kind, each with its own elapsed time.
    pub details: &'a str,
    /// Draw the detail Tooltip open without hover (gallery specimens).
    pub open: bool,
}
impl PendingIndicator<'_> {
    pub fn show(&self, ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
        let gap = theme.pending_indicator_gap();
        let padding = theme.pending_indicator_padding_x();
        let spinner = theme.pending_indicator_spinner_size();
        let height = theme.pending_indicator_height();
        let font = egui::FontId::proportional(theme.font_size_caption.value());
        let mono = egui::FontId::monospace(theme.font_size_caption.value());
        let time = ui.painter().layout_no_wrap(
            self.time.to_owned(),
            mono,
            theme.pending_indicator_time_fg().to_egui(),
        );
        let available = LogicalPx(ui.available_width());
        let label_only = self.time.is_empty();
        let compact =
            !label_only && (self.compact || available < theme.pending_indicator_compact_below());
        let label = ui.painter().layout_no_wrap(
            self.label.to_owned(),
            font.clone(),
            theme.pending_indicator_fg().to_egui(),
        );
        let separator = ui.painter().layout_no_wrap(
            "·".into(),
            font,
            theme.pending_indicator_sep_fg().to_egui(),
        );
        let extra = if label_only {
            LogicalPx(label.size().x)
        } else if compact {
            LogicalPx(0.0)
        } else {
            LogicalPx(label.size().x + separator.size().x) + gap + gap
        };
        let width =
            (padding + spinner + gap + LogicalPx(time.size().x) + extra + padding).min(available);
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(width.value(), height.value()),
            egui::Sense::hover(),
        );
        ui.painter().rect(
            rect,
            theme.pending_indicator_radius().value(),
            theme.pending_indicator_bg().to_egui(),
            egui::Stroke::new(
                theme.border_width.value(),
                theme.pending_indicator_border().to_egui(),
            ),
            egui::StrokeKind::Inside,
        );
        let mut x = LogicalPx(rect.left()) + padding;
        let slot = egui::Rect::from_center_size(
            egui::pos2((x + spinner * 0.5).value(), rect.center().y),
            egui::Vec2::splat(spinner.value()),
        );
        Spinner::new()
            .size(spinner.value())
            .still_arc()
            .color(theme.loading_overlay_indicator().to_egui())
            .paint_in(ui, theme, slot);
        x += spinner + gap;
        if label_only {
            ui.painter().galley(
                egui::pos2(x.value(), rect.center().y - label.size().y * 0.5),
                label,
                theme.pending_indicator_fg().to_egui(),
            );
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, self.label));
            return response;
        }
        if !compact {
            let budget = (LogicalPx(rect.right())
                - padding
                - LogicalPx(time.size().x)
                - gap
                - LogicalPx(separator.size().x)
                - gap
                - x)
                .max(LogicalPx(0.0));
            let painter = ui.painter().with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(x.value(), rect.top()),
                egui::pos2((x + budget).value(), rect.bottom()),
            ));
            painter.galley(
                egui::pos2(x.value(), rect.center().y - label.size().y * 0.5),
                label.clone(),
                theme.pending_indicator_fg().to_egui(),
            );
            x += budget.min(LogicalPx(label.size().x)) + gap;
            ui.painter().galley(
                egui::pos2(x.value(), rect.center().y - separator.size().y * 0.5),
                separator.clone(),
                theme.pending_indicator_sep_fg().to_egui(),
            );
            x += LogicalPx(separator.size().x) + gap;
        }
        ui.painter().galley(
            egui::pos2(x.value(), rect.center().y - time.size().y * 0.5),
            time,
            theme.pending_indicator_time_fg().to_egui(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Label,
                true,
                format!("{} · {}", self.label, self.time),
            )
        });
        // A forced bubble is drawn only while the chip and the bubble both fit the clip: the bubble Area is not clipped by a
        // scroll area and would be pulled to the screen edge.
        let open = self.open
            && ui
                .clip_rect()
                .contains_rect(rect.union(self.open_bubble_rect(ui, theme, rect)));
        if open || tooltip_hover_delay_elapsed(ui.ctx(), theme, response.id, response.hovered()) {
            self.detail_tooltip()
                .id_source(response.id.with("detail"))
                .show(ui, theme, response.rect);
        }
        response
    }

    /// Where the open detail bubble lands below `chip` (Tooltip::show bottom placement).
    fn open_bubble_rect(&self, ui: &egui::Ui, theme: &Theme, chip: egui::Rect) -> egui::Rect {
        let size = self.detail_tooltip().bubble_size(ui.ctx(), theme);
        let left = LogicalPx(chip.center().x) - LogicalPx(size.x) * 0.5;
        let top = LogicalPx(chip.bottom()) + theme.spacing_xs;
        egui::Rect::from_min_size(egui::pos2(left.value(), top.value()), size)
    }

    /// The detail lines as the design Tooltip below the chip.
    pub fn detail_tooltip(&self) -> Tooltip<'_> {
        Tooltip::new(self.details).placement(TooltipPlacement::Bottom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_slots_do_not_allocate_or_take_input() {
        let mut theme = tasty_themes::mocha_fallback();
        theme.reduced_motion = true;
        let ctx = tasty_egui_theme::new_context();
        ctx.run_pass(Default::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let cursor = ui.cursor();
                    let minimum = ui.min_rect();
                    for placement in [
                        LoadingPlacement::Surface,
                        LoadingPlacement::Tab,
                        LoadingPlacement::Lnb,
                    ] {
                        paint_loading_overlay(
                            ui,
                            &theme,
                            ui.max_rect(),
                            placement,
                            theme.bg_panel().to_egui(),
                        );
                        assert_eq!(ui.cursor(), cursor);
                        assert_eq!(ui.min_rect(), minimum);
                    }
                })
            });
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn pending_chip_uses_design_height_and_hover_only_sense() {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        ctx.run_pass(Default::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let full = PendingIndicator {
                        label: "Waiting for 3 responses",
                        time: "1m 04s",
                        compact: false,
                        details: "Close tab · 1m 04s\nInput · 3s",
                        open: false,
                    }
                    .show(ui, &theme);
                    let compact = PendingIndicator {
                        label: "Waiting for 3 responses",
                        time: "1m 04s",
                        compact: true,
                        details: "Close tab · 1m 04s\nInput · 3s",
                        open: false,
                    }
                    .show(ui, &theme);
                    assert_eq!(full.rect.height(), theme.pending_indicator_height().value());
                    assert_eq!(compact.rect.height(), full.rect.height());
                    assert!(compact.rect.width() < full.rect.width());
                    assert!(!full.sense.senses_click() && !full.sense.senses_drag());
                })
            });
        })
        .textures_delta
        .clear();
    }

    /// The chip sits in a non-interactable Area as in the app. Hovering it past the tooltip delay
    /// draws the detail lines in the design Tooltip below the chip, not in egui's own tooltip.
    #[test]
    fn hovering_the_chip_opens_the_design_tooltip_below_it() {
        const DETAILS: &str = "Close tab · 20s\nCopying to clipboard · 3s";
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        let mut chip = egui::Rect::NOTHING;
        let mut bubble_text = None;
        let mut bubble = None;
        let mut tooltip_layer = None;
        let mut chip_id = None;
        let mut moved_to = None;
        for i in 0..20 {
            let mut events = Vec::new();
            // 같은 자리로 보낸 이동도 egui는 움직임으로 세어 툴팁 대기를 다시 시작한다. 자리가 바뀔 때만 보낸다.
            if chip.is_positive() && moved_to != Some(chip.center()) {
                moved_to = Some(chip.center());
                events.push(egui::Event::PointerMoved(chip.center()));
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                time: Some(f64::from(i) * 0.25),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_pass(input, |ctx| {
                egui::Area::new(egui::Id::unique("chip_area"))
                    .order(egui::Order::Foreground)
                    .interactable(false)
                    .fixed_pos(egui::pos2(400.0, 40.0))
                    .show(ctx, |ui| {
                        let response = PendingIndicator {
                            label: "Waiting for 2 responses",
                            time: "20s",
                            compact: false,
                            details: DETAILS,
                            open: false,
                        }
                        .show(ui, &theme);
                        chip = response.rect;
                        chip_id = Some(response.id);
                    });
            });
            out.textures_delta.clear();
            bubble_text = out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == DETAILS => Some((
                    t.pos,
                    t.galley.job.sections.first().map(|s| s.format.font_id.size),
                )),
                _ => None,
            });
            if let Some((at, _)) = bubble_text {
                // The bubble frame is the raised rect around the detail text.
                fn raised(
                    shape: &egui::Shape,
                    fill: egui::Color32,
                    at: egui::Pos2,
                ) -> Option<egui::Rect> {
                    match shape {
                        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| raised(s, fill, at)),
                        egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(at) => {
                            Some(r.rect)
                        }
                        _ => None,
                    }
                }
                let fill = theme.surface_raised().to_egui();
                bubble = out.shapes.iter().find_map(|c| raised(&c.shape, fill, at));
            }
            // The bubble's own Area: a visible tooltip layer whose rect is the bubble frame.
            let layer = chip_id.map(|id| {
                egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique(id.with("detail")))
            });
            tooltip_layer = layer.and_then(|layer| {
                ctx.memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .contains(&layer)
                        .then(|| m.area_rect(layer.id))
                        .flatten()
                })
            });
        }
        let (_, size) = bubble_text.expect("the hovered chip shows its detail lines");
        let bubble = bubble.expect("the bubble frame is drawn around the text");
        let layer_rect = tooltip_layer.expect("the bubble is on its tooltip layer");
        assert!(
            layer_rect.contains_rect(bubble),
            "the bubble {bubble:?} is drawn in the tooltip layer {layer_rect:?}"
        );
        assert!(
            bubble.top() >= chip.bottom(),
            "bubble {bubble:?} is below the chip {chip:?}"
        );
        // The design Tooltip sets caption text; egui's own tooltip would use its body size.
        assert_eq!(size, Some(theme.font_size_caption.value()));
    }
}
