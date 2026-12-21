//! Bind a composition to the node that received its first nonempty preedit, before egui-winit
//! can enqueue text for the current focus. Terminal delivery keeps its selection/flush checks.
use super::super::MainView;
use crate::adapters::ui::input::key_level::PathLevels;
use crate::adapters::ui::input::key_nodes::{KeyDecision, SettledKey, focused_surface_takes_egui};
use crate::adapters::ui::input::key_route::{KeyReceiver, Routed};
use crate::input::tree::{InputPort, SurfacePort};
use crate::runtime::engine::engine_read::EngineRead;
use crate::state::focusing::focus_node::{Composition, FocusNode, FocusedNode};
use crate::state::focusing::held_keys::KeyPhase;
use winit::event::{Ime, WindowEvent};

impl MainView {
    pub(in super::super) fn cancel_field_composition(&mut self) {
        if let Some(owner) = &mut self.state.composition
            && owner.editor.is_some()
        {
            owner.ended = true;
            owner.editor = Some(KeyReceiver::Drop);
        }
    }

    /// Return a receiver only for input already owned by a node. Fresh, unowned input
    /// takes the normal key path. A vanished owner cannot delegate its commit to a replacement.
    pub(in super::super) fn held_input_receiver(
        &mut self,
        engine: &EngineRead<'_>,
        event: &WindowEvent,
    ) -> Option<(FocusedNode, SettledKey)> {
        let (focus, receiver, surface) = match event {
            WindowEvent::Ime(ime) => {
                let current = self.state.focus_target(engine);
                let editor = match current.node {
                    FocusNode::Popup(p) => Some(KeyReceiver::popup(p)),
                    FocusNode::Surface(Some(id))
                        if focused_surface_takes_egui(&self.state, engine) =>
                    {
                        Some(KeyReceiver::EguiSurface(id))
                    }
                    FocusNode::HtmlAddress(id) => Some(KeyReceiver::HtmlAddress(id)),
                    FocusNode::Tutorial => Some(KeyReceiver::Tutorial),
                    FocusNode::Stage => Some(KeyReceiver::Stage),
                    _ => None,
                };
                let held = &mut self.state.composition;
                let owner = match ime {
                    Ime::Preedit(text, _) if !text.is_empty() => {
                        if held.is_none_or(|old| old.ended) {
                            *held = Some(Composition {
                                focus: current,
                                editor,
                                ended: false,
                            });
                        }
                        *held
                    }
                    Ime::Preedit(..) => {
                        if let Some(old) = held {
                            old.ended = true;
                        }
                        *held
                    }
                    Ime::Commit(_) | Ime::Disabled => held.take(),
                    Ime::Enabled => None,
                }?;
                let receiver = match owner.editor {
                    Some(receiver) => {
                        let live = owner.editor_is_live(&self.state, engine, current);
                        if live { receiver } else { KeyReceiver::Drop }
                    }
                    None if editor.is_some() && current != owner.focus => KeyReceiver::Drop,
                    None => return None,
                };
                if receiver == KeyReceiver::Drop
                    && matches!(ime, Ime::Commit(_) | Ime::Disabled | Ime::Preedit(_, None))
                {
                    self.base.gpu.discard_ime_end();
                }
                let surface = match receiver {
                    KeyReceiver::EguiSurface(id) => Some(SurfacePort {
                        id,
                        key: Some(owner.focus.key),
                    }),
                    _ => None,
                };
                (owner.focus, receiver, surface)
            }
            _ => {
                let (key, KeyPhase::Release) = Self::held_key(event)? else {
                    return None;
                };
                let node = self.state.popup_release_owner(engine, key)?;
                (
                    FocusedNode {
                        node: FocusNode::Popup(node),
                        key: self.state.popups.node_key(node)?,
                    },
                    KeyReceiver::popup(node),
                    None,
                )
            }
        };
        let routed = Routed {
            receiver,
            port: InputPort::for_receiver(receiver, surface),
            levels: PathLevels::engine_only(),
            escape: false,
        };
        Some((
            focus,
            SettledKey {
                decision: KeyDecision::Path(routed),
                ..Default::default()
            },
        ))
    }
}
