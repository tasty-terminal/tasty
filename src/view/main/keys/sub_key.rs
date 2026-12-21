//! A recorded key is a complete press/release. It cannot replace a physical held key.
use super::super::MainView;
use crate::adapters::ui::input::{key_class, key_nodes, key_route::KeyReceiver};
use crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings;
use crate::runtime::engine::engine_read::EngineRead;
use tasty_view::key_input::KeyInput;
use tasty_view::surface_key::InputDestination;
use tasty_view::terminal_key::should_forward_text;

impl MainView {
    pub(crate) fn deliver_sub_key(
        &mut self,
        engine: &EngineRead<'_>,
        key: &KeyInput,
        manager: Option<&crate::plugin::PluginManager>,
    ) -> WindowPluginBindings {
        self.state.normalize_focus(engine);
        let mut bindings = WindowPluginBindings::default();
        let value = key_class::KeyEventValue {
            logical: &key.logical,
            physical: key.physical,
            mods: key.modifiers,
            pressed: true,
        };
        let prepared = key_nodes::PreparedKey::capture(
            &self.state,
            engine,
            &value,
            false,
            key_nodes::focused_surface_takes_egui(&self.state, engine),
            |lookup, path| {
                bindings = WindowPluginBindings::for_path(
                    &self.state,
                    engine,
                    manager,
                    |sid| self.webviews.contains_key(&sid),
                    lookup,
                    key.modifiers,
                    path,
                );
                bindings.matches()
            },
        );
        let settled = prepared.resolve(
            crate::input::tree::WindowAccess::Event(&mut self.state),
            crate::input::tree::dispatch::LayoutAccess::Read(engine),
        );
        let old = std::mem::replace(&mut self.key_bindings, settled.bindings);
        let decision = std::mem::replace(&mut self.key_decision, settled.decision);
        if !self.dispatch_key_commands(engine, &key.logical, false, &mut bindings) {
            self.sub_key_fallback(engine, key);
        }
        self.key_decision = decision;
        self.key_bindings = old;
        bindings
    }

    fn sub_key_fallback(&mut self, engine: &EngineRead<'_>, key: &KeyInput) {
        let destination = match key_nodes::path_receiver(self.key_decision) {
            Some(KeyReceiver::Drop | KeyReceiver::Shortcut { .. }) => return,
            Some(KeyReceiver::Surface(id)) => self.state.surface_input_destination(engine, id),
            None => self.state.input_destination(
                engine,
                self.state.window_key_holds_terminal(self.key_decision),
            ),
            _ => InputDestination::Overlay,
        };
        match destination {
            InputDestination::Terminal(id) if !engine.live.suppresses_body_input(id) => {
                let lookup = tasty_key_match::shortcut_lookup_key(
                    &key.logical,
                    &key.physical,
                    key.modifiers,
                );
                if self.presentation.selection.vi.is_some()
                    && self.try_handle_vi_key(engine, &lookup, key.modifiers)
                {
                    return;
                }
                self.send_terminal_key(engine, id, &lookup, &key.text, key.modifiers);
                self.record_typing_intent(engine, id);
            }
            InputDestination::EguiMesh(id) | InputDestination::AttachMesh(id)
                if !engine.live.suppresses_body_input(id) =>
            {
                self.sub_mesh_pair(
                    id,
                    key,
                    matches!(destination, InputDestination::AttachMesh(_)),
                );
                self.record_typing_intent(engine, id);
            }
            InputDestination::Overlay => self.sub_egui_pair(key),
            _ => {}
        }
    }
    fn sub_egui_pair(&mut self, key: &KeyInput) {
        let mods = key_class::egui_modifiers(key.modifiers);
        let events = self.base.gpu.egui_input_events_mut();
        for pressed in [true, false] {
            if let Some(mapped) = key_class::egui_key(&key.logical, key.physical) {
                events.push(egui::Event::Key {
                    key: mapped,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: mods,
                });
            }
            if pressed
                && let Some(s) = &key.text
                && should_forward_text(s, mods.command || mods.ctrl, false)
            {
                events.push(egui::Event::Text(s.to_string()));
            }
        }
    }
}
