use super::*;
use egui::{Event, ImeEvent, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

const TEXT: &str = "correct horse";
const SHOW: &str = "Show password";
const HIDE: &str = "Hide password";
/// 툴팁이 포인터를 덮지 않도록 칸 위에 비워 두는 높이.
const FIELD_TOP: LogicalPx = LogicalPx(80.0);

struct Harness {
    ctx: egui::Context,
    theme: Theme,
    field: SecretField,
    time: f64,
    enabled: bool,
    always_shown: bool,
    rect: Rect,
}

fn field_id() -> egui::Id {
    egui::Id::unique("secret")
}

impl Harness {
    fn new() -> Self {
        let mut field = SecretField::new(field_id());
        field.fill(TEXT);
        let mut harness = Self {
            ctx: tasty_egui_theme::new_context(),
            theme: tasty_themes::mocha_fallback(),
            field,
            time: 0.0,
            enabled: true,
            always_shown: false,
            rect: Rect::NOTHING,
        };
        // 로더가 없으면 버튼 아이콘 자리에 경고 글자가 그려진다.
        egui_extras::install_image_loaders(&harness.ctx);
        harness.frame(Vec::new());
        harness
    }

    fn focused() -> Self {
        let mut harness = Self::new();
        harness.ctx.memory_mut(|m| m.request_focus(field_id()));
        harness.frame(Vec::new());
        harness
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let mut output = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    crate::vspace(ui, FIELD_TOP);
                    let widget = if self.always_shown {
                        SecretInput::always_shown()
                    } else {
                        SecretInput::new(SHOW, HIDE)
                    };
                    self.rect = widget
                        .enabled(self.enabled)
                        .width(300.0)
                        .show(ui, &self.theme, &mut self.field)
                        .rect;
                })
            });
        });
        output.textures_delta.clear();
        output
    }

    fn select(&self, from: usize, to: usize) {
        use egui::text::{CCursor, CCursorRange};
        let mut state = TextEditState::load(&self.ctx, field_id()).expect("the field was drawn");
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(from),
            CCursor::new(to),
        )));
        state.store(&self.ctx, field_id());
    }

    fn selection(&self) -> std::ops::Range<usize> {
        let range = TextEditState::load(&self.ctx, field_id())
            .and_then(|s| s.cursor.char_range())
            .expect("the field has a cursor")
            .as_sorted_char_range();
        range.start.0..range.end.0
    }

    fn button_center(&self) -> Pos2 {
        let half = self.theme.input_height().value() / 2.0;
        pos2(
            self.rect.right() + self.theme.spacing_xs.value() + half,
            self.rect.center().y,
        )
    }

    /// 버튼을 누르고 뗀다. 누른 패스와 뗀 패스의 출력을 돌려준다.
    fn press_button(&mut self) -> [egui::FullOutput; 2] {
        let pos = self.button_center();
        let press = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos)]);
        [
            self.frame(vec![press(true)]),
            self.frame(vec![press(false)]),
        ]
    }

    fn has_focus(&self) -> bool {
        self.ctx.memory(|m| m.has_focus(field_id()))
    }
}

fn texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

fn copied(output: &egui::FullOutput) -> Vec<String> {
    output
        .platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::CopyText(t) | egui::OutputCommand::TextSelectionSettled(t) => {
                Some(t.clone())
            }
            _ => None,
        })
        .collect()
}

fn purpose(output: &egui::FullOutput) -> Option<egui::IMEPurpose> {
    output.platform_output.ime.map(|ime| ime.purpose)
}

fn dots(count: usize) -> String {
    "•".repeat(count)
}

#[test]
fn a_new_field_hides_every_character_behind_one_dot() {
    let mut h = Harness::new();
    h.field.fill("한글ab");
    assert_eq!(texts(&h.frame(Vec::new())), [dots(4)]);
}

/// 버튼은 글자 칸 상자 밖에, `space-xs`만큼 떨어져 서고 줄 폭 안에 든다.
#[test]
fn the_button_sits_after_the_field_inside_the_row_width() {
    let h = Harness::new();
    let side = h.theme.input_height().value();
    assert_eq!(h.rect.height(), side);
    assert_eq!(h.rect.width(), 300.0 - side - h.theme.spacing_xs.value());
}

#[test]
fn the_button_shows_and_hides_without_moving_text_caret_or_focus() {
    let mut h = Harness::focused();
    h.select(2, 5);
    for shown in [true, false] {
        for pass in h.press_button() {
            assert!(
                pass.platform_output.ime.is_some(),
                "the input method stays on through the press"
            );
        }
        assert_eq!(h.field.is_shown(), shown);
        assert!(h.has_focus());
        assert_eq!(h.selection(), 2..5);
        assert_eq!(h.field.as_str(), TEXT);
        let want = if shown {
            TEXT.to_owned()
        } else {
            dots(TEXT.len())
        };
        assert!(texts(&h.frame(Vec::new())).contains(&want));
    }
}

#[test]
fn the_button_does_not_focus_a_field_that_had_no_focus() {
    let mut h = Harness::new();
    h.press_button();
    assert!(h.field.is_shown());
    assert!(!h.has_focus());
}

/// 버튼을 누를 때만 포커스를 지킨다. 다른 곳을 누르면 보통 입력칸처럼 놓는다.
#[test]
fn a_press_elsewhere_still_takes_the_focus_away() {
    let mut h = Harness::focused();
    h.press_button();
    let pos = pos2(20.0, 180.0);
    h.frame(vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        },
    ]);
    assert!(!h.has_focus());
}

#[test]
fn a_disabled_field_disables_its_button() {
    let mut h = Harness::new();
    h.enabled = false;
    h.press_button();
    assert!(!h.field.is_shown());
}

/// 가린 동안 복사와 잘라내기는 아무 일도 하지 않는다. 고른 글자도 남고, 고른 글자를 알리지도 않는다.
#[test]
fn copy_and_cut_do_nothing_while_hidden() {
    for event in [Event::Copy, Event::Cut] {
        let mut h = Harness::focused();
        h.select(0, 7);
        let output = h.frame(vec![event.clone()]);
        assert_eq!(copied(&output), Vec::<String>::new(), "{event:?}");
        assert_eq!(h.field.as_str(), TEXT, "{event:?}");
        assert_eq!(h.selection(), 0..7, "{event:?}");
    }
}

#[test]
fn copy_and_cut_work_while_shown() {
    let mut h = Harness::focused();
    h.field.set_shown(true);
    h.select(0, 7);
    assert!(copied(&h.frame(vec![Event::Copy])).contains(&"correct".to_owned()));
    assert!(copied(&h.frame(vec![Event::Cut])).contains(&"correct".to_owned()));
    assert_eq!(h.field.as_str(), " horse");
}

#[test]
fn the_input_method_is_told_of_a_password_hidden_and_shown() {
    let mut h = Harness::focused();
    for shown in [false, true] {
        h.field.set_shown(shown);
        assert_eq!(
            purpose(&h.frame(Vec::new())),
            Some(egui::IMEPurpose::Password),
            "shown: {shown}"
        );
    }
    h.always_shown = true;
    assert_eq!(
        purpose(&h.frame(Vec::new())),
        Some(egui::IMEPurpose::Password)
    );
}

/// 한글 조합은 가린 동안에도 들어간다. 조합 중인 글자도 점으로 보인다.
#[test]
fn a_hidden_field_takes_a_hangul_composition() {
    let mut h = Harness::focused();
    h.field.fill("");
    let preedit = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            active_range_chars: None,
        })
    };
    for step in ["ㅎ", "하", "한"] {
        let output = h.frame(vec![preedit(step)]);
        assert_eq!(texts(&output), [dots(1)], "{step}");
        assert_eq!(purpose(&output), Some(egui::IMEPurpose::Password));
    }
    h.frame(vec![preedit(""), Event::Ime(ImeEvent::Commit("한".into()))]);
    assert_eq!(h.field.as_str(), "한");
}

#[test]
fn an_always_shown_field_has_no_button_and_draws_its_text() {
    let mut h = Harness::new();
    h.always_shown = true;
    assert_eq!(texts(&h.frame(Vec::new())), [TEXT]);
    assert_eq!(h.rect.width(), 300.0);
}

/// 칸을 버리면 되돌리기 기록이 비고 egui에 이 칸의 상태가 남지 않는다.
#[test]
fn dropping_the_field_clears_the_undo_history() {
    let mut h = Harness::focused();
    for _ in 0..3 {
        h.frame(vec![Event::Text("x".into())]);
        h.time += 2.0;
        h.frame(Vec::new());
    }
    let state = TextEditState::load(&h.ctx, field_id()).expect("the field was drawn");
    let now = (
        state.cursor.char_range().expect("cursor"),
        h.field.as_str().to_owned(),
    );
    assert!(state.undoer().has_undo(&now), "typing left undo points");

    drop(std::mem::replace(
        &mut h.field,
        SecretField::new(field_id()),
    ));
    assert!(!state.undoer().has_undo(&now));
    assert!(TextEditState::load(&h.ctx, field_id()).is_none());

    // 같은 id로 다시 연 칸에서 되돌리기를 눌러도 앞 글자가 나오지 않는다.
    h.ctx.memory_mut(|m| m.request_focus(field_id()));
    h.frame(Vec::new());
    h.frame(vec![Event::Key {
        key: Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    assert_eq!(h.field.as_str(), "");
}

#[test]
fn wiping_empties_the_text_and_hides_it_again() {
    let mut h = Harness::focused();
    h.field.set_shown(true);
    h.field.wipe();
    assert_eq!(h.field.as_str(), "");
    assert!(!h.field.is_shown());
}

#[test]
fn debug_shows_no_text() {
    let mut field = SecretField::new(field_id());
    field.fill(TEXT);
    let printed = format!("{field:?}");
    assert!(printed.contains("shown: false"), "{printed}");
    assert!(!printed.contains(TEXT), "{printed}");
}
