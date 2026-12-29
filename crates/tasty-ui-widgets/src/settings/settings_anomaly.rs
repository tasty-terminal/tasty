//! View-only anomaly settings layout. Callers own translations, drafts and numeric commit policy.
use tasty_type_appearance::theme::Theme;

use crate::{SettingsRow, settings_info_note, settings_label_column};

pub struct AnomalySection<'a> {
    pub title: &'a str,
    pub caption: &'a str,
    pub detector: &'a str,
    pub rows: [SettingsRow<'a>; 3],
}

/// Render the shared notice, three sections and nine responsive rows.
/// The switch row's help is the section caption followed by the detector name in a code run.
/// Controls stay editable independently of notification switches.
pub fn settings_anomaly(
    ui: &mut egui::Ui,
    theme: &Theme,
    notice: &str,
    detector_label: &str,
    sections: &[AnomalySection<'_>; 3],
    mut control: impl FnMut(&mut egui::Ui, usize, usize),
) {
    let switch_hints = sections.each_ref().map(|section| {
        format!(
            "{} {detector_label}: `{}`.",
            section.caption, section.detector
        )
    });
    let rows: [[SettingsRow<'_>; 3]; 3] = std::array::from_fn(|i| {
        let [switch, first, second] = sections[i].rows;
        [switch.hint(&switch_hints[i]), first, second]
    });
    let col = settings_label_column(ui, theme, rows.iter().flatten());
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xl.value();
        settings_info_note(ui, theme, notice);
        for (index, section) in sections.iter().enumerate() {
            ui.push_id(section.detector, |ui| {
                ui.spacing_mut().item_spacing.y = theme.settings_row_gap().value();
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(section.title.to_uppercase())
                            .family(crate::label_font_family())
                            .size(theme.font_size_micro.value())
                            .color(theme.text_muted().to_egui()),
                    )
                    .wrap(),
                );
                for (row_index, row) in rows[index].iter().enumerate() {
                    if row_index > 0 {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), theme.border_width.value()),
                            egui::Sense::hover(),
                        );
                        ui.painter().hline(
                            rect.x_range(),
                            rect.center().y,
                            egui::Stroke::new(
                                theme.border_width.value(),
                                theme.separator.to_egui_premultiplied(),
                            ),
                        );
                    }
                    row.show(ui, theme, col, |ui| control(ui, index, row_index));
                }
            });
        }
    });
}

#[cfg(test)]
mod tests;
