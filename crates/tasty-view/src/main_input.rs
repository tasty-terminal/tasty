//! Native main-window input order. The host supplies the current focused document,
//! egui input buffer and receivers for terminal, plugin and OS effects.
use crate::edit_key::EditKey;
use crate::key_event::{KeyEventSteps, ViewAction, run_key_event};
use crate::main_view::{MainInput, MainView};
use winit::event::{ElementState, KeyEvent, WindowEvent};

/// 반복 누름 하나를 표가 어떻게 보냈는지.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeldRoute {
    /// 표가 판정을 바꾸지 않았다(반복이 아니거나 누름 노드가 적히지 않았다). 보통 창 키 규칙이다.
    #[default]
    Fresh,
    /// 누름 노드로 판정을 바꿨다. 그 노드의 누름이었으므로 편집 판정·단축키·plugin 명령 단계를 다시 지나지 않는다.
    Owned,
    /// 누름 노드가 숨었거나 가려졌거나 없어져 버린다. 어느 단계에도 가지 않는다.
    Dropped,
}

fn modal_blocks_input(modal: bool, event: &WindowEvent) -> bool {
    modal
        && !matches!(
            event,
            WindowEvent::Resized(_)
                | WindowEvent::RedrawRequested
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::ModifiersChanged(_)
                | WindowEvent::Focused(_)
        )
}

pub trait MainInputPort {
    type AppEvent;
    fn presentation(&mut self) -> &mut MainView;
    fn outbound_drag(&mut self, event: &WindowEvent, modal: bool) -> bool;
    fn settle_key_event(&mut self, event: &WindowEvent);
    fn held_route(&self) -> HeldRoute;
    fn edit_replay(&self) -> bool;
    fn run_node_editor(&mut self, event: &WindowEvent) -> Option<Option<EditKey>>;
    fn continue_popup_edit(&mut self, replay: bool, consumed: bool) -> bool;
    fn intercept_ime(&mut self, event: &WindowEvent) -> bool;
    fn dispatch_settled_bindings(&mut self, key: &KeyEvent, judged: bool) -> bool;
    /// Gives a binding which started an asynchronous edit its original input.
    fn binding_taken(&mut self, _event: &WindowEvent) {}
    fn pointer_ownership(&mut self, event: &WindowEvent) -> (bool, bool);
    fn feed_keyboard(&mut self, event: &WindowEvent, judged: bool) -> (bool, bool);
    fn feed_modifiers(&mut self, event: &WindowEvent) -> bool;
    fn feed_pointer(&mut self, event: &WindowEvent) -> (bool, bool);
    fn dirty(&self) -> bool;
    fn mark_dirty(&mut self);
    fn request_redraw(&self);
    fn deliver(&mut self, event: MainInput, judged: Option<EditKey>, consumed: bool, dismiss: bool);
}

impl MainView {
    pub fn handle_event<H: MainInputPort>(
        host: &mut H,
        event: WindowEvent,
        modal: bool,
        settled: bool,
    ) -> ViewAction<H::AppEvent> {
        run_key_event(
            &mut MainEvent {
                host,
                modal,
                settled,
                dismiss: false,
                resize: false,
            },
            event,
        )
    }
}
struct MainEvent<'a, H> {
    host: &'a mut H,
    modal: bool,
    settled: bool,
    dismiss: bool,
    resize: bool,
}
impl<H: MainInputPort> KeyEventSteps<WindowEvent> for MainEvent<'_, H> {
    type AppEvent = H::AppEvent;
    fn ends_before_edit_judgment(&mut self, event: &WindowEvent) -> bool {
        self.host.outbound_drag(event, self.modal) || modal_blocks_input(self.modal, event)
    }
    fn dispatch_node_input(&mut self, event: &WindowEvent) -> Option<Option<EditKey>> {
        if !self.settled {
            self.host.settle_key_event(event);
        }
        match self.host.held_route() {
            HeldRoute::Dropped => None,
            HeldRoute::Owned => Some(None),
            HeldRoute::Fresh => {
                let replay = self.host.edit_replay();
                let result = self.host.run_node_editor(event);
                if matches!(event, WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed)
                    && !self.host.continue_popup_edit(replay, result.is_none())
                {
                    return None;
                }
                result
            }
        }
    }
    fn intercepts_after_edit_judgment(&mut self, event: &WindowEvent) -> bool {
        self.host.intercept_ime(event)
    }
    fn feed_egui(&mut self, event: &WindowEvent, judged: Option<EditKey>) -> Option<(bool, bool)> {
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && self.host.held_route() == HeldRoute::Fresh
            && self.host.dispatch_settled_bindings(key, judged.is_some())
        {
            self.host.binding_taken(event);
            return None;
        }
        (self.dismiss, self.resize) = self.host.pointer_ownership(event);
        Some(match event {
            WindowEvent::RedrawRequested => (false, false),
            WindowEvent::KeyboardInput { .. } | WindowEvent::Ime(_) => {
                self.host.feed_keyboard(event, judged.is_some())
            }
            WindowEvent::ModifiersChanged(_) => (false, self.host.feed_modifiers(event)),
            _ if self.dismiss || self.resize => (false, true),
            _ => self.host.feed_pointer(event),
        })
    }
    fn run_receiver(
        &mut self,
        event: WindowEvent,
        judged: Option<EditKey>,
        (consumed, repaint): (bool, bool),
    ) -> ViewAction<Self::AppEvent> {
        if repaint {
            self.host.mark_dirty();
        }
        let dirty = self.host.dirty();
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                return ViewAction::ResizeSurface;
            }
            WindowEvent::RedrawRequested => self.host.mark_dirty(),
            event => {
                if let Some(input) = self.host.presentation().after_egui(event, self.resize) {
                    self.host.deliver(input, judged, consumed, self.dismiss);
                }
            }
        }
        if !dirty && self.host.dirty() {
            self.host.request_redraw();
        }
        ViewAction::None
    }
}
