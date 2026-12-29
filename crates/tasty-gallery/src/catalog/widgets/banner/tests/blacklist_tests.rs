//! 마우스 캡처 제외 목록 견본의 설명 자리: 일치 규칙은 목록 머리글 아래의 안내 줄이고, 토글의 설명은 라벨 뒤
//! 도움말에만 있다. 채운 상태와 빈 상태를 모두 본다.

use super::*;
use crate::i18n::t;

type Texts = Vec<(String, egui::Rect)>;

fn collect(shape: &egui::Shape, out: &mut Texts) {
    match shape {
        egui::Shape::Text(text) => out.push((
            text.galley.text().to_owned(),
            text.galley.rect.translate(text.pos.to_vec2()),
        )),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

struct Editor {
    ctx: egui::Context,
    theme: Theme,
    empty: bool,
    now: f64,
}

impl Editor {
    fn new(empty: bool) -> Self {
        let ctx = tasty_egui_theme::new_context();
        crate::fonts::install(&ctx);
        Self {
            ctx,
            theme: tasty_themes::mocha_fallback(),
            empty,
            now: 0.0,
        }
    }

    /// 포인터를 `at`에 둔 프레임을 `after`초 뒤에 그리고 그려진 글자를 돌려준다.
    fn frame(&mut self, at: Option<egui::Pos2>, after: f64) -> Texts {
        self.now += after;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 900.0),
            )),
            time: Some(self.now),
            events: vec![at.map_or(egui::Event::PointerGone, egui::Event::PointerMoved)],
            ..Default::default()
        };
        let (theme, empty) = (&self.theme, self.empty);
        let mut output = self.ctx.run_pass(raw, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .show(root_ui, |ui| blacklist_editor(ui, theme, empty));
            });
        });
        output.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut texts);
        }
        texts
    }

    fn rest(&mut self) -> Texts {
        self.frame(None, 0.02);
        self.frame(None, 0.02)
    }
}

/// `text`를 그린 하나뿐인 자리.
fn only(texts: &Texts, text: &str) -> egui::Rect {
    let found: Vec<_> = texts.iter().filter(|(t, _)| t == text).collect();
    assert_eq!(found.len(), 1, "{text:?} in {texts:?}");
    found[0].1
}

#[test]
fn the_match_rule_is_between_the_heading_and_the_list() {
    for empty in [false, true] {
        let texts = Editor::new(empty).rest();
        let first_row = if empty {
            t("settings.terminal.mouse_capture_blacklist_empty")
        } else {
            "htop"
        };
        // 규칙 글이 하나뿐이고 목록보다 위이므로 Add 입력 아래에는 없다.
        let order = [
            BLACKLIST_HEADING,
            BLACKLIST_RULE,
            first_row,
            t("settings.terminal.mouse_capture_blacklist_add_placeholder"),
        ]
        .map(|text| only(&texts, text));
        for pair in order.windows(2) {
            assert!(
                pair[0].bottom() <= pair[1].top(),
                "empty={empty}: {order:?}"
            );
        }
    }
}

#[test]
fn the_toggle_description_is_only_in_the_help_after_its_label() {
    let note = t("settings.terminal.mouse_capture_hint_note").replace("**", "");
    for empty in [false, true] {
        let mut editor = Editor::new(empty);
        let rest = editor.rest();
        assert!(
            !rest.iter().any(|(text, _)| text.contains(&note)),
            "empty={empty}: the description shows at rest"
        );
        let label = only(&rest, CAPTURE_HINT_LABEL);
        let glyph = editor.theme.icon_glyph_size_sm.value();
        let gap = editor.theme.help_hint_gap().value();
        let at = egui::pos2(label.right() + gap + glyph / 2.0, label.center().y);
        let delay = editor.theme.tooltip_delay().to_secs_f64();
        editor.frame(Some(at), 0.02);
        editor.frame(Some(at), delay + 0.1);
        // 새 말풍선은 첫 프레임에 크기만 잰다.
        let shown = editor.frame(Some(at), 0.02);
        assert!(
            shown.iter().any(|(text, _)| text.contains(&note)),
            "empty={empty}: no help bubble in {shown:?}"
        );
    }
}
