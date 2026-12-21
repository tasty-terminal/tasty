//! The source of an egui copy against real egui passes: a focused text field with "b" of "abc"
//! selected gets a `Cut`, and the pass's input and output go through `HeldEguiCopy` as
//! `GpuState::take_pass_input` and `apply_egui_output` do.
use super::{HeldEguiCopy, hold_copied_text};

const FIELD: &str = "field";

/// What the pass draws: an editable field, a read-only one, or an editable one next to a button
/// that copies other text in the same pass.
#[derive(Clone, Copy)]
enum Scene {
    Editable,
    ReadOnly,
    EditableAndButtonCopy,
}

struct Window {
    ctx: egui::Context,
    text: String,
    scene: Scene,
    held: HeldEguiCopy,
}

impl Window {
    /// Two passes to settle, then the field is focused with "b" selected.
    fn new(scene: Scene) -> Self {
        let mut window = Self {
            ctx: tasty_egui_theme::new_context(),
            text: "abc".into(),
            scene,
            held: HeldEguiCopy::default(),
        };
        window.pass(Vec::new());
        let id = egui::Id::unique(FIELD);
        window.ctx.memory_mut(|m| m.request_focus(id));
        window.pass(Vec::new());
        let mut state = egui::text_edit::TextEditState::load(&window.ctx, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(1),
                egui::text::CCursor::new(2),
            )));
        state.store(&window.ctx, id);
        window.held = HeldEguiCopy::default();
        window
    }

    fn pass(&mut self, events: Vec<egui::Event>) {
        self.held.pass_input(&events);
        let input = egui::RawInput {
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            ..Default::default()
        };
        let (text, scene) = (&mut self.text, self.scene);
        let mut output = self.ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let id = egui::Id::unique(FIELD);
                    match scene {
                        Scene::ReadOnly => {
                            let mut shown: &str = text.as_str();
                            ui.add(egui::TextEdit::singleline(&mut shown).id(id));
                        }
                        Scene::Editable | Scene::EditableAndButtonCopy => {
                            ui.add(egui::TextEdit::singleline(text).id(id));
                        }
                    }
                    if matches!(scene, Scene::EditableAndButtonCopy) {
                        ui.ctx().copy_text("other".into());
                    }
                })
            });
        });
        output.textures_delta.clear();
        hold_copied_text(&mut self.held, output.platform_output);
    }

    fn copied(&self) -> Option<(String, bool)> {
        self.held.copy().map(|c| (c.text.clone(), c.cut))
    }
}

/// Given an editable field with a selection, When a cut reaches it, Then the text leaves the field
/// and the copy is a cut.
#[test]
fn a_cut_in_an_editable_field_is_a_cut() {
    let mut window = Window::new(Scene::Editable);
    window.pass(vec![egui::Event::Cut]);
    assert_eq!(window.text, "ac");
    assert_eq!(window.copied(), Some(("b".into(), true)));
}

/// Given a read-only field with a selection, When a cut reaches it, Then nothing leaves the field
/// and the copy is a plain copy.
#[test]
fn a_cut_in_a_read_only_field_is_a_copy() {
    let mut window = Window::new(Scene::ReadOnly);
    window.pass(vec![egui::Event::Cut]);
    assert_eq!(window.text, "abc");
    assert_eq!(window.copied(), Some(("b".into(), false)));
}

/// Given a cut in a field and a button that copies other text in the same pass, Then the copy that
/// wins is the button's and it is not called a cut.
#[test]
fn a_button_copy_in_the_pass_of_a_cut_is_not_a_cut() {
    let mut window = Window::new(Scene::EditableAndButtonCopy);
    window.pass(vec![egui::Event::Cut]);
    assert_eq!(window.text, "ac");
    assert_eq!(window.copied(), Some(("other".into(), false)));
}

/// Given a cut and a copy in the same pass input, Then the copy is not called a cut.
#[test]
fn a_cut_with_a_copy_in_the_same_pass_is_a_copy() {
    let mut window = Window::new(Scene::Editable);
    window.pass(vec![egui::Event::Copy, egui::Event::Cut]);
    assert_eq!(window.copied().map(|(_, cut)| cut), Some(false));
}

/// Given a pass that egui runs twice (`request_discard`), When a cut is in its input, Then the
/// accumulated output of both runs still makes it a cut.
#[test]
fn a_cut_in_a_discarded_and_rerun_pass_is_a_cut() {
    let mut window = Window::new(Scene::Editable);
    window
        .ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(2).unwrap());
    let mut discarded = false;
    window.held.pass_input(&[egui::Event::Cut]);
    let input = egui::RawInput {
        events: vec![egui::Event::Cut],
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 300.0),
        )),
        ..Default::default()
    };
    let text = &mut window.text;
    let mut output = window.ctx.run_pass(input, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                ui.add(egui::TextEdit::singleline(text).id(egui::Id::unique(FIELD)));
            })
        });
        if !discarded {
            discarded = true;
            ctx.request_discard("test");
        }
    });
    output.textures_delta.clear();
    hold_copied_text(&mut window.held, output.platform_output);
    assert!(discarded);
    assert_eq!(window.text, "ac");
    assert_eq!(window.copied(), Some(("b".into(), true)));
}
