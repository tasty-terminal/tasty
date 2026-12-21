use egui::{Context, Id, RawInput, Rect, Shape, pos2, vec2};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    NotificationJump, NotificationLabels, NotificationPanelState, NotificationRow,
    NotificationTone, notification_panel,
};

type ScrollState = egui::containers::scroll_area::State;

/// The scroll area puts its content on a whole pixel, so a row kept by a fractional offset can
/// move by up to half a pixel. The context draws at one pixel per point.
const HALF_PIXEL: f32 = 0.5;

fn row(id: u64, title: &'static str) -> NotificationRow<'static> {
    NotificationRow {
        id,
        title,
        tone: NotificationTone::Info,
        unread: true,
        body: "A body that wraps inside the narrow popup and can be expanded.",
        source: "workspace",
        source_tail: None,
        jump: NotificationJump::Available,
        time: "1m",
    }
}

fn frame(
    ctx: &Context,
    panel: &mut NotificationPanelState,
    rows: &[NotificationRow<'_>],
) -> (Id, Vec<egui::epaint::ClippedShape>) {
    let th = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
    let labels = NotificationLabels {
        levels: ["Errors", "Warnings", "Info"],
        no_unread: "No unread",
        empty: "Empty",
        mark_all: "Mark all read",
        mark_read: "Read",
        jump: "Jump",
        closed: "Closed",
        source_closed: "Source closed",
        more: "More",
        less: "Less",
    };
    let mut id = Id::NULL;
    let mut output = ctx.run_pass(
        RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(352.0, 300.0))),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    id = ui.make_persistent_id(egui::IdSalt::new("scroll_area"));
                    assert!(
                        notification_panel(ui, &th, rows, &labels, panel, false).is_empty(),
                        "rendering must not acknowledge notifications"
                    );
                })
            });
        },
    );
    output.textures_delta.clear();
    (id, output.shapes)
}

fn title_y(shapes: &[egui::epaint::ClippedShape], title: &str) -> f32 {
    shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.job.text == title => Some(text.pos.y),
            _ => None,
        })
        .expect("the anchored title must be painted")
}

#[test]
fn arrival_keeps_the_visible_item_and_closing_the_stage_discards_the_anchor() {
    let ctx = tasty_egui_theme::new_context();
    let mut panel = NotificationPanelState::default();
    let mut rows = vec![
        row(4, "Fourth"),
        row(3, "Third"),
        row(2, "Second"),
        row(1, "First"),
    ];
    let (id, _) = frame(&ctx, &mut panel, &rows);
    let mut scroll = ScrollState::load(&ctx, id).expect("scroll state");
    scroll.set_offset(egui::vec2(0.0, 100.0));
    scroll.store(&ctx, id);
    let (_, before) = frame(&ctx, &mut panel, &rows);
    assert!(ScrollState::load(&ctx, id).unwrap().unclamped_offset().y > 0.0);
    rows.insert(0, row(5, "Fifth"));
    rows.pop();
    let (_, after) = frame(&ctx, &mut panel, &rows);
    assert!(
        (title_y(&before, "Third") - title_y(&after, "Third")).abs() <= HALF_PIXEL,
        "arrival and FIFO eviction must preserve the visible row"
    );
    ctx.data_mut(|data| data.remove::<ScrollState>(id));
    rows.insert(0, row(6, "Sixth"));
    frame(&ctx, &mut panel, &rows);
    assert_eq!(
        ScrollState::load(&ctx, id).unwrap().unclamped_offset().y,
        0.0,
        "opening after stage close starts at the top"
    );
}

#[test]
fn coalesced_arrival_keeps_existing_visible_row() {
    let ctx = tasty_egui_theme::new_context();
    let mut panel = NotificationPanelState::default();
    let mut rows = vec![
        row(5, "Fifth"),
        row(4, "Fourth"),
        row(3, "Third"),
        row(2, "Second"),
        row(1, "First"),
    ];
    rows[0].body = "";
    let (id, _) = frame(&ctx, &mut panel, &rows);
    let mut scroll = ScrollState::load(&ctx, id).unwrap();
    scroll.set_offset(egui::vec2(0.0, 100.0));
    scroll.store(&ctx, id);
    let (_, before) = frame(&ctx, &mut panel, &rows);
    // The store preserves ID/order when a new notification coalesces with this row.
    rows[0].body = "New content that wraps into multiple lines above the viewport, delivered by a coalesced notification.";
    let (_, after) = frame(&ctx, &mut panel, &rows);
    let before_y = title_y(&before, "Third");
    let after_y = title_y(&after, "Third");
    assert!(
        (before_y - after_y).abs() < 0.1,
        "coalesced arrival moved visible row: {before_y} -> {after_y}"
    );
    rows[0].body = "";
    let (_, shorter) = frame(&ctx, &mut panel, &rows);
    assert!(
        (title_y(&shorter, "Third") - before_y).abs() < 0.1,
        "shrinking a row above the viewport must also preserve the visible row"
    );
    let mut scroll = ScrollState::load(&ctx, id).unwrap();
    scroll.set_offset(scroll.unclamped_offset() + egui::vec2(0.0, 20.0));
    scroll.store(&ctx, id);
    let (_, moved) = frame(&ctx, &mut panel, &rows);
    assert!(
        (title_y(&moved, "Third") - (before_y - 20.0)).abs() < 0.1,
        "unchanged layout must not undo the user's scroll"
    );
}

#[test]
fn plugin_ids_keep_their_tail_and_expand_without_a_jump_button() {
    let ctx = tasty_egui_theme::new_context();
    let mut state = NotificationPanelState::default();
    let mut plugin = row(17, "Logs");
    plugin.source = "Plugin com.example.infrastructure.notifications.structured-log-viewer";
    plugin.source_tail = plugin.source.strip_prefix("Plugin ");
    plugin.jump = NotificationJump::Hidden;
    let rows = [plugin];
    let (_, collapsed) = frame(&ctx, &mut state, &rows);
    let source = |shapes: &[egui::epaint::ClippedShape]| {
        let mut found = None;
        for shape in shapes {
            if let Shape::Text(text) = &shape.shape {
                let galley = &text.galley;
                assert_ne!(galley.text(), "Jump");
                if galley.text().starts_with("Plugin ") {
                    found = Some((galley.text().to_owned(), galley.rows.len(), galley.elided));
                }
            }
        }
        found.expect("source line")
    };
    let (short, lines, elided) = source(&collapsed);
    assert!(
        short.starts_with("Plugin …") && short.ends_with("viewer"),
        "{short}"
    );
    assert_eq!((lines, elided), (1, false));
    state.expanded = Some(17);
    let (_, expanded) = frame(&ctx, &mut state, &rows);
    let (full, lines, elided) = source(&expanded);
    assert_eq!(full, rows[0].source);
    assert!(lines > 1 && !elided);
}
