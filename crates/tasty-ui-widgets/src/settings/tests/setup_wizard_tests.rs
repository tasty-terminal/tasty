use super::*;

fn panel() -> Panel<'static> {
    Panel {
        steps: ["step"; 7],
        step: 5,
        title: "title",
        subtitle: "",
        quit: "quit",
        back: "back",
        primary: "next",
        primary_locks: false,
        skip: None,
        retry: None,
        pinned: None,
        busy: false,
        can_advance: true,
    }
}

/// 높이가 `body`인 내용으로 두 번 그린 판의 크기.
fn drawn(t: &Theme, body: f32, whole: bool) -> egui::Vec2 {
    let ctx = tasty_egui_theme::new_context();
    let mut size = egui::Vec2::ZERO;
    for _ in 0..2 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 2000.0))),
            ..Default::default()
        };
        ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let shown = ui.scope(|ui| {
                        let content = |ui: &mut Ui| {
                            ui.allocate_exact_size(vec2(10.0, body), Sense::hover());
                        };
                        if whole {
                            draw_whole(ui, t, &panel(), content)
                        } else {
                            draw(ui, t, &panel(), content)
                        }
                    });
                    size = shown.response.rect.size();
                });
            });
        })
        .textures_delta
        .clear();
    }
    size
}

#[test]
fn only_the_whole_panel_grows_with_its_content() {
    let t = tasty_themes::mocha_fallback();
    let footer = ControlSize::Md.height(&t) + t.setup_footer_pad_y().value() * 2.0;
    let long = drawn(&t, 900.0, true);
    assert_eq!(long.x, size(&t).x);
    assert!(long.y >= 900.0 + footer, "{long:?}");
    assert_eq!(drawn(&t, 900.0, false), size(&t));
    let short = drawn(&t, 1.0, true).y;
    let rail = ControlSize::Md.height(&t) * 7.0 + t.setup_pad().value() * 2.0;
    assert!(short >= rail + footer && short < size(&t).y, "{short}");
}
