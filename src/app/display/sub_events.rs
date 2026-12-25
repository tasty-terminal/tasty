use crate::app::App;
use crate::app::engine_registry::WindowAttachment;
use crate::app::window_access::engines_mut;
use tasty_settings::keybindings::{SubEventAction, SubEventSlot};

impl App {
    /// Keep the generation with the recipient, even across a reused native window ID.
    pub(crate) fn refresh_sub_targets(&mut self) {
        let mut targets = std::collections::HashMap::<_, Vec<_>>::new();
        for (&child, &main) in &self.display_relations.attached {
            if let Some(wid) = self.engines.window_of(child)
                && let Some(attached) = self.engines.attached_window(wid)
            {
                targets.entry(main).or_default().push(attached);
            }
        }
        for (id, w) in &mut self.view.views {
            if let Some(view) = w.as_main_mut()
                && let Some(engine) = self.engines.of_window(*id)
            {
                view.sub_targets = targets.remove(&engine).unwrap_or_default();
            }
        }
    }

    pub(crate) fn run_sub_event(&mut self, slot: SubEventSlot, targets: Vec<WindowAttachment>) {
        for target in targets {
            if self.engines.attached_window(target.window) != Some(target) {
                continue;
            }
            let prior = self.linked_selection(target.engine);
            let Some((view, engine)) = engines_mut!(self).window_pair(target.window) else {
                continue;
            };
            if !view.state.display_window {
                continue;
            }
            let pages = view.current_bindings(&engine.as_ref());
            let engine = engine.read();
            match slot.action {
                SubEventAction::NextTab | SubEventAction::PrevTab => {
                    let selection = view.state.command_target(&engine);
                    view.state.step_visible_tab_in(
                        &engine,
                        &selection,
                        slot.action == SubEventAction::NextTab,
                    );
                }
                SubEventAction::SendKey => {
                    let Some(key) = tasty_view::key_input::KeyInput::recorded(
                        &slot.key,
                        cfg!(target_os = "macos"),
                    ) else {
                        continue;
                    };
                    let bindings =
                        view.deliver_sub_key(&engine, &key, &pages, self.plugin_manager.as_ref());
                    bindings.finish(self.plugin_manager.as_mut());
                }
            }
            view.base.state.dirty = true;
            view.base.winit.request_redraw();
            self.relay_selection(target.engine, prior);
        }
    }
}
