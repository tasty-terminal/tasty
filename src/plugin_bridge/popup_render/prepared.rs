//! Placement shared by host hit testing and the plugin paint pass.

use egui::emath::GuiRounding as _;
use egui::{Context, Pos2, Rect};

use super::{MeshSnap, SnapDisplay, mesh_snapshots, place_visible, scrim_plan};
use crate::adapters::ui::LayoutContext;
use crate::adapters::ui::popup::{
    self, display,
    key_input::occlusion::{Occluder, PluginClip},
};
use crate::app::plugins::plugin_display::PluginDisplay;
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
    init_policies(state, manager);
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
    let pointer = crate::adapters::ui::popup::key_input::route::RoutedPress::egui_press(ctx)
        .map(|(pos, _)| state.press_snapshot.map_or(pos, |s| s.pos))
        .or_else(|| ctx.input(|i| i.pointer.hover_pos()));
    let mut placed = place_visible(
        snaps,
        layout,
        ctx.viewport_rect(),
        pointer,
        |id| state.popups.plugin_is_expanded(id),
        display::collapsed_frames(ctx),
    );
    // 가운데 정렬은 상자를 픽셀 사이에 놓을 수 있다. 콘텐츠 mesh 는 그 자리에 그대로 합성되어 글자가 흐려지므로
    // 상자를 물리 픽셀에 맞춘다.
    let ppp = ctx.pixels_per_point();
    for (snap, rect) in &mut placed {
        if !matches!(snap.display, SnapDisplay::Collapsed(_)) {
            *rect = rect.round_to_pixels(ppp);
        }
    }
    let scrims = scrim_plan(&placed, layout, ctx.viewport_rect());
    let prepared = PreparedPopups {
        placed,
        live_plugins,
        pointer,
        scrims,
    };
    prepared.publish(state);
    prepared
}

/// 순번을 복사하기 전에 선언을 넣는다. 처음 그리는 인스턴스의 순번은 이때 선언에 따라 바뀔 수 있고, 상자·덮개·그리기
/// 순서가 모두 바뀐 순번을 써야 한다.
fn init_policies(state: &mut RequestContext, manager: Option<PluginDisplay<'_>>) {
    let Some(manager) = manager else {
        return;
    };
    let policies: Vec<(u64, popup::PopupInputPolicy)> = manager
        .local_popups(&state.popups)
        .map(|(id, inst, ..)| (id, (&inst.contribute.to_decl()).into()))
        .collect();
    for (id, policy) in policies {
        state.popups.init_plugin_policy(id, policy);
    }
}

impl PreparedPopups {
    fn publish(&self, state: &mut RequestContext) {
        state.popup_paint.plugin.boxes.clear();
        state.popup_paint.plugin.covers.clear();
        state.popup_paint.plugin_clips.clear();
        for ((snap, rect), cover) in self.placed.iter().zip(&self.scrims.0) {
            let owner = self.live_plugins.get(&snap.instance_id).map(|(_, key)| {
                (
                    popup::key_input::focus::PopupNode::Plugin(snap.instance_id),
                    *key,
                )
            });
            state.popup_paint.plugin.boxes.push(Occluder {
                owner,
                rect: *rect,
                z_seq: snap.z_seq,
            });
            let clip = match snap.display {
                SnapDisplay::Collapsed(_) => PluginClip::Collapsed(*cover),
                _ => PluginClip::Outlined(*cover),
            };
            let clips = &mut state.popup_paint.plugin_clips;
            clips.insert(snap.instance_id, clip);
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
