//! A display snapshot of open and parked windows. The picker never includes non-terminal leaves.
use crate::i18n::{t, t_fmt};
use crate::runtime::engine_session::EngineId;
use crate::{
    core::state::child_liveness::ChildLiveness,
    runtime::{
        child_graph::{self, ChildGraph, NodeId},
        child_terminal::Relations,
        engine_read::EngineRead,
    },
};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

pub(crate) struct Terminal {
    window: usize,
    here: bool,
    pub workspace: String,
    workspace_id: u32,
    category: Option<String>,
    tab_id: u32,
    pane: u32,
    tab: String,
    sid: u32,
    pub evidence: (ChildLiveness, Option<u64>),
    pub holder: Option<u32>,
    pub profile: Option<String>,
}
#[derive(Default)]
pub(crate) struct Catalog {
    at: Option<Instant>,
    windows: usize,
    pub terminals: HashMap<u32, Terminal>,
    order: Vec<u32>,
    relations: Relations,
    live: HashSet<u32>,
    pub workspaces: Vec<u32>,
}
impl Catalog {
    pub(super) fn ready(&self) -> bool {
        self.at.is_some()
    }
    pub(crate) fn stale(&self) -> bool {
        self.at
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(500))
    }
    pub(crate) fn capture(
        registry: &crate::app::engine_registry::EngineRegistry,
        own: EngineId,
    ) -> Self {
        let engines: Vec<_> = registry.graph_sessions().collect();
        let mut catalog = Self {
            at: Some(Instant::now()),
            windows: engines.len(),
            ..Default::default()
        };
        for (i, session) in engines.into_iter().enumerate() {
            catalog.collect(&session.read(), i + 1, session.id == own);
        }
        catalog
    }
    fn collect(&mut self, read: &EngineRead<'_>, window: usize, here: bool) {
        let owned = read.live_surface_ids();
        self.relations.extend_owned(read.graph_relations(), &owned);
        self.live.extend(owned);
        for ws in read.workspaces() {
            self.workspaces.push(ws.id);
            for pane_id in ws.pane_layout().all_pane_ids() {
                let Some(pane) = ws.pane_layout().find_pane(pane_id) else {
                    continue;
                };
                for tab in &pane.tabs {
                    for sid in tab.all_surface_ids() {
                        if read
                            .find_surface_by_id(sid)
                            .is_none_or(|s| s.kind() != "terminal")
                        {
                            continue;
                        }
                        self.order.push(sid);
                        self.terminals.insert(
                            sid,
                            Terminal {
                                window,
                                here,
                                workspace: ws.name.clone(),
                                workspace_id: ws.id,
                                tab_id: tab.id,
                                category: read
                                    .settings
                                    .general
                                    .workspace_categories_enabled
                                    .then(|| {
                                        read.categories()
                                            .iter()
                                            .find(|c| c.id == ws.category)
                                            .map(|c| c.name.clone())
                                    })
                                    .flatten(),
                                pane: pane_id,
                                tab: read.tab_display_name(tab, Some(sid)),
                                sid,
                                evidence: read.child_evidence(sid),
                                holder: read.live.occupancy.holder(sid),
                                profile: read
                                    .mirror_location_of(sid)
                                    .map(|l| l.host.clone())
                                    .filter(|s| !s.is_empty()),
                            },
                        );
                    }
                }
            }
        }
    }
    pub fn tree(&self, base: u32, full: bool) -> ChildGraph {
        child_graph::visible(&self.relations, &self.live, NodeId::Local(base), full)
    }
    pub fn picker(
        &self,
        ui: &mut egui::Ui,
        selected: Option<u32>,
        filter: &mut String,
    ) -> Option<u32> {
        ui.add(
            egui::TextEdit::singleline(filter).hint_text(tasty_egui_theme::hint_text(
                &crate::theme::theme(),
                t("child_graph.picker.search"),
            )),
        );
        let needle = filter.to_lowercase();
        let mut any = false;
        let mut last = (0, None, 0, 0, 0);
        let mut pick = None;
        egui::ScrollArea::vertical()
            .drag_to_scroll(false)
            .max_height(crate::theme::theme().graph_base_picker_height().value())
            .show(ui, |ui| {
                for n in self.order.iter().filter_map(|sid| self.terminals.get(sid)) {
                    let title = format!("#{}", n.sid);
                    if !format!("{} {} {} {}", n.workspace, n.pane, n.tab, title)
                        .to_lowercase()
                        .contains(&needle)
                    {
                        continue;
                    }
                    any = true;
                    let window = last.0 != n.window;
                    let category = window || last.1 != n.category;
                    let workspace = category || last.2 != n.workspace_id;
                    let pane = workspace || last.3 != n.pane;
                    if window && self.windows > 1 {
                        let mut name = t_fmt("child_graph.picker.window", &n.window.to_string());
                        if n.here {
                            name.push_str(" · ");
                            name.push_str(t("child_graph.picker.this_window"));
                        }
                        ui.strong(name);
                    }
                    if category && let Some(name) = &n.category {
                        ui.label(name);
                    }
                    if workspace {
                        ui.strong(&n.workspace);
                    }
                    if pane {
                        ui.label(t_fmt("child_graph.picker.pane", &n.pane.to_string()));
                    }
                    if pane || last.4 != n.tab_id {
                        ui.label(&n.tab);
                    }
                    if ui
                        .selectable_label(selected == Some(n.sid), title)
                        .clicked()
                    {
                        pick = Some(n.sid);
                        ui.close_menu();
                    }
                    last = (
                        n.window,
                        n.category.clone(),
                        n.workspace_id,
                        n.pane,
                        n.tab_id,
                    );
                }
                if !any {
                    ui.label(t(if self.terminals.is_empty() {
                        "child_graph.base_empty"
                    } else {
                        "child_graph.picker.no_match"
                    }));
                }
            });
        pick
    }
}
