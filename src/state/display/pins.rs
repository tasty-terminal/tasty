//! Pins are scoped to one volatile display-to-main relationship.
use crate::state::navigation::NavigationState;
use std::collections::BTreeMap;
use tasty_core::workspaces::WorkspaceRead;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stage {
    Workspace,
    Pane,
    Tab,
    Surface,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection(pub(crate) [Option<u32>; 4]);
impl Selection {
    pub(crate) fn read(nav: &NavigationState, ws: &WorkspaceRead<'_>) -> Self {
        let id = nav.workspace_id(ws);
        let workspace = ws.iter().find(|w| Some(w.id) == id);
        let pane = workspace.and_then(|w| w.pane_layout().find_pane(nav.pane_id(w)?));
        let tab = pane.and_then(|p| p.tabs.iter().find(|t| Some(t.id) == nav.tab_id(p)));
        Self([
            id,
            pane.map(|p| p.id),
            tab.map(|t| t.id),
            tab.and_then(|t| nav.surface_id(t)),
        ])
    }
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Pins(Vec<Pin>);
#[derive(Debug, Clone, Copy)]
struct Pin {
    stage: Stage,
    source: u32,
    tab: u32,
    pane: u32,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Changes {
    pub(crate) selected_tabs: BTreeMap<u32, u32>,
    pub(crate) focus: Option<u32>,
}

impl Pins {
    pub(crate) fn rows(&self) -> serde_json::Value {
        let rows = self
            .0
            .iter()
            .enumerate()
            .map(|(order, p)| {
                let stage = match p.stage {
                    Stage::Workspace => "workspace",
                    Stage::Pane => "pane",
                    Stage::Tab => "tab",
                    Stage::Surface => "surface",
                };
                serde_json::json!({"stage":stage,"main_id":p.source,"tab_id":p.tab,"order":order})
            })
            .collect();
        serde_json::Value::Array(rows)
    }
    pub(crate) fn set(&mut self, stage: Stage, source: u32, tab: u32, pane: u32) {
        self.0
            .retain(|p| (p.stage, p.source, p.pane) != (stage, source, pane));
        self.0.push(Pin {
            stage,
            source,
            tab,
            pane,
        });
    }
    pub(crate) fn tabs(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().map(|p| p.tab)
    }
    pub(crate) fn remove(&mut self, tab: u32) {
        self.0.retain(|p| p.tab != tab);
    }
    pub(crate) fn reconcile(
        &mut self,
        mut valid: impl FnMut(Stage, u32) -> bool,
        mut owner: impl FnMut(u32) -> Option<u32>,
    ) {
        // When two mappings meet, the moved tab displaces the existing mapping.
        let mut winners = BTreeMap::new();
        let mut kept = Vec::new();
        for (seq, mut p) in self.0.drain(..).enumerate() {
            let Some(pane) = owner(p.tab) else { continue };
            if !valid(p.stage, p.source) {
                continue;
            }
            let priority = (p.pane != pane, seq);
            p.pane = pane;
            let slot = winners.entry((p.stage, p.source, pane)).or_insert(priority);
            *slot = (*slot).max(priority);
            kept.push((seq, p));
        }
        self.0 = kept
            .into_iter()
            .filter_map(|(seq, p)| (winners[&(p.stage, p.source, p.pane)].1 == seq).then_some(p))
            .collect();
    }
    pub(crate) fn changes(
        &self,
        before: Selection,
        after: Selection,
        mut selected: impl FnMut(u32) -> Option<u32>,
    ) -> Changes {
        let mut changes = Changes::default();
        let mut last = BTreeMap::new();
        for stage in [Stage::Workspace, Stage::Pane, Stage::Tab, Stage::Surface] {
            let i = stage as usize;
            if before.0[i] == after.0[i] {
                continue;
            }
            for (seq, p) in self.0.iter().enumerate() {
                if p.stage != stage || Some(p.source) != after.0[i] {
                    continue;
                }
                let current = changes
                    .selected_tabs
                    .get(&p.pane)
                    .copied()
                    .or_else(|| selected(p.pane));
                if current != Some(p.tab) {
                    changes.selected_tabs.insert(p.pane, p.tab);
                    last.insert(p.pane, (stage, seq));
                }
            }
        }
        changes
            .selected_tabs
            .retain(|pane, tab| selected(*pane) != Some(*tab));
        changes.focus = changes
            .selected_tabs
            .keys()
            .max_by_key(|pane| last[pane])
            .copied();
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn last_effective_change_wins_and_round_trips_do_not_steal_focus() {
        let mut pins = Pins::default();
        pins.set(Stage::Workspace, 1, 10, 5);
        pins.set(Stage::Workspace, 1, 20, 6);
        pins.set(Stage::Surface, 4, 30, 5);
        let run = |p: &Pins| {
            p.changes(
                Selection::default(),
                Selection([Some(1), Some(2), Some(3), Some(4)]),
                |_| Some(0),
            )
        };
        assert_eq!(
            run(&pins),
            Changes {
                selected_tabs: BTreeMap::from([(5, 30), (6, 20)]),
                focus: Some(5)
            }
        );
        pins.set(Stage::Surface, 4, 10, 5);
        assert_eq!(run(&pins).focus, Some(6));
        pins.set(Stage::Surface, 4, 0, 5);
        assert_eq!(
            run(&pins),
            Changes {
                selected_tabs: BTreeMap::from([(6, 20)]),
                focus: Some(6)
            }
        );
    }
    #[test]
    fn moved_tab_replaces_a_later_pin_in_its_destination() {
        let mut pins = Pins::default();
        pins.set(Stage::Pane, 4, 10, 1);
        pins.set(Stage::Pane, 4, 11, 2);
        pins.reconcile(|_, _| true, |_| Some(2));
        assert_eq!(pins.0.len(), 1);
        assert_eq!(pins.0[0].tab, 10);
        pins.remove(10);
        assert!(pins.0.is_empty());
    }
}
