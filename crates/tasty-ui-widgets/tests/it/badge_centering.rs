//! 공용 Badge와 알림 배지의 숫자가 배지 가운데에 놓이고 모든 숫자가 같은 기준선을 쓰는지 본다.
//! tessellator가 픽셀에 맞춘 뒤의 좌표에 글꼴 윤곽의 잉크 범위를 얹어 잰다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::{LogicalPx, PhysicalPx};
use tasty_ui_widgets::{
    BadgeVariant, NotificationSummary, TooltipPlacement, badge, notification_summary_across,
};

const PIXELS_PER_POINT: [f32; 3] = [1.0, 1.5, 2.0];
const UI_ZOOM: [f32; 3] = [0.85, 1.0, 1.2];
/// 배지 시작 좌표(물리 픽셀). 정수와 반 픽셀을 포함해 픽셀에 맞추는 방향이 바뀌는 자리들이다. 레이아웃은 논리 좌표를
/// 1/32 포인트에 맞추므로 모든 밀도에서 그 격자에 떨어지는 값만 쓴다.
const STARTS_PX: [f32; 5] = [30.0, 30.75, 31.5, 31.875, 32.25];
const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
/// 허용하는 중심 차이(물리 픽셀). 글자는 정수 픽셀에만 놓여 반 픽셀까지 남는다. 위젯은 글꼴을 8배로 키워 잉크를
/// 재므로 그 글리프 사각형의 반 픽셀이 여기서는 1/16 픽셀이다.
const TOLERANCE_PX: f32 = 0.5 + 1.0 / 16.0;

fn theme(zoom: f32) -> Theme {
    Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom)
}

/// 제품 글꼴을 설치한 컨텍스트와 고정폭 첫 글꼴의 바이트.
fn context(pixels_per_point: f32) -> (egui::Context, Vec<u8>) {
    let fonts = tasty_egui_theme::app_fonts::app_font_definitions("en", None).fonts;
    let mono = &fonts.families[&egui::FontFamily::Monospace][0];
    let face = fonts.font_data[mono].font.as_ref().as_ref().to_vec();
    let ctx = tasty_egui_theme::new_context();
    ctx.set_fonts(fonts);
    ctx.set_pixels_per_point(pixels_per_point);
    (ctx, face)
}

/// `start`에서 시작하는 영역에 `draw`로 그린 도형. 글꼴과 배율은 다음 프레임부터 적용되므로 여러 번 돌린다.
fn painted(
    ctx: &egui::Context,
    start: egui::Pos2,
    draw: impl Fn(&mut egui::Ui),
) -> Vec<egui::Shape> {
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_pass(input, |ctx| {
            let area = egui::Rect::from_min_size(start, egui::vec2(500.0, 200.0));
            let mut ui = egui::Ui::new(
                ctx.clone(),
                egui::Id::unique("badge"),
                egui::UiBuilder::new().max_rect(area),
            );
            draw(&mut ui);
        });
        output.textures_delta.clear();
        shapes = output.shapes.into_iter().map(|s| s.shape).collect();
    }
    shapes
}

/// 논리 좌표를 물리 픽셀로 바꾼다.
fn physical(at: egui::Vec2, scale: f32) -> egui::Vec2 {
    let axis = |v| LogicalPx(v).to_physical(scale).value();
    egui::vec2(axis(at.x), axis(at.y))
}

/// 물리 픽셀을 논리 좌표로 바꾼다.
fn logical(px: f32, scale: f32) -> f32 {
    PhysicalPx(px).to_logical(scale).value()
}

/// 레이아웃 뒤, 픽셀에 맞추기 전의 배지 시작점(물리 픽셀).
fn laid_out_start(ctx: &egui::Context, pill: &egui::Shape) -> egui::Vec2 {
    let egui::Shape::Rect(pill) = pill else {
        panic!("배지 채움이 사각형이 아니다");
    };
    physical(pill.rect.min.to_vec2(), ctx.pixels_per_point())
}

/// tessellator가 픽셀에 맞춘 뒤 도형 하나가 차지하는 범위(물리 픽셀). 채움의 가장자리 번짐은 사방이 같아 중심을
/// 바꾸지 않는다.
fn tessellated(ctx: &egui::Context, shape: &egui::Shape) -> egui::Rect {
    let ppp = ctx.pixels_per_point();
    let mut bounds = egui::Rect::NOTHING;
    for primitive in ctx.tessellate(
        vec![egui::epaint::ClippedShape {
            clip_rect: egui::Rect::EVERYTHING,
            shape: shape.clone(),
            transform_after_tessellation: Default::default(),
        }],
        ppp,
    ) {
        if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
            for vertex in &mesh.vertices {
                bounds.extend_with(physical(vertex.pos.to_vec2(), ppp).to_pos2());
            }
        }
    }
    bounds
}

/// 그린 글자 하나의 위치(물리 픽셀).
struct Ink {
    bounds: egui::Rect,
    baseline: f32,
    /// 같은 기준선에 놓은 `0`의 잉크 가운데 y.
    reference_middle: f32,
}

impl Ink {
    /// 세로 허용치. 숫자마다 잉크의 높낮이가 조금 달라(D2Coding의 `2`는 `0`보다 0.0085em 높다) 기준선을 함께 쓰면
    /// 그 차이가 그대로 남는다.
    fn vertical_tolerance(&self) -> f32 {
        TOLERANCE_PX + (self.bounds.center().y - self.reference_middle).abs()
    }
}

fn ink(ctx: &egui::Context, face: &[u8], text: &egui::epaint::TextShape) -> Ink {
    let ppp = ctx.pixels_per_point();
    let face = ttf_parser::Face::parse(face, 0).expect("고정폭 글꼴");
    let row = &text.galley.rows[0];
    let mesh = tessellated(ctx, &egui::Shape::Text(text.clone()));
    let origin = mesh.min - physical(row.visuals.mesh_bounds.min.to_vec2(), ppp);
    let mut bounds = egui::Rect::NOTHING;
    let baseline = origin.y + physical(row.glyphs[0].pos.to_vec2(), ppp).y;
    let zero = face
        .glyph_index('0')
        .and_then(|id| face.glyph_bounding_box(id))
        .expect("0의 윤곽");
    let mut reference_middle = baseline;
    for glyph in &row.glyphs {
        let id = face.glyph_index(glyph.chr).expect("글꼴에 있는 글자");
        let outline = face.glyph_bounding_box(id).expect("윤곽");
        // epaint는 글리프 크기를 정수로 반올림하므로 실제 배율은 그린 전진 폭으로 되짚는다.
        let advance = f32::from(face.glyph_hor_advance(id).expect("전진 폭"));
        let scale = LogicalPx(glyph.advance_width).to_physical(ppp).value() / advance;
        let at = origin + physical(glyph.pos.to_vec2(), ppp);
        bounds
            .extend_with(at + egui::vec2(outline.x_min.into(), -f32::from(outline.y_max)) * scale);
        bounds
            .extend_with(at + egui::vec2(outline.x_max.into(), -f32::from(outline.y_min)) * scale);
        reference_middle = baseline - f32::from(zero.y_min + zero.y_max) * 0.5 * scale;
    }
    Ink {
        bounds,
        baseline,
        reference_middle,
    }
}

fn texts(shapes: &[egui::Shape]) -> Vec<&egui::epaint::TextShape> {
    shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

fn filled(shapes: &[egui::Shape], fill: egui::Color32) -> &egui::Shape {
    shapes
        .iter()
        .find(|s| matches!(s, egui::Shape::Rect(r) if r.fill == fill))
        .expect("배지 채움")
}

/// 모든 조건에서 `labels`를 하나씩 그려 `check(조건, 라벨, 배지 범위, 잉크)`을 부른다.
fn for_each_badge(
    labels: &[&'static str],
    mut check: impl FnMut(&str, &'static str, egui::Rect, Ink),
) {
    for ppp in PIXELS_PER_POINT {
        let (ctx, face) = context(ppp);
        for zoom in UI_ZOOM {
            let th = theme(zoom);
            for start in STARTS_PX {
                let at = egui::Pos2::ZERO + egui::Vec2::splat(logical(start, ppp));
                let case = format!("ppp {ppp} 배율 {zoom} 시작 {start}");
                for label in labels {
                    let shapes = painted(&ctx, at, |ui| {
                        badge(ui, &th, label, BadgeVariant::Danger);
                    });
                    let fill = filled(&shapes, th.badge_danger_bg().to_egui());
                    let laid_out = laid_out_start(&ctx, fill);
                    assert!(
                        (laid_out - egui::Vec2::splat(start)).length() < 0.001,
                        "{case}: 배지가 {laid_out:?} 에서 시작한다"
                    );
                    let pill = tessellated(&ctx, fill);
                    check(&case, label, pill, ink(&ctx, &face, texts(&shapes)[0]));
                }
            }
        }
    }
}

/// 숫자 잉크의 중심은 가로세로 모두 배지 중심에서 반 물리 픽셀 안에 있다.
#[test]
fn count_ink_sits_within_half_a_pixel_of_the_badge_center() {
    let labels: Vec<&str> = DIGITS.into_iter().chain(["12"]).collect();
    let mut off = Vec::new();
    let mut measured = 0;
    for_each_badge(&labels, |case, label, pill, ink| {
        measured += 1;
        let d = ink.bounds.center() - pill.center();
        if d.x.abs() > TOLERANCE_PX || d.y.abs() > ink.vertical_tolerance() {
            off.push(format!("{case} {label:?}: {:+.2}, {:+.2}", d.x, d.y));
        }
    });
    assert!(
        off.is_empty(),
        "{measured}건 중 {}건이 어긋난다(오른쪽·아래가 양수):\n{}",
        off.len(),
        off.join("\n")
    );
}

/// 개수가 바뀌어도 글자가 위아래로 움직이지 않는다. 숫자와 `99+`, 글자 배지가 같은 기준선을 쓴다.
#[test]
fn every_badge_label_shares_one_baseline() {
    let labels: Vec<&str> = DIGITS
        .into_iter()
        .chain(["12", "99+", "new", "ok"])
        .collect();
    let mut first: Option<(String, f32)> = None;
    for_each_badge(&labels, |case, label, pill, ink| {
        let from_center = ink.baseline - pill.center().y;
        match &first {
            Some((seen, want)) if seen == case => assert!(
                (from_center - want).abs() < 0.01,
                "{case} {label:?}: 기준선 {from_center} 가 0의 {want} 와 다르다"
            ),
            _ => first = Some((case.to_owned(), from_center)),
        }
    });
}

/// 공통 기준선은 숫자 전체에서 본 가장 나은 자리다. 한 물리 픽셀 위나 아래로 옮겨도 0~9의 최대 세로 오차가 줄지 않는다.
#[test]
fn the_shared_baseline_is_the_best_pixel_row_for_all_digits() {
    // 조건마다 0~9의 세로 차이 중 (가장 작은 값, 가장 큰 값).
    let mut spans: Vec<(String, f32, f32)> = Vec::new();
    for_each_badge(&DIGITS, |case, _, pill, ink| {
        let d = ink.bounds.center().y - pill.center().y;
        match spans.last_mut() {
            Some((seen, low, high)) if seen == case => {
                *low = low.min(d);
                *high = high.max(d);
            }
            _ => spans.push((case.to_owned(), d, d)),
        }
    });
    assert_eq!(
        spans.len(),
        PIXELS_PER_POINT.len() * UI_ZOOM.len() * STARTS_PX.len()
    );
    let worst = |low: f32, high: f32, shift: f32| (low + shift).abs().max((high + shift).abs());
    let better: Vec<String> = spans
        .iter()
        .flat_map(|(case, low, high)| {
            [-1.0, 1.0].map(|shift| {
                (
                    case,
                    worst(*low, *high, 0.0),
                    shift,
                    worst(*low, *high, shift),
                )
            })
        })
        .filter(|(_, now, _, moved)| moved < now)
        .map(|(case, now, shift, moved)| format!("{case}: {now:.3}, {shift:+} 이면 {moved:.3}"))
        .collect();
    assert!(
        better.is_empty(),
        "더 나은 기준선이 있다:\n{}",
        better.join("\n")
    );
}

/// 알림 요약을 `at`에서 시작하는 영역에 그린다.
fn summary(ctx: &egui::Context, th: &Theme, at: egui::Pos2, count: usize) -> Vec<egui::Shape> {
    painted(ctx, at, |ui| {
        notification_summary_across(
            ui,
            th,
            &NotificationSummary {
                counts: [count, 0, 0],
                label: "Notifications",
                tooltip: "Notifications",
                level_labels: ["Errors", "Warnings", "Info"],
                latest: None,
                open: false,
                hover: false,
            },
            TooltipPlacement::Bottom,
        );
    })
}

/// 알림 배지의 숫자도 같은 기준으로 세로 가운데에 놓인다.
#[test]
fn notification_counts_sit_within_half_a_pixel_of_the_badge_middle() {
    let mut off = Vec::new();
    for ppp in PIXELS_PER_POINT {
        let (ctx, face) = context(ppp);
        for zoom in UI_ZOOM {
            let th = theme(zoom);
            let fill = th.notification_badge_error_bg().to_egui();
            for start in STARTS_PX {
                for count in [1, 7, 12, 120] {
                    // 배지는 요약 안쪽에 놓이므로 한 번 그려 안쪽 거리를 재고, 배지가 `start`에 오도록 요약을 옮긴다.
                    let origin = egui::Pos2::ZERO + egui::Vec2::splat(logical(start, ppp));
                    let first = summary(&ctx, &th, origin, count);
                    let inset = laid_out_start(&ctx, filled(&first, fill)).y - start;
                    let at = egui::pos2(origin.x, logical(start - inset, ppp));
                    let shapes = summary(&ctx, &th, at, count);
                    let laid_out = laid_out_start(&ctx, filled(&shapes, fill)).y;
                    assert!(
                        (laid_out - start).abs() < 0.001,
                        "ppp {ppp} 배율 {zoom}: 배지가 {start} 대신 {laid_out} 에서 시작한다"
                    );
                    let pill = tessellated(&ctx, filled(&shapes, fill));
                    let want = if count > 99 {
                        "99+".to_owned()
                    } else {
                        count.to_string()
                    };
                    let text = texts(&shapes)
                        .into_iter()
                        .find(|t| t.galley.text() == want)
                        .expect("개수 글자");
                    let ink = ink(&ctx, &face, text);
                    let d = ink.bounds.center().y - pill.center().y;
                    if d.abs() > ink.vertical_tolerance() {
                        off.push(format!(
                            "ppp {ppp} 배율 {zoom} 시작 {start} {want}: {d:+.2}"
                        ));
                    }
                }
            }
        }
    }
    assert!(off.is_empty(), "{}건:\n{}", off.len(), off.join("\n"));
}
