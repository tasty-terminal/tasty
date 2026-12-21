//! Volatile links belong to engines, so parking a native window preserves its links.
use crate::app::App;
use crate::runtime::engine::engine_session::EngineId;
use crate::view::main::role::WindowRole;
use std::collections::BTreeMap;
use winit::window::WindowId;

#[derive(Default)]
pub(crate) struct Relations {
    pub(super) native: super::relay::NativeObservations,
    pub(super) attached: BTreeMap<EngineId, EngineId>,
    pub(super) pins: BTreeMap<EngineId, crate::state::display::pins::Pins>,
    pub(super) baselines: BTreeMap<EngineId, crate::state::display::pins::Selection>,
    pub(super) minimized: BTreeMap<EngineId, bool>,
    last_focus: BTreeMap<EngineId, std::time::Instant>,
}

impl Relations {
    pub(crate) fn parent(&self, id: EngineId) -> Option<EngineId> {
        self.attached.get(&id).copied()
    }
    pub(crate) fn pinned(&self, id: EngineId) -> Option<&crate::state::display::pins::Pins> {
        self.pins.get(&id)
    }
    pub(crate) fn forget(&mut self, id: EngineId) {
        self.attached.retain(|d, m| *d != id && *m != id);
        self.pins.retain(|d, _| self.attached.contains_key(d));
        self.baselines.retain(|d, _| self.attached.contains_key(d));
        self.minimized.remove(&id);
        self.last_focus.remove(&id);
    }
    fn children(&self, id: EngineId) -> impl Iterator<Item = EngineId> + '_ {
        self.attached
            .iter()
            .filter_map(move |(d, m)| (*m == id).then_some(*d))
    }
}

impl App {
    pub(crate) fn set_display_link(
        &mut self,
        display: WindowId,
        main: Option<WindowId>,
    ) -> Result<(), String> {
        let owner = |window, role| {
            self.view
                .views
                .get(&window)
                .filter(|v| v.window_role() == Some(role))
                .and_then(|_| self.engines.of_window(window))
                .ok_or("window missing or wrong role")
        };
        let display = owner(display, WindowRole::Display)?;
        if let Some(window) = main {
            let main = owner(window, WindowRole::Main)?;
            if self
                .display_relations
                .attached
                .get(&display)
                .is_some_and(|m| *m != main)
            {
                return Err("detach from the current main window first".into());
            }
            self.display_relations.attached.insert(display, main);
        } else {
            self.display_relations.forget(display);
        }
        self.refresh_sub_targets();
        self.sync_display_pins();
        Ok(())
    }

    pub(crate) fn restack_linked_displays(&mut self, window: WindowId) {
        let Some(id) = self.engines.of_window(window) else {
            return;
        };
        self.display_relations
            .last_focus
            .insert(id, std::time::Instant::now());
        let mut targets: Vec<_> = self.display_relations.children(id).collect();
        targets
            .sort_by_key(|child| std::cmp::Reverse(self.display_relations.last_focus.get(child)));
        let Some(anchor) = self.view.views.get(&window) else {
            return;
        };
        for child in targets {
            if let Some(view) = self
                .engines
                .window_of(child)
                .and_then(|w| self.view.views.get(&w))
                && let Err(e) = crate::platform::window_stacking::restack_below(
                    &view.base().winit,
                    &anchor.base().winit,
                )
            {
                tracing::warn!(%e,"could not restack a linked display");
            }
        }
    }

    pub(crate) fn linked_windows(&self, window: WindowId) -> Vec<WindowId> {
        let Some(id) = self.engines.of_window(window) else {
            return Vec::new();
        };
        self.display_relations
            .children(id)
            .filter_map(|d| self.engines.window_of(d))
            .collect()
    }

    /// `window`에 연결된 디스플레이 창의 연결만 푼다. 디스플레이 창은 열린 채로 남는다.
    #[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
    pub(crate) fn unlink_displays(&mut self, window: WindowId) {
        for child in self.linked_windows(window) {
            if let Err(error) = self.set_display_link(child, None) {
                tracing::warn!(%error, ?child, "could not unlink a display window");
            }
        }
    }

    pub(crate) fn close_linked_windows(
        &mut self,
        window: WindowId,
        reason: tasty_plugin_protocol::LifecycleReason,
    ) {
        let linked = self.linked_windows(window);
        if let Some(id) = self.engines.of_window(window) {
            self.display_relations.forget(id);
        }
        self.refresh_sub_targets();
        for wid in linked {
            self.close_main_window(wid, reason);
        }
    }

    pub(crate) fn restore_parked_displays(&mut self, main: EngineId) {
        let children: Vec<_> = self
            .display_relations
            .children(main)
            .filter(|d| self.engines.window_of(*d).is_none())
            .filter_map(|d| self.engines.get(d)?.persistence.display)
            .collect();
        for id in children {
            crate::shortcuts::send_app_event(
                &self.view.proxy,
                crate::AppEvent::Display(super::Request::Open(id), None),
            );
        }
    }

    pub(crate) fn minimize_group(&mut self, window: WindowId, minimized: bool) {
        if let Some(view) = self.view.views.get(&window) {
            view.base().winit.set_minimized(minimized);
            self.follow_minimized(window, minimized);
        }
    }

    fn follow_minimized(&mut self, window: WindowId, minimized: bool) {
        if let Some(main) = self.engines.of_window(window) {
            self.display_relations.minimized.insert(main, minimized);
        }
        self.relay_window(
            window,
            if minimized {
                tasty_plugin_protocol::events::payloads::RelayEvent::Minimized
            } else {
                tasty_plugin_protocol::events::payloads::RelayEvent::Restored
            },
            super::relay::Origin::User,
            serde_json::json!({}),
        );
        let children = self.linked_windows(window);
        if children.is_empty() {
            return;
        }
        for child in children {
            if !minimized {
                self.mark_program_focus(child, super::relay::Origin::Reaction);
            }
            if let Some(view) = self.view.views.get(&child) {
                view.base().winit.set_minimized(minimized);
            }
        }
        // On X11 winit restores by sending _NET_ACTIVE_WINDOW. The main window must
        // be the final recipient, otherwise the last restored child takes input.
        #[cfg(target_os = "linux")]
        if !minimized {
            self.mark_program_focus(window, super::relay::Origin::Reaction);
            if let Some(view) = self.view.views.get(&window) {
                view.base().winit.set_minimized(false);
            }
        }
    }

    pub(crate) fn observe_linked_windows(&mut self) {
        let mains: std::collections::BTreeSet<_> =
            self.display_relations.attached.values().copied().collect();
        for main in mains {
            let Some(wid) = self.engines.window_of(main) else {
                continue;
            };
            let Some(now) = self
                .view
                .views
                .get(&wid)
                .and_then(|v| v.base().winit.is_minimized())
            else {
                continue;
            };
            let previous = self.display_relations.minimized.insert(main, now);
            if previous.unwrap_or(false) != now {
                self.follow_minimized(wid, now);
            }
        }
    }
}
