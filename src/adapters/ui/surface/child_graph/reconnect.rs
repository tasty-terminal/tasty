//! A graph tab remembers the remote identity it observed while the session was connected.
use super::catalog::Catalog;
use crate::remote::graph_hop::mirrors::{BaseIdentity, identity};
use crate::{
    i18n::{t, t_fmt, t_fmt2},
    runtime::engine::engine_read::EngineRead,
};

#[derive(Default)]
pub(super) struct Reconnect {
    remembered: Option<BaseIdentity>,
    tried: bool,
    restarted: bool,
    run: Option<u64>,
    pub request: Option<crate::intent::Intent>,
}
impl Reconnect {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn resolve(
        &mut self,
        sid: u32,
        catalog: &Catalog,
        engine: &EngineRead<'_>,
    ) -> (Option<u32>, bool) {
        let live = catalog.terminals_by_surface.contains_key(&sid);
        let current = live.then(|| identity(sid)).flatten();
        let Some(old) = &self.remembered else {
            self.remembered = current;
            return (live.then_some(sid), false);
        };
        let matches = |next: &BaseIdentity| {
            let same_source = match (&old.profile, old.row) {
                (Some(profile), _) => next.profile.as_ref() == Some(profile),
                (None, Some(row)) => next.row == Some(row),
                (None, None) => old.instance == next.instance,
            };
            same_source && old.workspace == next.workspace && old.surface == next.surface
        };
        let found = current.filter(&matches).map(|n| (sid, n)).or_else(|| {
            catalog
                .terminals_by_surface
                .keys()
                .filter(|id| **id != sid)
                .find_map(|id| identity(*id).filter(&matches).map(|n| (*id, n)))
        });
        if let Some((id, next)) = found {
            let restarted = old.instance != next.instance;
            self.restarted |= restarted;
            self.tried = false;
            self.run = None;
            self.remembered = Some(next);
            return (Some(id), restarted);
        }
        self.restarted = false;
        let disconnected_transport = old.row.is_some_and(|row| {
            !engine.remote_row_view(row).user_disconnected
                && matches!(
                    engine.remote_row_state(row),
                    tasty_ui_widgets::RemoteRowState::Reconnecting
                        | tasty_ui_widgets::RemoteRowState::Disconnected
                )
        });
        (
            (live && disconnected_transport && !self.tried).then_some(sid),
            false,
        )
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
        let row = engine
            .workspaces()
            .into_iter()
            .find(|ws| {
                ws.remote_row.as_ref().is_some_and(|binding| {
                    binding.remote_workspace == old.workspace
                        && old
                            .profile
                            .as_ref()
                            .map_or(old.row == Some(ws.id), |profile| {
                                profile == &binding.profile
                            })
                })
            })
            .map(|ws| ws.id);
        if row.is_none() && old.profile.is_none() {
            ui.label(t("child_graph.reconnect_unavailable"));
            return;
        }
        let result = self
            .run
            .and_then(|id| crate::request_runs::lookup(id, None));
        let pending = result.as_ref().is_some_and(|r| r["done"] == false);
        let state = row
            .map(|r| engine.remote_row_state(r))
            .unwrap_or(tasty_ui_widgets::RemoteRowState::Disconnected);
        if self.tried
            && !pending
            && !matches!(
                state,
                tasty_ui_widgets::RemoteRowState::Connecting
                    | tasty_ui_widgets::RemoteRowState::Reconnecting
            )
        {
            let why = if row.is_some_and(|r| engine.remote_row_view(r).held)
                || result.as_ref().is_some_and(|r| r["graph_held"] == true)
            {
                "held"
            } else if state == tasty_ui_widgets::RemoteRowState::Connected
                || result
                    .as_ref()
                    .is_some_and(|r| r["graph_surface_gone"] == true)
            {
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
        let trying = pending
            || matches!(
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
            self.request = if let Some(workspace_id) = row {
                Some(crate::intent::Intent::SavedRow {
                    workspace_id,
                    action: crate::intent::SavedRowAction::Connect,
                })
            } else {
                old.profile.as_ref().map(|profile| {
                    let run = crate::request_runs::begin(
                        "child_graph.reconnect",
                        None,
                        serde_json::Value::Null,
                    );
                    self.run = Some(run);
                    crate::intent::Intent::ReconnectGraphBase(
                        crate::app::attach::attach_client::graph_reconnect::GraphReconnect {
                            binding: crate::model::RemoteBinding {
                                profile: profile.clone(),
                                remote_workspace: old.workspace,
                            },
                            surface: old.surface,
                            run: crate::request_runs::RunGuard::new(
                                run,
                                "the graph retry was cancelled",
                            ),
                        },
                    )
                })
            };
        }
    }
}
