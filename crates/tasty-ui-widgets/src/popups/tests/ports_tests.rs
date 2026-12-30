//! 탭과 즐겨찾기 입력, 행의 크기를 실제로 그린 도형과 응답에서 잰다.
use crate::{
    ControlSize, FavoriteNote, FavoriteStatus, PortFavoriteRow, PortsFavorites, PortsTabs,
};
use tasty_type_appearance::theme::Theme;

fn paint(width: f32, draw: impl Fn(&mut egui::Ui, &Theme)) -> (egui::Context, Vec<egui::Shape>) {
    let ctx = tasty_egui_theme::new_context();
    let th = tasty_themes::mocha_fallback();
    let mut out = egui::FullOutput::default();
    for _ in 0..3 {
        out = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 520.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root, |ui| draw(ui, &th));
                });
            },
        );
        out.textures_delta.clear();
    }
    let mut shapes = Vec::new();
    let mut stack: Vec<_> = out.shapes.into_iter().map(|s| s.shape).collect();
    while let Some(s) = stack.pop() {
        match s {
            egui::Shape::Vec(v) => stack.extend(v),
            _ => shapes.push(s),
        }
    }
    (ctx, shapes)
}

fn text<'a>(shapes: &'a [egui::Shape], label: &str) -> &'a egui::epaint::TextShape {
    shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label}"))
}

#[test]
fn ports_tab_bar_fits_and_hover_only_changes_ink() {
    let th = tasty_themes::mocha_fallback();
    let labels = ["Favorites", "Ports in Tasty terminals", "All ports"];
    for width in [660.0, 205.0] {
        let (ctx, shapes) = paint(width, |ui, th| {
            PortsTabs {
                label: "Port views",
                labels,
                active: 0,
                focus_look: None,
                hover_look: Some(2),
            }
            .show(ui, th);
        });
        let mut tabs = ctx.viewport(|vp| {
            vp.prev_pass
                .widgets
                .layers()
                .flat_map(|(_, v)| v.iter())
                .filter(|w| w.sense.senses_click())
                .map(|w| w.rect)
                .collect::<Vec<_>>()
        });
        tabs.sort_by(|a, b| a.left().total_cmp(&b.left()));
        assert_eq!(tabs.len(), 3);
        assert!((tabs[2].right() + th.spacing_sm.value()) <= width + 0.5);
        assert_eq!(
            tabs[0].height(),
            (th.ports_tab_height() + th.border_width).value()
        );
        assert!((tabs[1].left() - tabs[0].right() - th.ports_tab_gap().value()).abs() < 0.5);
        assert_eq!(text(&shapes, labels[1]).galley.elided, width < 300.0);
        assert!(!shapes.iter().any(|s|matches!(s,egui::Shape::Rect(r) if r.rect==tabs[2] && r.fill!=egui::Color32::TRANSPARENT)));
        let hot = text(&shapes, labels[2]);
        let ink = hot.galley.job.sections[0].format.color;
        assert_eq!(
            if ink == egui::Color32::PLACEHOLDER {
                hot.fallback_color
            } else {
                ink
            },
            th.text_secondary().to_egui()
        );
    }
}

#[test]
fn favorites_reserve_the_note_and_keep_fixed_columns_at_400() {
    let th = tasty_themes::mocha_fallback();
    let addr = "2001:db8:85a3::8a2e:370:7334";
    let detail = "a long process name that takes more room than the row has left for it";
    let rows = [PortFavoriteRow {
        port: 3000,
        address: Some(addr.into()),
        detail: detail.into(),
        status: FavoriteStatus::Open,
        remove: "Remove".into(),
    }];
    let mut y = None;
    for width in [660.0, 400.0] {
        for note in [
            FavoriteNote::Hint("hint"),
            FavoriteNote::Invalid("bad"),
            FavoriteNote::Duplicate("repeat"),
        ] {
            let (ctx, shapes) = paint(width, |ui, th| {
                PortsFavorites {
                    placeholder: "port",
                    add: "add",
                    note,
                    empty_title: "empty",
                    empty_sub: "help",
                    any_address: "any",
                    open: "open",
                    closed: "closed",
                    checking: "checking",
                    failed: "failed",
                    rows: &rows,
                    focus: None,
                    scroll_to_end: false,
                    reduced_motion: true,
                }
                .show(ui, th, &mut "80".into());
            });
            let port = text(&shapes, "3000");
            let address = text(&shapes, addr);
            let status = text(&shapes, "open");
            let button = ctx
                .viewport(|vp| {
                    vp.prev_pass
                        .widgets
                        .layers()
                        .flat_map(|(_, v)| v.iter())
                        .filter(|w| {
                            w.sense.senses_click()
                                && w.rect
                                    .y_range()
                                    .contains(status.pos.y + status.galley.size().y * 0.5)
                        })
                        .map(|w| w.rect)
                        .max_by(|a, b| a.right().total_cmp(&b.right()))
                })
                .unwrap();
            assert_eq!(button.width(), ControlSize::Sm.height(&th));
            assert!((width - button.right() - th.ports_pad_x().value()).abs() < 0.5);
            let start = th.ports_pad_x() + th.port_port_col_width() + th.spacing_md;
            assert!((address.pos.x - start.value()).abs() < 1.0);
            let state_width = button.left() - th.spacing_md.value() - status.pos.x
                + th.status_dot_size().value()
                + th.spacing_xs.value();
            assert!((state_width - th.port_favorites_state_min_width().value()).abs() < 1.0);
            assert!(text(&shapes, detail).galley.elided);
            if width == 400.0 {
                assert!(address.galley.elided);
            }
            let expected = th.spacing_md
                + th.input_height()
                + th.port_favorites_note_height()
                + th.spacing_xs
                + th.border_width
                + th.port_favorites_list_row_height() * 0.5;
            assert!((button.center().y - expected.value()).abs() < 1.0);
            assert_eq!(*y.get_or_insert(port.pos.y), port.pos.y);
        }
    }
}
