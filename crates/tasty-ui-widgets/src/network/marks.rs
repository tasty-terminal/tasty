use super::*;
#[derive(Clone, Copy)]
pub enum MarkGround {
    Base,
    Raised,
    Hot,
    Active,
}
pub(super) fn ink(t: &Theme, k: ReachKind, g: MarkGround) -> Color32 {
    use MarkGround::*;
    use ReachKind::*;
    match (k, g) {
        (Ok, Active) => t.status_dot_success_active(),
        (Ok, _) => t.status_dot_success(),
        (Silent, Active) => t.accent_danger_on_active(),
        (Silent, Hot) => t.accent_danger_raised(),
        (Silent, _) => t.accent_danger(),
        (Retry | Blocked, Active) => t.accent_warning_on_active(),
        (Retry | Blocked, _) => t.accent_warning_raised(),
        (_, Hot | Active) => t.text_on_active(),
        _ => t.text_secondary(),
    }
    .to_egui()
}
pub(super) fn paint(ui: &Ui, r: Rect, t: &Theme, k: ReachKind, g: MarkGround) {
    use ReachKind::*;
    let color = ink(t, k, g);
    let icon = match k {
        Silent => Some(tasty_icons::ALERT_CIRCLE),
        Blocked => Some(tasty_icons::GLOBE_OFF),
        Retry => Some(tasty_icons::ALERT_TRIANGLE),
        Unknown => Some(tasty_icons::HELP_CIRCLE),
        _ => None,
    };
    let radius = t.status_dot_size().value() * 0.5 * r.height() / t.icon_glyph_size_sm.value();
    let line = Stroke::new(t.border_width.value(), color);
    if let Some(icon) = icon {
        icon.image(r.height(), color).paint_at(ui, r);
    } else {
        let p = ui.painter();
        match k {
            Ok => p.circle_filled(r.center(), radius, color),
            First => p.circle_stroke(r.center(), radius, line),
            _ => p.hline(
                r.center().x - radius..=r.center().x + radius,
                r.center().y,
                line,
            ),
        };
    }
}
pub fn reach_mark(ui: &mut Ui, t: &Theme, k: ReachKind, g: MarkGround) -> egui::Response {
    let (r, res) = ui.allocate_exact_size(
        egui::Vec2::splat(t.icon_glyph_size_sm.value()),
        Sense::hover(),
    );
    if k == ReachKind::Ok {
        let dot =
            Rect::from_center_size(r.center(), egui::Vec2::splat(t.status_dot_size().value()));
        let mut u = ui.new_child(
            UiBuilder::new()
                .max_rect(dot)
                .layout(Layout::left_to_right(Align::Center)),
        );
        crate::status_dot(
            &mut u,
            t,
            crate::StatusKind::Running,
            "",
            false,
            true,
            match g {
                MarkGround::Base => crate::Ground::Panel,
                MarkGround::Active => crate::Ground::Active,
                _ => crate::Ground::Raised,
            },
        );
    } else {
        paint(ui, r, t, k, g)
    }
    res
}
