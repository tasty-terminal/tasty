//! A panel over the whole window, drawn on the root `Ui` of the context.

/// Shows a panel on the root [`egui::Ui`] of a context. egui 0.37 shows panels inside a `Ui`, and
/// the whole window is the root `Ui` that [`egui::Context::root_ui`] lends.
pub trait ShowRoot {
    fn show_root<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R>;
}

impl ShowRoot for egui::CentralPanel {
    fn show_root<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        ctx.root_ui(|ui| self.show(ui, add_contents))
    }
}

#[cfg(test)]
mod tests {
    use super::ShowRoot as _;

    #[test]
    fn the_panel_covers_the_window_and_returns_the_value() {
        let ctx = crate::new_context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
        let mut shown = None;
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                let panel = egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show_root(ctx, |_| 7);
                shown = Some((panel.inner, panel.response.rect));
            },
        );
        output.textures_delta.clear();
        assert_eq!(shown, Some((7, screen)));
    }
}
