//! The paint list and Area hit test must agree even when registration order differs from z.
use crate::adapters::ui::popup::order_popup_layers;
use egui::{Area, Color32, Id, LayerId, Order, Rect, pos2, vec2};

#[test]
fn alternating_host_plugin_host_popups_follow_individual_order_and_keep_their_covers_below() {
    let ctx = tasty_egui_theme::new_context();
    let layer = |name| LayerId::new(Order::Foreground, Id::unique(name));
    let low = layer("host low");
    let block = layer("plugin cover");
    let shell = layer("plugin shell");
    let high = layer("host high");
    let menu = layer("dropdown");
    let rect = Rect::from_min_size(pos2(50.0, 50.0), vec2(120.0, 100.0));
    for (middle_z, menu_visible, child) in [
        (2, false, false),
        (2, false, false),
        (4, false, false),
        (2, true, false),
        (2, true, true),
    ] {
        ctx.run_pass(Default::default(), |ctx| {
            for id in [high, low, block] {
                Area::new(id.id)
                    .order(id.order)
                    .fixed_pos(rect.min)
                    .show(ctx, |ui| {
                        ui.allocate_exact_size(rect.size(), egui::Sense::click());
                    });
            }
            // Plugin mesh shells paint without an Area. Its cover receives widget input.
            ctx.layer_painter(shell)
                .rect_filled(rect, 0.0, Color32::RED);
            if menu_visible {
                Area::new(menu.id)
                    .order(menu.order)
                    .fixed_pos(rect.min)
                    .show(ctx, |ui| {
                        ui.allocate_exact_size(rect.size(), egui::Sense::click());
                    });
            }
            let mut layers = vec![(1, low), (3, high), (middle_z, block), (middle_z, shell)];
            if child {
                layers.push((1, menu));
            }
            order_popup_layers(ctx, &mut layers, menu_visible.then_some(menu).into_iter());
        })
        .textures_delta
        .clear();
        let ids: Vec<_> = ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| [low, block, shell, high, menu].contains(l))
                .collect()
        });
        let mut expected = if middle_z < 3 {
            vec![low, block, shell, high]
        } else {
            vec![low, high, block, shell]
        };
        if child {
            expected.insert(1, menu);
        } else if menu_visible {
            expected.push(menu);
        }
        assert_eq!(ids, expected);
        assert_eq!(
            ctx.layer_id_at(rect.center()),
            Some(if menu_visible && !child {
                menu
            } else if middle_z < 3 {
                high
            } else {
                block
            })
        );
    }
}
