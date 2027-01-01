//! Capture both endpoints before a close can remove their relationship.
use crate::app::App;
use crate::runtime::engine::engine_session::EngineId;
use crate::state::display::pins::Selection;
use std::time::{Duration, Instant};
use tasty_plugin_protocol::events::payloads::{RelayDirection, RelayEvent, WindowRelayed};
use winit::window::WindowId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    User,
    #[cfg(any(debug_assertions, test))]
    Script,
    Reaction,
    /// 메인 윈도우의 복원이나 재열기를 따라 받은 포커스는 메인으로 돌려준다.
    #[cfg(any(target_os = "macos", test))]
    Restore,
}

#[derive(Default)]
pub(super) struct NativeObservations {
    last: Option<(WindowId, EngineId, u64)>,
    focus: std::collections::HashMap<WindowId, (EngineId, u64, Instant, Origin)>,
}

impl NativeObservations {
    pub(crate) fn expect_focus(
        &mut self,
        wid: WindowId,
        engine: EngineId,
        generation: u64,
        origin: Origin,
    ) {
        let now = Instant::now();
        self.focus.retain(|_, (_, _, deadline, _)| *deadline > now);
        self.focus.insert(
            wid,
            (engine, generation, now + Duration::from_secs(2), origin),
        );
    }
    fn take_focus(&mut self, wid: WindowId, engine: EngineId, generation: u64) -> Origin {
        self.focus
            .remove(&wid)
            .filter(|(e, g, deadline, _)| {
                *e == engine && *g == generation && *deadline > Instant::now()
            })
            .map_or(Origin::User, |(_, _, _, o)| o)
    }
}

impl App {
    pub(crate) fn mark_program_focus(&mut self, wid: WindowId, origin: Origin) {
        if let Some(id) = self.engines.of_window(wid)
            && let Some(session) = self.engines.session_mut(id)
        {
            self.display_relations
                .native
                .expect_focus(wid, id, session.window_generation, origin);
        }
    }
    pub(crate) fn relay_blur(&mut self, wid: WindowId) {
        // A different process may own focus until the next event for this same window.
        let observations = &mut self.display_relations.native;
        if observations.last.is_some_and(|(last, _, _)| last == wid) {
            observations.last = None;
        }
    }

    pub(crate) fn relay_focus(&mut self, wid: WindowId) {
        let Some(engine) = self.engines.of_window(wid) else {
            return;
        };
        let Some(session) = self.engines.session_mut(engine) else {
            return;
        };
        let current = (wid, engine, session.window_generation);
        if self.display_relations.native.last.replace(current) == Some(current) {
            return;
        }
        let origin =
            self.display_relations
                .native
                .take_focus(wid, engine, session.window_generation);
        #[cfg(target_os = "macos")]
        if origin == Origin::Restore {
            self.return_focus_to_main(wid);
            return;
        }
        if origin != Origin::User {
            return;
        }
        let Some(view) = self.view.views.get(&wid) else {
            return;
        };
        if view.base().winit.is_minimized() == Some(true) {
            return;
        }
        if let Some(parent) = self.display_relations.attached.get(&engine)
            && let Some(main) = self.engines.window_of(*parent)
            && self
                .view
                .views
                .get(&main)
                .is_some_and(|v| v.base().winit.is_minimized() == Some(true))
            && !self
                .display_relations
                .minimized
                .get(parent)
                .copied()
                .unwrap_or(false)
        {
            return;
        }
        self.relay_window(wid, RelayEvent::Focused, origin, serde_json::json!({}));
    }
    pub(crate) fn relay_selection(&mut self, id: EngineId, before: Option<Selection>) {
        let Some(before) = before else { return };
        let Some(wid) = self.engines.window_of(id) else {
            return;
        };
        let Some(after) = self.selected_path(id) else {
            return;
        };
        for (i, event) in [
            (0, RelayEvent::Workspace),
            (2, RelayEvent::Tab),
            (3, RelayEvent::Surface),
        ] {
            if after.0[i] != before.0[i] && after.0[i].is_some() {
                self.relay_window(
                    wid,
                    event,
                    Origin::User,
                    serde_json::json!({"previous_id":before.0[i],"id":after.0[i]}),
                );
            }
        }
    }
    pub(crate) fn linked_selection(&self, id: EngineId) -> Option<Selection> {
        let links = &self.display_relations.attached;
        if links.contains_key(&id) || links.values().any(|main| *main == id) {
            self.selected_path(id)
        } else {
            None
        }
    }
    pub(crate) fn relay_window(
        &mut self,
        wid: WindowId,
        event: RelayEvent,
        origin: Origin,
        payload: serde_json::Value,
    ) {
        if origin != Origin::User {
            return;
        }
        let Some(id) = self.engines.of_window(wid) else {
            return;
        };
        let links = &self.display_relations.attached;
        let (direction, targets) = if let Some(main) = links.get(&id) {
            (RelayDirection::DisplayToMain, vec![*main])
        } else {
            (
                RelayDirection::MainToDisplay,
                links
                    .iter()
                    .filter_map(|(d, m)| (*m == id).then_some(*d))
                    .collect(),
            )
        };
        if targets.is_empty() {
            return;
        }
        let scripts = self.autofire_scripts();
        for target in targets {
            let report = WindowRelayed {
                from_window_id: u64::from(wid),
                to_window_id: self.engines.window_of(target).map(u64::from),
                direction,
                event,
                payload: payload.clone(),
            };
            if let Some(mgr) = self.plugin_manager.as_mut() {
                mgr.emit_host_event(
                    "window.relayed",
                    &report,
                    tasty_plugin_protocol::EventScope::System,
                );
            }
            crate::hooks::lua::fire(
                crate::app::dispatch::lua_commands::lua_send!(self).as_ref(),
                crate::hooks::lua::AutofireCtx {
                    scripts: &scripts,
                    guard: &mut self.lua_autofire,
                    runs: &mut self.lua_runs,
                },
                "window.relay.post",
                &report,
            );
        }
    }
}

#[test]
fn focus_origin_is_consumed_once_and_never_reused_on_another_attachment() {
    let mut pending = NativeObservations::default();
    let w = WindowId::from(17);
    let engine = EngineId::for_test();
    pending.expect_focus(w, engine, 1, Origin::Script);
    assert_eq!(pending.take_focus(w, engine, 1), Origin::Script);
    assert_eq!(pending.take_focus(w, engine, 1), Origin::User);
    pending.expect_focus(w, engine, 1, Origin::Reaction);
    assert_eq!(pending.take_focus(w, engine, 2), Origin::User);
}

#[test]
fn display_restore_focus_origin_applies_once_to_the_same_generation() {
    let mut pending = NativeObservations::default();
    let window = WindowId::from(17);
    let engine = EngineId::for_test();
    pending.expect_focus(window, engine, 1, Origin::Restore);
    assert_eq!(pending.take_focus(window, engine, 1), Origin::Restore);
    assert_eq!(pending.take_focus(window, engine, 1), Origin::User);
    pending.expect_focus(window, engine, 1, Origin::Restore);
    assert_eq!(pending.take_focus(window, engine, 2), Origin::User);
}
