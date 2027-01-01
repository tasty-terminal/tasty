//! 실제 갤러리 그리기 경로에 프레임별 입력을 보낸다.
use super::super::*;
use crate::catalog::components::viewers::workflow;
use egui::{Event, Modifiers, PointerButton, Pos2};

struct Stage {
    ctx: egui::Context,
    draw: fn(&mut Ui, &Theme),
    words: Vec<(String, Rect)>,
    cards: Vec<(Rect, Rect)>,
    reduced_motion: bool,
}
impl Stage {
    fn new(draw: fn(&mut Ui, &Theme)) -> Self {
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        let mut s = Self {
            ctx,
            draw,
            words: vec![],
            cards: vec![],
            reduced_motion: true,
        };
        s.render(vec![]);
        s.render(vec![]);
        s
    }
    fn render(&mut self, events: Vec<Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 960.))),
            events,
            ..Default::default()
        };
        let mut t = tasty_themes::mocha_fallback();
        t.reduced_motion = self.reduced_motion;
        let mut out = self.ctx.run_pass(input, |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| (self.draw)(ui, &t));
            })
        });
        out.textures_delta.clear();
        self.words.clear();
        self.cards.clear();
        for shape in out.shapes {
            if let egui::Shape::Rect(r) = &shape.shape
                && r.stroke.color == t.workflow_node_border().to_egui()
            {
                self.cards.push((r.rect, shape.clip_rect));
            }
            if let egui::Shape::Text(s) = shape.shape {
                self.words.push((
                    s.galley.text().into(),
                    s.galley.rect.translate(s.pos.to_vec2()),
                ));
            }
        }
    }
    fn rect(&self, label: &str) -> Rect {
        self.words
            .iter()
            .find(|(s, _)| s == label)
            .unwrap_or_else(|| panic!("missing {label} in {:?}", self.words))
            .1
    }
    fn count(&self, label: &str) -> usize {
        self.words.iter().filter(|(s, _)| s == label).count()
    }
    fn click(&mut self, label: &str) {
        self.click_at(self.rect(label).center());
    }
    fn click_at(&mut self, pos: Pos2) {
        self.render(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.render(vec![Event::PointerButton {
                pos,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.render(vec![]);
    }
    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.render(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
    fn zoom(&mut self, label: &str, steps: f32) {
        let pos = self.rect(label).center();
        self.render(vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0., steps),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::COMMAND,
            },
        ]);
        self.render(vec![]);
    }
}

fn check_laptop_reveal(target: &str) {
    let mut stage = Stage::new(live::draw);
    stage.reduced_motion = false;
    stage.render(vec![]);
    let t = tasty_themes::mocha_fallback();
    let laptop = |stage: &Stage| {
        let name = stage.rect("old-laptop").center();
        *stage.cards.iter().find(|(r, _)| r.contains(name)).unwrap()
    };
    let (before, canvas) = laptop(&stage);
    assert_eq!(canvas.width(), t.network_window_width().value());
    let boundary = canvas.right() - t.graph_drawer_width().value();
    assert!(before.right() > boundary);
    stage.click(target);
    let mut sliding = false;
    let start = stage.ctx.input(|i| i.time);
    while stage.ctx.input(|i| i.time) - start < t.graph_drawer_motion().to_secs_f64() {
        stage.render(vec![]);
        let (_, clip) = laptop(&stage);
        sliding |= boundary < clip.right() && clip.right() < canvas.right();
    }
    assert!(sliding);
    assert_eq!(stage.count("old-laptop"), 2);
    let (card, exposed) = laptop(&stage);
    assert_eq!(exposed.right(), boundary);
    assert_eq!(card.size(), before.size());
    assert!(
        exposed
            .shrink(t.graph_reveal_margin().value())
            .contains_rect(card)
    );
}

#[test]
fn animated_drawer_leaves_clicked_card_visible() {
    check_laptop_reveal("old-laptop");
}

#[test]
fn animated_drawer_leaves_card_found_by_count_visible() {
    check_laptop_reveal(&format!("{} 1", copy(None).reach_silent));
}

#[test]
fn tools_reopens_the_window_and_running_survives_close() {
    let mut s = Stage::new(live::draw);
    let c = copy(None);
    s.click(c.configure_button);
    s.key(Key::Escape);
    assert_eq!(s.count(c.tab_configure), 0);
    s.key(Key::Enter);
    let item = t("network_window.tools_menu_item");
    assert_eq!(s.count(item), 1, "{:?}", s.words);
    for _ in 0..=tools().1 {
        s.key(Key::ArrowDown);
    }
    s.key(Key::Enter);
    assert_eq!(s.count(c.tab_configure), 1);
    assert!(s.words.iter().any(|(w, _)| w.contains("cfg-0a42")));
    s.click("Finish configuring now");
    s.click(c.tab_nodes);
    s.click("lab-hub");
    s.click_at(
        s.words
            .iter()
            .rfind(|(word, _)| word == c.tab_network)
            .unwrap()
            .1
            .center(),
    );
    assert!(s.words.iter().any(|(w, _)| w.contains("3 / 8")));
    s.click(c.tab_nodes);
    assert!(s.count("lab-hub") >= 2);
    s.click(c.view_in_graph);
    assert!(s.count("lab-hub") >= 2);
    s.key(Key::Escape);
    assert_eq!(s.count(c.tab_configure), 1);
    s.key(Key::Escape);
    s.click(t("sidebar.tools_button"));
    s.click(item);
    assert_eq!(s.count(c.tab_configure), 1);
}

#[test]
fn existing_graphs_keep_pointer_zoom_and_selection_without_card_navigation() {
    let surface = |ui: &mut Ui, th: &Theme| {
        workflow::surface::paint(
            ui,
            th,
            ui.max_rect(),
            &[workflow::build_workflow()],
            "graph",
            None,
            None,
        );
    };
    for (draw, name) in [
        (surface as fn(&mut Ui, &Theme), "checkout"),
        (workflow::child::draw, "Parent"),
    ] {
        let mut s = Stage::new(draw);
        let width = s.rect(name).width();
        s.zoom(name, 1.);
        assert!(s.rect(name).width() > width);
        s.zoom(name, -1.);
        assert!((s.rect(name).width() - width).abs() < 1.);
        s.click(name);
        assert!(s.count(name) >= 2, "drawer for {name}");
        s.key(Key::ArrowDown);
        assert!(s.count(name) >= 2);
    }
}

#[test]
fn child_canvas_without_navigation_does_not_add_a_tab_stop_per_card() {
    let mut stage = Stage::new(|ui, t| {
        workflow::child::draw(ui, t);
        let next = ui.interact(
            ui.available_rect_before_wrap(),
            ui.scope_id().with("after"),
            Sense::FOCUSABLE,
        );
        if next.has_focus() {
            ui.label("after canvas");
        }
    });
    stage.key(Key::Tab);
    assert_eq!(stage.count("after canvas"), 0);
    stage.key(Key::Tab);
    assert_eq!(stage.count("after canvas"), 1);
}
