//! 꺼진 Input은 입력을 받지 않지만 hover에는 응답한다. 비대화형 TextEdit로 그리기 때문이다.
//! egui의 비활성 Ui 안에 그리면 응답이 hover를 내지 않아 전체 값 Tooltip이 없어진다.
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use tasty_ui_widgets::Input;

const LONG: &str = "a-very-long-value-that-does-not-fit-the-box-0123456789";

struct Frame {
    rect: Rect,
    hovered: bool,
    /// 값과 같은 글자를 그린 도형 수. 칸이 하나, 전체 값 Tooltip이 뜨면 둘이다.
    value_texts: usize,
}

struct Harness {
    ctx: egui::Context,
    buf: String,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        Self {
            ctx: tasty_egui_theme::new_context(),
            buf: LONG.to_owned(),
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> Frame {
        self.time += 1.0 / 60.0;
        let theme = tasty_themes::mocha_fallback();
        let mut rect = Rect::NOTHING;
        let mut hovered = false;
        let buf = &mut self.buf;
        let mut out = self.ctx.run_pass(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                focused: true,
                time: Some(self.time),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        // Tooltip이 포인터를 덮지 않도록 칸 위를 비운다.
                        ui.add_space(60.0);
                        let response = Input::new()
                            .enabled(false)
                            .full_value_tooltip(true)
                            .width(120.0)
                            .show(ui, &theme, buf);
                        hovered = response.hovered();
                        rect = response.rect;
                    })
                });
            },
        );
        out.textures_delta.clear();
        let value_texts = out
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == LONG))
            .count();
        Frame {
            rect,
            hovered,
            value_texts,
        }
    }
}

fn press(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn a_disabled_input_still_shows_the_full_value_on_hover() {
    let mut h = Harness::new();
    h.frame(vec![Event::PointerGone]);
    let rest = h.frame(vec![Event::PointerGone]);
    assert!(!rest.hovered);
    assert_eq!(rest.value_texts, 1, "쉬는 칸은 값을 한 번만 그린다");

    let at = rest.rect.center();
    h.frame(vec![Event::PointerMoved(at)]);
    assert!(h.frame(vec![]).hovered, "꺼진 칸이 hover에 응답하지 않는다");
    h.time += 5.0;
    h.frame(vec![]);
    h.frame(vec![]);
    assert_eq!(
        h.frame(vec![]).value_texts,
        2,
        "꺼진 칸의 전체 값 Tooltip이 뜨지 않는다"
    );
}

#[test]
fn a_disabled_input_takes_no_focus_keys_or_paste() {
    let mut h = Harness::new();
    h.frame(vec![Event::PointerGone]);
    let at = h.frame(vec![Event::PointerGone]).rect.center();
    h.frame(vec![Event::PointerMoved(at)]);
    h.frame(vec![press(at, true)]);
    h.frame(vec![press(at, false)]);
    h.frame(vec![]);
    assert!(
        h.ctx.memory(|m| m.focused().is_none()),
        "꺼진 칸이 클릭으로 포커스를 받았다"
    );
    h.frame(vec![Event::Text("a".into())]);
    h.frame(vec![Event::Paste("zz".into())]);
    h.frame(vec![]);
    assert_eq!(h.buf, LONG, "꺼진 칸의 값이 바뀌었다");
}

/// 꺼진 칸은 접근성 트리에 꺼진 것으로, 켜진 칸은 켜진 것으로 나온다.
#[test]
fn a_disabled_input_is_reported_as_disabled_to_accesskit() {
    for enabled in [false, true] {
        let theme = tasty_themes::mocha_fallback();
        let ctx = tasty_egui_theme::new_context();
        ctx.enable_accesskit();
        let mut buf = LONG.to_owned();
        let mut id = egui::Id::NULL;
        let mut out = ctx.run_pass(RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    id = Input::new().enabled(enabled).show(ui, &theme, &mut buf).id;
                })
            });
        });
        out.textures_delta.clear();
        let update = out
            .platform_output
            .accesskit_update
            .expect("accesskit is on");
        let (_, node) = update
            .nodes
            .iter()
            .find(|(node, _)| *node == id.accesskit_id())
            .expect("the input has a node");
        assert_eq!(node.is_disabled(), !enabled, "enabled: {enabled}");
    }
}
