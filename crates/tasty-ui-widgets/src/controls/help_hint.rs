//! 라벨 옆 글리프와 호버 도움말. 클릭 동작 없이 Tooltip을 조합한다. 설정 행이나 폼 칸 하나의 고정 설명을 담는다.
//! 물음표는 painter로 직접 그리며 tasty-icons의 HELP_CIRCLE SVG와는 별도 구현이다.

use tasty_type_appearance::theme::Theme;

use crate::controls::tooltip::{Tooltip, TooltipPlacement, tooltip_hover_delay_elapsed};

/// 글리프의 종류.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HelpHintTone {
    /// 물음표. 평소 muted 이고 가리키면 밝아진다.
    #[default]
    Default,
    /// 켜면 위험이 따르는 설정의 경고 삼각형. 모든 상태에서 한 색이다. 오류에는 쓰지 않는다.
    Warning,
}

impl HelpHintTone {
    /// 글리프 색. `active`는 가리키고 있거나 강제로 연 상태다.
    fn ink(self, theme: &Theme, active: bool) -> egui::Color32 {
        match self {
            Self::Default if active => theme.help_hint_color_hover(),
            Self::Default => theme.help_hint_color(),
            Self::Warning => theme.help_hint_warning_color(),
        }
        .to_egui()
    }
}

/// 라벨 뒤 도움말의 글과 종류. 라벨 칸을 그리는 함수들이 받는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowHint<'a> {
    pub text: &'a str,
    pub tone: HelpHintTone,
}

impl<'a> From<&'a str> for RowHint<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            tone: HelpHintTone::Default,
        }
    }
}

/// HelpHint 빌더.
pub struct HelpHint<'a> {
    text: &'a str,
    paragraph: Option<&'a str>,
    tone: HelpHintTone,
    placement: TooltipPlacement,
    /// 강제 표시(specimen 의 open prop) — hover 없이 버블을 띄운다.
    open: bool,
    /// 버블 `Area` id 출처 — 한 페이지에 여러 개(placement 4종)를 동시에 그릴 때 고유화.
    id: Option<egui::Id>,
}

impl<'a> HelpHint<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            paragraph: None,
            tone: HelpHintTone::default(),
            placement: TooltipPlacement::default(),
            open: false,
            id: None,
        }
    }

    /// 본문 아래 둘째 문단.
    pub fn paragraph(mut self, text: &'a str) -> Self {
        self.paragraph = Some(text);
        self
    }

    /// 글리프의 종류.
    pub fn tone(mut self, tone: HelpHintTone) -> Self {
        self.tone = tone;
        self
    }

    /// 버블 배치(앵커 기준).
    pub fn placement(mut self, placement: TooltipPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 강제 표시(specimen). hover 여부와 무관하게 버블을 그린다.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// 버블 `Area` id 출처를 명시(specimen 에서 여러 버블 동시 표시 시 충돌 방지).
    pub fn id_source(mut self, source: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.id = Some(egui::Id::unique(source));
        self
    }

    /// 글리프를 그리고 hover(또는 강제 open) 시 Tooltip 을 조합해 표시한다.
    pub fn show(self, ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
        let size = theme.icon_glyph_size_sm.value();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        let hovered = resp.hovered();

        if ui.is_rect_visible(rect) {
            let color = self.tone.ink(theme, hovered || self.open);
            match self.tone {
                HelpHintTone::Default => paint_help_glyph(ui.painter(), rect, color),
                HelpHintTone::Warning => tasty_icons::ALERT_TRIANGLE
                    .image(size, color)
                    .paint_at(ui, rect),
            }
        }

        let resp = resp.on_hover_cursor(egui::CursorIcon::Help);

        // 강제 open이라도 글리프가 잘려 안 보이면 띄우지 않는다. 버블 Area는 화면 안으로 당겨져
        // 스크롤로 사라진 앵커의 버블들이 창 가장자리에 모여 겹친다.
        let forced = self.open && ui.is_rect_visible(rect);
        let show = forced || tooltip_hover_delay_elapsed(ui.ctx(), theme, resp.id, hovered);
        if show {
            let tip_id = self.id.unwrap_or_else(|| resp.id.with("tooltip"));
            Tooltip::new(self.text)
                .copy()
                .paragraph(self.paragraph)
                .placement(self.placement)
                .id_source(tip_id)
                .show(ui, theme, rect);
        }
        resp
    }
}

/// design 글리프 path 를 painter 로 그린다 — 바깥 원 + 물음표 훅/꼬리(arc+cubic) + 점.
/// `rect` 는 정사각 앵커(변 = size). viewBox 24 를 `rect` 로 스케일한다.
fn paint_help_glyph(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let size = rect.width();
    let scale = size / 24.0;
    let map = |x: f32, y: f32| rect.min + egui::vec2(x * scale, y * scale);
    let stroke_w = 2.0 * scale;
    let stroke = egui::Stroke::new(stroke_w, color);

    // 바깥 원 — `circle cx=12 cy=12 r=10`.
    painter.circle_stroke(map(12.0, 12.0), 10.0 * scale, stroke);

    // 물음표 훅(arc `M9.09 9 a3 3 0 0 1 5.83 1`) → 꼬리(cubic `c0 2 -3 3 -3 3`).
    // SVG 호의 끝점 표현을 중심 좌표로 변환한 값이다.
    let mut pts: Vec<egui::Pos2> = Vec::new();
    let (cx, cy, r) = (11.92_f32, 9.996_f32, 3.0_f32);
    let start = 199.4_f32.to_radians();
    let sweep = 160.7_f32.to_radians();
    const ARC_SEG: usize = 14;
    for i in 0..=ARC_SEG {
        let a = start + sweep * (i as f32 / ARC_SEG as f32);
        pts.push(map(cx + r * a.cos(), cy + r * a.sin()));
    }
    // cubic bezier: 훅 끝 (14.92,10) → 꼬리 (11.92,13).
    let (p0, c1, c2, p3) = (
        (14.92_f32, 10.0_f32),
        (14.92_f32, 12.0_f32),
        (11.92_f32, 13.0_f32),
        (11.92_f32, 13.0_f32),
    );
    const CUB_SEG: usize = 10;
    for i in 1..=CUB_SEG {
        let t = i as f32 / CUB_SEG as f32;
        let u = 1.0 - t;
        let x =
            u * u * u * p0.0 + 3.0 * u * u * t * c1.0 + 3.0 * u * t * t * c2.0 + t * t * t * p3.0;
        let y =
            u * u * u * p0.1 + 3.0 * u * u * t * c1.1 + 3.0 * u * t * t * c2.1 + t * t * t * p3.1;
        pts.push(map(x, y));
    }
    // round cap 근사(spinner 전례) — 양 끝에 반경 stroke/2 원.
    let cap = stroke_w * 0.5;
    if let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
        painter.circle_filled(f, cap, color);
        painter.circle_filled(l, cap, color);
    }
    painter.add(egui::Shape::line(pts, stroke));

    // 점 — `M12 17 h.01` (round-cap 0-length line = 지름 stroke 의 점).
    painter.circle_filled(map(12.0, 17.0), stroke_w * 0.5, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0)
    }

    /// 강제 open 버블이 그려졌는지(Tooltip 순위 레이어가 생겼는지) 한 프레임으로 확인한다.
    fn forced_bubble_shown(clip: Option<egui::Rect>) -> bool {
        let theme = theme();
        let ctx = tasty_egui_theme::new_context();
        let id = egui::Id::unique("forced-hint");
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    if let Some(clip) = clip {
                        ui.set_clip_rect(clip);
                    }
                    HelpHint::new("tip")
                        .open(true)
                        .id_source(id)
                        .show(ui, &theme);
                })
            });
        })
        .textures_delta
        .clear();
        ctx.memory(|m| {
            m.layer_ids()
                .any(|layer| layer.order == egui::Order::Tooltip)
        })
    }

    #[test]
    fn a_forced_bubble_shows_while_its_glyph_is_visible() {
        assert!(forced_bubble_shown(None));
    }

    /// 스크롤로 글리프가 클립 밖에 있으면 화면 가장자리로 당겨진 버블을 그리지 않는다.
    #[test]
    fn a_forced_bubble_hides_while_its_glyph_is_clipped() {
        let away = egui::Rect::from_min_size(egui::pos2(0.0, 5000.0), egui::vec2(10.0, 10.0));
        assert!(!forced_bubble_shown(Some(away)));
    }

    /// 열린 말풍선의 크기와 그린 글자·사각형 도형.
    fn open_bubble(text: &str, second: Option<&str>) -> (egui::Vec2, Vec<egui::Shape>) {
        let (rect, shapes) = open_bubble_in(&tasty_egui_theme::new_context(), 0.0, text, second);
        (rect.size(), shapes)
    }

    /// `ctx`에서 `start`초부터 두 프레임을 그려 연 말풍선의 사각형과 그린 도형.
    fn open_bubble_in(
        ctx: &egui::Context,
        start: f64,
        text: &str,
        second: Option<&str>,
    ) -> (egui::Rect, Vec<egui::Shape>) {
        let theme = theme();
        // HelpHint가 만든 id를 Tooltip이 한 번 더 감싼다.
        let id = egui::Id::unique(egui::Id::unique("open-hint"));
        let mut shapes = Vec::new();
        // 새 Area의 첫 프레임은 크기만 잰다. 둘째 프레임은 나타나는 애니메이션이 끝난 시각이라 색이 온전하다.
        for time in [start, start + 1.0] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut hint = HelpHint::new(text).open(true).id_source("open-hint");
                        if let Some(second) = second {
                            hint = hint.paragraph(second);
                        }
                        hint.show(ui, &theme);
                    })
                });
            });
            output.textures_delta.clear();
            shapes = output.shapes.into_iter().map(|s| s.shape).collect();
        }
        let rect = crate::shown_tooltip_rect(ctx, id).expect("the bubble is shown");
        (rect, shapes)
    }

    /// 말풍선의 code run 채움 사각형. 모서리 반지름으로 같은 색의 다른 바탕과 가른다.
    fn code_fills(shapes: &[egui::Shape]) -> Vec<egui::Rect> {
        let theme = theme();
        let fill = theme.ui_code_bg_on_raised().to_egui();
        let radius = egui::CornerRadius::from(theme.ui_code_radius().value());
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r) if r.fill == fill && r.corner_radius == radius => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    /// code run 채움은 줄 머리에서 왼쪽으로, 줄 끝에서 오른쪽으로 글자 밖에 나간다. 그 폭까지 최대 폭 안에 든다.
    #[test]
    fn code_runs_at_either_end_of_a_line_stay_inside_the_max_width() {
        let max = theme().tooltip_max_width().value();
        let pad = theme().ui_code_padding_x().value();
        let ctx = tasty_egui_theme::new_context();
        let mut start = 0.0;
        let mut widest = 0.0_f32;
        // 줄 폭에 겨우 드는 길이부터 한 줄보다 길어 조각 안에서 잘리는 길이까지 본다.
        for len in [8, 28, 30, 31, 32, 33, 34, 36, 90] {
            let run = format!("`--{}`", "a".repeat(len));
            let head = format!("이 값은 명령줄에서 {run} 로 바꿉니다.");
            let tail = format!("이 값을 바꾸는 명령줄 옵션은 다음과 같습니다: {run}");
            let bodies = [
                (head.as_str(), None),
                (tail.as_str(), None),
                ("짧은 첫 문단", Some(head.as_str())),
                (head.as_str(), Some(tail.as_str())),
            ];
            for (text, second) in bodies {
                let (bubble, shapes) = open_bubble_in(&ctx, start, text, second);
                start += 2.0;
                assert!(bubble.width() <= max + 0.5, "{text:?}: {bubble:?}");
                widest = widest.max(bubble.width());
                let fills = code_fills(&shapes);
                assert!(!fills.is_empty(), "{text:?}: no code fill");
                for fill in fills {
                    assert!(bubble.contains_rect(fill), "{fill:?} leaves {bubble:?}");
                }
                for body in std::iter::once(text).chain(second) {
                    let wanted = body.replace('`', "");
                    assert!(
                        shapes.iter().any(|shape| matches!(
                            shape,
                            egui::Shape::Text(t) if !t.galley.elided
                                && t.galley.text().replace('\u{A0}', " ") == wanted
                        )),
                        "{body:?} is not drawn whole"
                    );
                }
            }
        }
        // 채움 자리를 빼지 않으면 최대 폭을 넘었을 본문이 섞여 있다.
        assert!(widest + pad * 2.0 > max + 0.5, "{widest}");
    }

    /// 긴 글은 최대 폭 안에서 줄을 바꾸고 말풍선 높이가 늘어 전체가 보인다.
    #[test]
    fn a_long_text_wraps_inside_the_max_width_and_is_not_cut() {
        let long = "탐색기에서 연 폴더의 파일 정보를 주기적으로 다시 읽습니다. 원격 폴더나 파일이 많은 폴더에서는 \
                    읽는 동안 디스크와 네트워크를 계속 쓰므로 필요한 때에만 켜세요. 끄면 폴더를 열 때만 읽습니다.";
        let (short, _) = open_bubble("짧은 글", None);
        let (size, shapes) = open_bubble(long, None);
        assert!(
            size.x <= theme().tooltip_max_width().value() + 0.5,
            "{size:?}"
        );
        assert!(size.y > short.y * 2.0, "{size:?} vs {short:?}");
        assert!(shapes.iter().any(|shape| matches!(
            shape,
            egui::Shape::Text(text) if text.galley.text() == long && !text.galley.elided
        )));
    }

    /// 백틱 구간은 백틱 없이 raised 바탕용 채움 위에 그린다.
    #[test]
    fn a_code_run_uses_the_fill_for_a_raised_ground() {
        let (_, shapes) = open_bubble("Use `alt` here", None);
        let fill = theme().ui_code_bg_on_raised().to_egui();
        fn fills(shape: &egui::Shape, out: &mut Vec<egui::Color32>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| fills(s, out)),
                egui::Shape::Rect(rect) => out.push(rect.fill),
                _ => {}
            }
        }
        let mut found = Vec::new();
        shapes.iter().for_each(|shape| fills(shape, &mut found));
        assert!(found.contains(&fill), "{found:?}");
        assert!(shapes.iter().any(|shape| matches!(
            shape,
            egui::Shape::Text(text) if text.galley.text() == "Use alt here"
        )));
    }

    #[test]
    fn a_second_paragraph_sits_a_gap_below_the_first() {
        let (one, _) = open_bubble("First", None);
        let (two, shapes) = open_bubble("First", Some("Second"));
        let top = |want: &str| {
            shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(t) if t.galley.text() == want => {
                        Some((t.pos.y, t.galley.size().y))
                    }
                    _ => None,
                })
                .expect("paragraph drawn")
        };
        let ((first, line), (second, _)) = (top("First"), top("Second"));
        let gap = theme().spacing_xs.value();
        assert!((second - first - line - gap).abs() < 1.0);
        assert!((two.y - one.y - line - gap).abs() < 1.0);
    }

    /// 쉬는 글리프를 그린 도형과 그 자리.
    fn glyph_shapes(ctx: &egui::Context, tone: HelpHintTone) -> (egui::Rect, Vec<egui::Shape>) {
        let theme = theme();
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    rect = HelpHint::new("tip").tone(tone).show(ui, &theme).rect;
                })
            });
        });
        output.textures_delta.clear();
        (rect, output.shapes.into_iter().map(|s| s.shape).collect())
    }

    /// 경고 tone은 삼각형 그림을 경고 색으로 그리고, 기본 tone은 그림 없이 원과 획으로 물음표를 그린다.
    #[test]
    fn the_warning_tone_paints_the_triangle_and_the_default_a_question_mark() {
        let theme = theme();
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        tasty_icons::install_texture_loader(&ctx);
        let images = |shapes: &[egui::Shape]| -> Vec<(egui::TextureId, egui::Rect, egui::Color32)> {
            shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(r) if r.fill_texture_id() != egui::TextureId::default() => {
                        Some((r.fill_texture_id(), r.rect, r.fill))
                    }
                    _ => None,
                })
                .collect()
        };
        let strokes = |shapes: &[egui::Shape]| {
            shapes
                .iter()
                .filter(|shape| matches!(shape, egui::Shape::Circle(_) | egui::Shape::Path(_)))
                .count()
        };

        let (rect, warning) = glyph_shapes(&ctx, HelpHintTone::Warning);
        let ink = theme.help_hint_warning_color().to_egui();
        let triangle = tasty_icons::ALERT_TRIANGLE
            .image(rect.width(), ink)
            .load_for_size(&ctx, rect.size());
        let Ok(egui::load::TexturePoll::Ready { texture }) = triangle else {
            panic!("the triangle did not load");
        };
        assert_eq!(images(&warning), vec![(texture.id, rect, ink)]);
        assert_eq!(strokes(&warning), 0, "{warning:?}");

        let (_, question) = glyph_shapes(&ctx, HelpHintTone::Default);
        assert!(images(&question).is_empty(), "{question:?}");
        assert!(strokes(&question) > 0, "{question:?}");
    }

    #[test]
    fn the_warning_tone_keeps_one_ink_in_every_state() {
        let theme = theme();
        let warning = theme.help_hint_warning_color().to_egui();
        for active in [false, true] {
            assert_eq!(HelpHintTone::Warning.ink(&theme, active), warning);
        }
        assert_ne!(
            HelpHintTone::Default.ink(&theme, false),
            HelpHintTone::Default.ink(&theme, true)
        );
    }
}
