//! Terminal choices grouped by window, category, workspace, pane and tab.
use tasty_type_appearance::theme::Theme;
pub struct GraphPickerRow<'a> {
    pub window: usize,
    pub window_label: Option<String>,
    pub category: Option<&'a str>,
    pub workspace: &'a str,
    pub workspace_id: u32,
    pub pane: u32,
    pub pane_label: String,
    pub tab: &'a str,
    pub tab_id: u32,
    pub sid: u32,
}
pub struct GraphPickerLabels<'a> {
    pub base: &'a str,
    pub search: &'a str,
    pub empty: &'a str,
    pub no_match: &'a str,
}
pub fn graph_base_picker<'a>(
    ui: &mut egui::Ui,
    theme: &Theme,
    selected: Option<u32>,
    filter: &mut String,
    entries: impl Iterator<Item = GraphPickerRow<'a>>,
    labels: GraphPickerLabels<'_>,
) -> Option<u32> {
    tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
        egui::ComboBox::from_id_salt("child_base")
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .selected_text(selected.map_or_else(|| labels.base.to_owned(), |s| format!("#{s}")))
            .show_ui(ui, |ui| {
                ui.add(tasty_egui_theme::TextField::new(
                    egui::TextEdit::singleline(filter)
                        .hint_text(tasty_egui_theme::hint_text(theme, labels.search)),
                ));
                let needle = filter.to_lowercase();
                let mut any = false;
                let mut last = None;
                let mut has_entries = false;
                let mut pick = None;
                egui::ScrollArea::vertical()
                    .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                    .max_height(theme.graph_base_picker_height().value())
                    .show(ui, |ui| {
                        for n in entries {
                            has_entries = true;
                            let title = format!("#{}", n.sid);
                            if !format!("{} {} {} {}", n.workspace, n.pane, n.tab, title)
                                .to_lowercase()
                                .contains(&needle)
                            {
                                continue;
                            }
                            any = true;
                            let window = last.is_none_or(|(w, _, _, _, _)| w != n.window);
                            let category =
                                window || last.is_none_or(|(_, c, _, _, _)| c != n.category);
                            let workspace =
                                category || last.is_none_or(|(_, _, w, _, _)| w != n.workspace_id);
                            let pane = workspace || last.is_none_or(|(_, _, _, p, _)| p != n.pane);
                            if window && let Some(name) = n.window_label {
                                ui.strong(name);
                            }
                            if category && let Some(name) = n.category {
                                ui.label(name);
                            }
                            if workspace {
                                ui.strong(n.workspace);
                            }
                            if pane {
                                ui.label(n.pane_label);
                            }
                            if pane || last.is_none_or(|(_, _, _, _, t)| t != n.tab_id) {
                                ui.label(n.tab);
                            }
                            if crate::menu_option(ui, theme, &title, selected == Some(n.sid))
                                .clicked()
                            {
                                pick = Some(n.sid);
                                egui::Popup::close_all(ui.ctx());
                            }
                            last = Some((n.window, n.category, n.workspace_id, n.pane, n.tab_id));
                        }
                        if !any {
                            ui.label(if has_entries {
                                labels.no_match
                            } else {
                                labels.empty
                            });
                        }
                    });
                pick
            })
            .inner
            .flatten()
    })
}
