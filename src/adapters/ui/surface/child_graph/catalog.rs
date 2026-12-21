//! A display snapshot of open and parked windows. The picker never includes non-terminal leaves.
use crate::i18n::{t, t_fmt};
use crate::runtime::engine::engine_session::EngineId;
use crate::{
    core::state::child_liveness::ChildLiveness,
    runtime::{
        engine::engine_read::EngineRead,
        terminals::child_graph::{self, ChildGraph, NodeId},
        terminals::child_terminal::Relations,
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
    pub terminals_by_surface: HashMap<u32, Terminal>,
    order: Vec<u32>,
    relations: Relations,
    live: HashSet<u32>,
    pub workspace_ids: Vec<u32>,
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
            self.workspace_ids.push(ws.id);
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
                        self.terminals_by_surface.insert(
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
        use tasty_ui_widgets::{GraphPickerLabels, GraphPickerRow, graph_base_picker};
        let rows = self
            .order
            .iter()
            .filter_map(|id| self.terminals_by_surface.get(id))
            .map(|n| GraphPickerRow {
                window: n.window,
                window_label: (self.windows > 1).then(|| {
                    let mut label = t_fmt("child_graph.picker.window", &n.window.to_string());
                    if n.here {
                        label.push_str(" · ");
                        label.push_str(t("child_graph.picker.this_window"));
                    }
                    label
                }),
                category: n.category.as_deref(),
                workspace: &n.workspace,
                workspace_id: n.workspace_id,
                pane: n.pane,
                pane_label: t_fmt("child_graph.picker.pane", &n.pane.to_string()),
                tab: &n.tab,
                tab_id: n.tab_id,
                sid: n.sid,
            });
        graph_base_picker(
            ui,
            &crate::theme::theme(),
            selected,
            filter,
            rows,
            GraphPickerLabels {
                base: t("child_graph.base_label"),
                search: t("child_graph.picker.search"),
                empty: t("child_graph.base_empty"),
                no_match: t("child_graph.picker.no_match"),
            },
        )
    }
}
