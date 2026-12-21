//! App adapters for the independently compiled main window event dispatcher.
use super::super::MainView;
use crate::adapters::ui::input::edit_key::EditKey;
use crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings;
use crate::runtime::engine::engine_read::EngineRead;
use crate::view::ui::View;
use tasty_view::main_input::{HeldRoute, MainInputPort};
use tasty_view::main_view::MainInput;
use winit::event::{KeyEvent, WindowEvent};

pub(in super::super) struct MainInputHost<'a, 'e> {
    paste_before: Option<u64>,
    view: &'a mut MainView,
    engine: &'a EngineRead<'e>,
    bindings: &'a mut WindowPluginBindings,
}
impl<'a, 'e> MainInputHost<'a, 'e> {
    pub(in super::super) fn new(
        view: &'a mut MainView,
        engine: &'a EngineRead<'e>,
        bindings: &'a mut WindowPluginBindings,
    ) -> Self {
        Self {
            paste_before: view.terminal_paste_id(),
            view,
            engine,
            bindings,
        }
    }
}
impl MainInputPort for MainInputHost<'_, '_> {
    type AppEvent = crate::AppEvent;
    fn presentation(&mut self) -> &mut tasty_view::main_view::MainView {
        &mut self.view.presentation
    }
    fn outbound_drag(&mut self, event: &WindowEvent, modal: bool) -> bool {
        self.view.outbound_drag_event(self.engine, event, modal)
    }
    fn settle_key_event(&mut self, event: &WindowEvent) {
        self.view.settle_key_event(self.engine, event);
    }
    fn held_route(&self) -> HeldRoute {
        self.view.held_route
    }
    fn edit_replay(&self) -> bool {
        self.view.edit_replay.is_some()
    }
    fn run_node_editor(&mut self, event: &WindowEvent) -> Option<Option<EditKey>> {
        self.view.run_node_editor(self.engine, event)
    }
    fn continue_popup_edit(&mut self, replay: bool, consumed: bool) -> bool {
        self.view
            .continue_popup_edit(replay, consumed, self.bindings)
    }
    fn intercept_ime(&mut self, event: &WindowEvent) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.view.consume_explorer_ime_key(self.engine, event)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _native_event = event;
            false
        }
    }
    fn dispatch_settled_bindings(&mut self, key: &KeyEvent, judged: bool) -> bool {
        self.view
            .dispatch_settled_bindings(self.engine, key, judged, self.bindings)
    }
    fn binding_taken(&mut self, event: &WindowEvent) {
        self.view.hold_terminal_paste(self.paste_before, event);
    }
    fn pointer_ownership(&mut self, event: &WindowEvent) -> (bool, bool) {
        let dismiss = self.view.begin_menu_dismiss_swallow(event);
        (dismiss, self.view.os_resize_owns_event(event, dismiss))
    }
    fn feed_keyboard(&mut self, event: &WindowEvent, judged: bool) -> (bool, bool) {
        self.view.feed_egui_keyboard(self.engine, event, judged)
    }
    fn feed_modifiers(&mut self, event: &WindowEvent) -> bool {
        self.view
            .base
            .gpu
            .handle_egui_event(&self.view.base.winit, event)
            .1
    }
    fn feed_pointer(&mut self, event: &WindowEvent) -> (bool, bool) {
        self.view.feed_egui_pointer_or_other(event)
    }
    fn dirty(&self) -> bool {
        self.view.base.state.dirty
    }
    fn mark_dirty(&mut self) {
        self.view.mark_dirty();
    }
    fn request_redraw(&self) {
        self.view.base.winit.request_redraw();
    }
    fn deliver(
        &mut self,
        event: MainInput,
        judged: Option<EditKey>,
        consumed: bool,
        dismiss: bool,
    ) {
        self.view
            .after_egui_feed(self.engine, event, judged, consumed, dismiss);
    }
}
