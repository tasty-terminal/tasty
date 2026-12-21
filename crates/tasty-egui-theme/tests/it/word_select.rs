//! Double clicking a word in a text field selects that word, Hangul included.
//!
//! egui ends a word by the Unicode rules and at `.` (since 0.37). Before, only runs of ASCII
//! letters, digits and underscores were words, so double clicking Hangul also took the words
//! around it. A `.` ended a word under both rules.

use egui::text::CCursorRange;
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};

struct Field {
    ctx: egui::Context,
    text: String,
    time: f64,
    galley: Option<(Pos2, std::sync::Arc<egui::Galley>)>,
}

impl Field {
    fn new(text: &str) -> Self {
        let mut field = Self {
            ctx: tasty_egui_theme::new_context(),
            text: text.to_owned(),
            time: 0.0,
            galley: None,
        };
        field.pass(Vec::new());
        field.pass(Vec::new());
        field
    }

    fn id() -> egui::Id {
        egui::Id::unique("word-select-field")
    }

    fn pass(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        let input = RawInput {
            events,
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 200.0))),
            ..Default::default()
        };
        let text = &mut self.text;
        let mut galley = None;
        let mut output = self.ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let edit = egui::TextEdit::singleline(text).id(Self::id());
                    let out = tasty_egui_theme::TextField::new(edit).show(ui);
                    galley = Some((out.galley_pos, out.galley));
                });
            });
        });
        output.textures_delta.clear();
        self.galley = galley;
    }

    /// The middle of the glyph at `index`, in screen points.
    fn glyph_center(&self, index: usize) -> Pos2 {
        let (pos, galley) = self.galley.as_ref().expect("a laid out field");
        let glyph = &galley.rows[0].glyphs[index];
        let row = &galley.rows[0];
        *pos + row.pos.to_vec2() + vec2(glyph.pos.x + glyph.advance_width * 0.5, row.size.y * 0.5)
    }

    fn double_click(&mut self, at: Pos2) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.pass(vec![Event::PointerMoved(at)]);
        self.pass(vec![button(true)]);
        self.pass(vec![button(false)]);
        self.pass(vec![button(true)]);
        self.pass(vec![button(false)]);
    }

    fn selected(&self) -> String {
        let state = egui::text_edit::TextEditState::load(&self.ctx, Self::id()).expect("state");
        let range: CCursorRange = state.cursor.char_range().expect("a selection");
        let [min, max] = range.sorted_cursors();
        self.text
            .chars()
            .skip(min.index.0)
            .take(max.index.0 - min.index.0)
            .collect()
    }
}

#[test]
fn double_clicking_hangul_selects_only_that_word() {
    let mut field = Field::new("한글 단어 abc");
    // The middle of "단" puts the cursor inside the word.
    let at = field.glyph_center(3);
    field.double_click(at);
    assert_eq!(field.selected(), "단어");
}

#[test]
fn a_dot_ends_a_word() {
    let mut field = Field::new("www.example.com");
    let at = field.glyph_center(6);
    field.double_click(at);
    assert_eq!(field.selected(), "example");
}
