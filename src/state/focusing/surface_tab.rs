//! Tab traversal within the rendered surface that owns this input segment.
use super::super::MainViewState;
use super::super::focusing::focus_node::FocusNode;
use egui::{Context, Event, Key, LayerId, Order};

impl MainViewState {
    /// The prior pass registered the real widgets in painting order. Reuse that order
    /// instead of maintaining a parallel list of every widget on every frame.
    pub(crate) fn scope_surface_tab(&mut self, ctx: &Context, events: &[Event]) -> bool {
        let tabs: Vec<bool> = events
            .iter()
            .filter_map(|event| match event {
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } if plain_tab(*modifiers) => Some(modifiers.shift),
                _ => None,
            })
            .collect();
        if tabs.is_empty() && self.parked_surface_focus.is_empty() {
            return false;
        }
        let Some(FocusNode::Surface(Some(sid)) | FocusNode::HtmlAddress(sid)) =
            self.pre_draw_key_node()
        else {
            return false;
        };
        if self.pass_notice_focus() == Some(true) || self.pass_draws_stage() {
            return false;
        }
        let focus = ctx.memory(|m| m.focused());
        let owner_of = |id| {
            ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.layer_id.id))
                .and_then(|layer| {
                    self.surface_body_areas
                        .iter()
                        .find(|(area, _)| *area == layer)
                        .copied()
                })
        };
        let owner = focus.and_then(owner_of);
        if focus.is_some() && owner.is_none() {
            return false;
        }
        let destination = self
            .surface_body_areas
            .iter()
            .find(|(_, port)| port.id == sid && self.segment_accepts_surface(*port))
            .map(|(area, _)| *area);
        let Some(destination) = destination else {
            return false;
        };
        self.parked_surface_focus.retain(|area, _| {
            self.surface_body_areas
                .iter()
                .any(|(visible, _)| visible == area)
        });
        let parked = self.parked_surface_focus.get(&destination).copied();
        if tabs.is_empty() && parked.is_none() {
            return false;
        }
        let layers: Vec<_> = self
            .surface_body_areas
            .iter()
            .filter(|(_, port)| port.id == sid && self.segment_accepts_surface(*port))
            .map(|(area, _)| LayerId::new(Order::Background, *area))
            .filter(|layer| ctx.memory(|m| m.allows_interaction(*layer)))
            .collect();
        let widgets: Vec<_> = ctx.viewport(|v| {
            layers
                .iter()
                .flat_map(|layer| v.prev_pass.widgets.get_layer(*layer))
                .filter(|w| w.enabled && w.sense.is_focusable() && w.interact_rect.is_positive())
                .map(|w| w.id)
                .collect()
        });
        if widgets.is_empty() {
            return false;
        }
        let inside =
            owner.is_some_and(|(_, port)| port.id == sid && self.segment_accepts_surface(port));
        let mut index = (if inside { focus } else { parked })
            .and_then(|id| widgets.iter().position(|candidate| *candidate == id));
        for previous in &tabs {
            index = Some(if *previous {
                index
                    .unwrap_or(0)
                    .checked_sub(1)
                    .unwrap_or(widgets.len() - 1)
            } else {
                index.map_or(0, |i| (i + 1) % widgets.len())
            });
        }
        self.parked_surface_focus.remove(&destination);
        if let Some(next) = index.map(|i| widgets[i])
            && focus != Some(next)
        {
            if let (Some((area, _)), Some(old)) = (owner.filter(|_| !inside), focus) {
                self.parked_surface_focus.insert(area, old);
            }
            ctx.memory_mut(|m| m.request_focus(next));
        }
        !tabs.is_empty()
    }
}

pub(crate) fn plain_tab(modifiers: egui::Modifiers) -> bool {
    !modifiers.alt && !modifiers.ctrl && !modifiers.command && !modifiers.mac_cmd
}
