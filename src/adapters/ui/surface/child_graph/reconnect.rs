//! A graph tab remembers the remote identity it observed while the session was connected.
use super::catalog::Catalog;
use crate::remote::graph_hop::mirrors::{BaseIdentity, identity};
use crate::{
    i18n::{t, t_fmt, t_fmt2},
    runtime::engine_read::EngineRead,
};

#[derive(Default)]
pub(super) struct Reconnect {
    remembered: Option<BaseIdentity>,
    tried: bool,
    restarted: bool,
    pub request: Option<u32>,
}
impl Reconnect {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn observe(&mut self, sid: u32) {
        if let Some(next) = identity(sid) {
            self.restarted |= self
                .remembered
                .as_ref()
                .is_some_and(|old| old.instance != next.instance);
            self.remembered = Some(next);
        }
    }
    pub fn restore(&mut self, catalog: &Catalog) -> Option<u32> {
        let old = self.remembered.as_ref()?;
        let found = catalog.terminals.keys().find_map(|sid| {
            let candidate = identity(*sid)?;
            ((old.row.is_some() && old.row == candidate.row
                || old.profile.is_some() && old.profile == candidate.profile)
                && old.workspace == candidate.workspace
                && old.surface == candidate.surface)
                .then_some(*sid)
        })?;
        self.observe(found);
        self.tried = false;
        Some(found)
    }
    pub fn status(&mut self, ui: &mut egui::Ui, engine: &EngineRead<'_>, closed: bool) {
        let Some(old) = &self.remembered else {
            return;
        };
        let sid = old.surface.to_string();
        if !closed {
            if self.restarted {
                ui.label(old.profile.as_ref().map_or_else(
                    || t_fmt("child_graph.remote_restarted_no_host", &sid),
                    |host| t_fmt2("child_graph.remote_restarted", host, &sid),
                ));
            }
            return;
        }
        let row = old.row.or_else(|| {
            engine
                .workspaces()
                .into_iter()
                .find(|ws| {
                    ws.remote_row.as_ref().is_some_and(|b| {
                        Some(&b.profile) == old.profile.as_ref()
                            && b.remote_workspace == old.workspace
                    })
                })
                .map(|ws| ws.id)
        });
        let Some(row) = row else {
            ui.label(t("child_graph.reconnect_unavailable"));
            return;
        };
        let view = engine.remote_row_view(row);
        let state = engine.remote_row_state(row);
        if self.tried
            && !matches!(
                state,
                tasty_ui_widgets::RemoteRowState::Connecting
                    | tasty_ui_widgets::RemoteRowState::Reconnecting
            )
        {
            let why = if view.held {
                "held"
            } else if state == tasty_ui_widgets::RemoteRowState::Connected {
                "surface_gone"
            } else {
                "unreachable"
            };
            if matches!(why, "surface_gone" | "held") {
                ui.label(t_fmt(
                    &format!("child_graph.reconnect_failed.{why}_no_host"),
                    &sid,
                ));
            } else {
                ui.label(t(&format!("child_graph.reconnect_failed.{why}_no_host")));
            }
        }
        let trying = matches!(
            state,
            tasty_ui_widgets::RemoteRowState::Connecting
                | tasty_ui_widgets::RemoteRowState::Reconnecting
        );
        if ui
            .add_enabled(
                !trying,
                egui::Button::new(t(if trying {
                    "child_graph.reconnecting"
                } else {
                    "child_graph.reconnect"
                })),
            )
            .clicked()
        {
            self.tried = true;
            self.request = Some(row);
        }
    }
}
