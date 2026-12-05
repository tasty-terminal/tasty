//! Placement shared by host hit testing and the plugin paint pass.

use egui::{Context, Pos2, Rect};

use super::{MeshSnap, mesh_snapshots, place_visible, scrim_plan};
use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::{self, display, occlusion::Occluder};
use crate::app::plugin_display::PluginDisplay;
use crate::state::RequestContext;

pub(crate) struct PreparedPopups {
    pub(super) placed: Vec<(MeshSnap, Rect)>,
    pub(super) live_plugins: std::collections::BTreeMap<u64, (String, tasty_model::NodeKey)>,
    pub(super) pointer: Option<Pos2>,
    pub(super) scrims: (Vec<Rect>, Vec<bool>),
}

/// Publish the same boxes and covers to the host before it handles this pass's input.
pub(crate) fn prepare_plugin_popups(
    ctx: &Context,
    state: &mut RequestContext,
    manager: Option<PluginDisplay<'_>>,
    layout: Option<&LayoutContext>,
) -> PreparedPopups {
    let snaps = manager
        .map(|m| mesh_snapshots(m.local_popups(&state.popups)))
        .unwrap_or_default();
    let live_plugins = snaps
        .iter()
        .filter_map(|s| {
            Some((
                s.instance_id,
                (
                    s.plugin_id.clone(),
                    state.popups.plugin_node_key(s.instance_id)?,
                ),
            ))
        })
        .collect();
    let pointer = crate::adapters::ui::popup::route::RoutedPress::egui_press(ctx)
        .map(|(pos, _)| state.press_snapshot.map_or(pos, |s| s.pos))
        .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
    let placed = place_visible(
        snaps,
        layout,
        ctx.screen_rect(),
        pointer,
        |id| state.popups.plugin_is_expanded(id),
        display::collapsed_frames(ctx),
    );
    let scrims = scrim_plan(&placed, layout, ctx.screen_rect());
    let prepared = PreparedPopups {
        placed,
        live_plugins,
        pointer,
        scrims,
    };
    prepared.publish(state);
    prepared
}

impl PreparedPopups {
    fn publish(&self, state: &mut RequestContext) {
        state.popup_paint.plugin.boxes.clear();
        state.popup_paint.plugin.covers.clear();
        for ((snap, rect), cover) in self.placed.iter().zip(&self.scrims.0) {
            state
                .popups
                .init_plugin_policy(snap.instance_id, snap.policy);
            let owner = self
                .live_plugins
                .get(&snap.instance_id)
                .map(|(_, key)| (popup::focus::PopupNode::Plugin(snap.instance_id), *key));
            state.popup_paint.plugin.boxes.push(Occluder {
                owner,
                rect: *rect,
                z_seq: snap.z_seq,
            });
            if snap.covers() {
                state.popup_paint.plugin.covers.push(Occluder {
                    owner,
                    rect: *cover,
                    z_seq: snap.z_seq,
                });
            }
        }
        state.popups.set_plugin_displays(
            self.placed
                .iter()
                .map(|(s, _)| (s.instance_id, s.display.parent_display())),
        );
    }

    pub(super) fn remove_closed(
        &mut self,
        state: &mut RequestContext,
        layout: Option<&LayoutContext>,
        screen: Rect,
    ) {
        self.live_plugins
            .retain(|id, (_, key)| state.popups.plugin_node_key(*id) == Some(*key));
        let count = self.placed.len();
        self.placed
            .retain(|(snap, _)| self.live_plugins.contains_key(&snap.instance_id));
        if self.placed.len() != count {
            self.scrims = scrim_plan(&self.placed, layout, screen);
            self.publish(state);
        }
    }
}
