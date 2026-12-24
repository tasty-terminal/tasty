//! 창을 연 채 UI 배율과 안내문이 바뀔 때 아래 푸터의 높이를 본다.

use super::super::*;
use super::ItemKey;
use crate::i18n::t_count;

const SCREEN: egui::Vec2 = egui::vec2(700.0, 400.0);
const LARGE: f32 = 1.3;

fn theme(zoom: f32) -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom)
}

struct Footer {
    ctx: egui::Context,
    settings: Settings,
    st: SettingsUiState,
}

impl Footer {
    fn new() -> Self {
        crate::i18n::init("en");
        Self {
            ctx: tasty_egui_theme::new_context(),
            settings: Settings::default(),
            st: SettingsUiState::new(),
        }
    }

    /// 한 패스를 그려 푸터가 차지한 자리와 그린 글자들의 자리를 돌려준다.
    fn pass(&mut self, zoom: f32, width: f32) -> (egui::Rect, Vec<(String, egui::Rect)>) {
        let th = theme(zoom);
        let mut rect = egui::Rect::NOTHING;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, SCREEN.y),
            )),
            ..Default::default()
        };
        let mut out = self.ctx.run_pass(input, |ctx| {
            ctx.root_ui(|ui| {
                let mut result = None;
                rect = draw_footer_panel(ui, &th, &mut self.settings, &mut self.st, &mut result);
            });
        });
        out.textures_delta.clear();
        let texts = out
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    egui::Rect::from_min_size(text.pos, text.galley.size()),
                )),
                _ => None,
            })
            .collect();
        (rect, texts)
    }
}

fn button_row_height(zoom: f32) -> f32 {
    let th = theme(zoom);
    tasty_ui_widgets::ControlSize::Md.height(&th) + th.spacing_md.value() * 2.0
}

/// 배율이 줄면 그 패스에 푸터도 줄고 창 바닥에 붙어 있다.
#[test]
fn the_footer_shrinks_in_the_pass_the_scale_drops() {
    let mut footer = Footer::new();
    for _ in 0..3 {
        footer.pass(LARGE, SCREEN.x);
    }
    let (large, _) = footer.pass(LARGE, SCREEN.x);
    assert_eq!(large.height(), button_row_height(LARGE));
    assert!(button_row_height(1.0) < large.height());
    let (first, _) = footer.pass(1.0, SCREEN.x);
    assert_eq!(first.height(), button_row_height(1.0));
    assert_eq!(first.bottom(), SCREEN.y);
}

/// 좁은 창에서 줄을 바꾼 저장 안내는 푸터 안에 다 들고, 넓어지면 푸터가 버튼 줄 높이로 돌아온다.
#[test]
fn a_wrapped_notice_fits_and_the_footer_returns_to_one_row() {
    let mut footer = Footer::new();
    footer.st.relation.notice = true;
    footer.st.relation.notice_outside = true;
    footer.st.relation.notice_items = vec![ItemKey {
        plugin_id: "p".into(),
        page_id: "g".into(),
        item_id: "i".into(),
    }];
    footer.pass(1.0, 330.0);
    let (narrow, texts) = footer.pass(1.0, 330.0);
    assert!(narrow.height() > button_row_height(1.0), "{narrow:?}");
    let inside = narrow.shrink2(egui::vec2(0.0, theme(1.0).spacing_md.value() - 0.5));
    let notice = t_count("settings.relation.save_blocked", 1, &["1"]);
    for wanted in [t("button.save"), t("button.cancel"), &notice] {
        let (_, text) = texts
            .iter()
            .find(|(text, _)| text.starts_with(wanted))
            .unwrap_or_else(|| panic!("{wanted} is not drawn: {texts:?}"));
        let y = inside.y_range();
        assert!(
            y.contains(text.top()) && y.contains(text.bottom()),
            "{text:?} {y:?}"
        );
    }
    let (wide, _) = footer.pass(1.0, 1200.0);
    assert_eq!(wide.height(), button_row_height(1.0));
}
