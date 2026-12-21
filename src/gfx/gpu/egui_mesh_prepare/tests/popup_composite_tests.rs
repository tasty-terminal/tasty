//! Read back the main and page-clipped GPU images of the same three overlapping popup layers.

use super::*;
use crate::adapters::ui::popup::order_popup_layers;
use crate::gfx::gpu::overlay_paint::overlay_shapes;
use crate::plugin_bridge::popup_render::PopupMeshPaint;
use crate::state::pointer::webview_overlay::{OverlayTarget, TargetKind};
use egui::{Color32, Id, LayerId, Order, Rect, pos2};
use tasty_utils::local_path::LocalPathExt as _;

fn band(left: f32, right: f32) -> Rect {
    Rect::from_min_max(pos2(left, 0.0), pos2(right, 32.0))
}

impl GpuState {
    /// Pixel readback assertion for window-system test harnesses.
    // reason: the isolated native window runner is available on X11
    #[allow(
        dead_code,
        reason = "the isolated native window runner is available on X11"
    )]
    pub(crate) fn verify_popup_stack_pixels(&mut self) {
        let ctx = tasty_egui_theme::new_context();
        let layer = |id| LayerId::new(Order::Foreground, Id::unique(id));
        let [back, middle, front] = ["back", "mesh", "front"].map(layer);
        let screen = band(0.0, 80.0);
        let mesh_rect = band(16.0, 80.0);
        let target = |kind, layer| OverlayTarget {
            kind,
            layer,
            rect: screen,
            opaque_rect: screen,
            paint_rect: screen,
            scrim: None,
        };
        let targets = [
            target(TargetKind::HostPopup, front),
            target(TargetKind::PluginPopup, middle),
            target(TargetKind::HostPopup, back),
        ];
        let mut page_shapes = Vec::new();
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                ctx.layer_painter(front)
                    .rect_filled(band(32.0, 48.0), 0.0, Color32::BLUE);
                ctx.layer_painter(back)
                    .rect_filled(screen, 0.0, Color32::RED);
                ctx.layer_painter(middle).add(egui::PaintCallback {
                    rect: mesh_rect,
                    callback: std::sync::Arc::new(PopupMeshPaint {
                        instance: 1,
                        region: crate::plugin_bridge::mesh_region_of(mesh_rect, 1.0),
                    }),
                });
                order_popup_layers(
                    ctx,
                    &mut [(3, front), (1, back), (2, middle)],
                    std::iter::empty(),
                );
                page_shapes = overlay_shapes(ctx, &targets, &[band(20.0, 48.0), band(60.0, 80.0)]);
            },
        );
        ensure_mesh_target(
            &mut self.egui_mesh_popup_targets,
            1,
            &self.device,
            self.config.format,
        );
        let plugin = self.egui_mesh_popup_targets.get_mut(&1).unwrap();
        let mut green = egui::Mesh::default();
        green.add_colored_rect(band(0.0, 64.0), Color32::GREEN);
        plugin.shapes.adopt(
            vec![egui::ClippedPrimitive {
                clip_rect: band(0.0, 64.0),
                primitive: egui::epaint::Primitive::Mesh(green),
            }],
            1.0,
            1,
        );
        for (id, image) in output
            .textures_delta
            .set
            .iter()
            .flat_map(|(id, deltas)| deltas.iter().map(move |delta| (id, delta)))
        {
            plugin
                .renderer
                .update_texture(&self.device, &self.queue, *id, image);
        }
        let dir = tempfile::tempdir().unwrap();
        for (name, shapes) in [("window", output.shapes), ("pages", page_shapes)] {
            let tex = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(name),
                size: wgpu::Extent3d {
                    width: 80,
                    height: 32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            self.render_egui_pass_and_mesh_popups(
                &tex.create_view(&Default::default()),
                &output.textures_delta,
                &ctx.tessellate(shapes, 1.0),
                &egui_wgpu::ScreenDescriptor {
                    size_in_pixels: [80, 32],
                    pixels_per_point: 1.0,
                },
            );
            let path = dir.path().join_local(format!("{name}.png"));
            self.capture_frame_to_png(&tex, 80, 32, &path);
            let image = image::open(path).unwrap().into_rgb8();
            let pixels = [8, 24, 40, 56, 64].map(|x| image.get_pixel(x, 16).0);
            let green = [0, 255, 0];
            let blue = [0, 0, 255];
            let black = [0, 0, 0];
            let expected = if name == "window" {
                [[255, 0, 0], green, blue, green, green]
            } else {
                [black, green, blue, black, green]
            };
            assert_eq!(pixels, expected, "{name}");
        }
        output.textures_delta.clear();
    }
}
