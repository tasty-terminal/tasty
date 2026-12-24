//! 튜토리얼 안내 말풍선. 화면 공간에 맞춰 방향을 고르고 넘치면 위치를 조정한다.
//! 배치는 place_callout에서 계산하며 표시 값은 Theme와 공용 버튼을 사용한다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, Ground};

use tasty_i18n::t;

/// 기준폭. 좁은 화면에서는 줄이고 긴 본문은 스크롤한다.
pub const CALLOUT_W: LogicalPx = LogicalPx(244.0);
/// tail 삼각 크기(12px diamond 전사).
const TAIL: LogicalPx = LogicalPx(12.0);
/// up/down tail 의 좌측 기준 앵커 offset(디자인 left:28).
const TAIL_OFF_H: LogicalPx = LogicalPx(28.0);
/// left/right tail 의 상단 기준 앵커 offset(디자인 top:24).
const TAIL_OFF_V: LogicalPx = LogicalPx(24.0);

/// 단계 표시 점의 지름. 상태 점과 역할이 달라 같은 숫자의 다른 토큰으로 대체하지 않는다.
const STEP_RAIL_DOT_SIZE: LogicalPx = LogicalPx(5.0);

/// 마커가 말풍선의 어느 쪽에 있는지 = tail 방향.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tail {
    Up,
    Down,
    Left,
    Right,
}

/// 배치 결과 — 말풍선 좌상단 pos + tail 방향 + tail 앵커 offset(clamp 반영).
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub pos: egui::Pos2,
    pub tail: Tail,
    /// up/down 이면 좌측에서의 x offset, left/right 이면 상단에서의 y offset.
    pub tail_offset: LogicalPx,
}

fn fits(rect: egui::Rect, safe: egui::Rect) -> bool {
    rect.min.x >= safe.min.x
        && rect.min.y >= safe.min.y
        && rect.max.x <= safe.max.x
        && rect.max.y <= safe.max.y
}

/// edge-avoidance 배치 — 선호순서 below→above→right→left 중 안전영역에 들어가는
/// 첫 후보를 쓰고, 아무것도 안 맞으면 below 를 안전영역으로 clamp 한다. tail 은
/// clamp 후에도 마커 중심을 조준하도록 offset 을 재계산한다.
pub fn place_callout(
    marker: egui::Rect,
    size: egui::Vec2,
    screen: egui::Rect,
    gap: f32,
    safe: f32,
) -> Placement {
    let safe_rect = screen.shrink(safe);
    let (candidates, below) = candidates(marker, size, gap);
    let (pos, tail) = candidates
        .into_iter()
        .find(|(pos, _)| fits(egui::Rect::from_min_size(*pos, size), safe_rect))
        .unwrap_or(below);
    let pos = clamp_into(pos, size, safe_rect);
    aim(marker, size, pos, tail)
}

type Candidate = (egui::Pos2, Tail);

/// 마커 둘레의 네 자리(선호 순서)와 맞는 자리가 없을 때 쓰는 아래 자리.
fn candidates(marker: egui::Rect, size: egui::Vec2, gap: f32) -> ([Candidate; 4], Candidate) {
    let below = (
        egui::pos2(
            marker.center().x - TAIL_OFF_H.value(),
            marker.bottom() + gap,
        ),
        Tail::Up,
    );
    let above = (
        egui::pos2(
            marker.center().x - TAIL_OFF_H.value(),
            marker.top() - gap - size.y,
        ),
        Tail::Down,
    );
    let right = (
        egui::pos2(marker.right() + gap, marker.center().y - TAIL_OFF_V.value()),
        Tail::Left,
    );
    let left = (
        egui::pos2(
            marker.left() - gap - size.x,
            marker.center().y - TAIL_OFF_V.value(),
        ),
        Tail::Right,
    );

    ([below, above, right, left], below)
}

fn clamp_into(pos: egui::Pos2, size: egui::Vec2, safe: egui::Rect) -> egui::Pos2 {
    egui::pos2(
        pos.x
            .clamp(safe.min.x, (safe.max.x - size.x).max(safe.min.x)),
        pos.y
            .clamp(safe.min.y, (safe.max.y - size.y).max(safe.min.y)),
    )
}

/// 넓은 카드의 배치. 대상이 없으면 창 가운데, 대상 둘레에 자리가 없으면 대상의 오른쪽 위 안쪽에 둔다. 둘 다 꼬리가
/// 없다. 셸은 왼쪽 위에서 시작하므로 터미널에서 오른쪽 위가 가장 덜 쓰인다.
pub fn place_card(
    marker: Option<egui::Rect>,
    size: egui::Vec2,
    screen: egui::Rect,
    gap: f32,
    safe: f32,
) -> (egui::Pos2, Option<Placement>) {
    let safe_rect = screen.shrink(safe);
    let Some(marker) = marker else {
        let pos = screen.center() - size / 2.0;
        return (clamp_into(pos, size, safe_rect), None);
    };
    let around = candidates(marker, size, gap)
        .0
        .into_iter()
        .map(|(pos, tail)| {
            // 꼬리가 대상을 향하는 한 카드를 옆으로 밀어 창 안에 넣는다.
            let inside = clamp_into(pos, size, safe_rect);
            match tail {
                Tail::Up | Tail::Down => (egui::pos2(inside.x, pos.y), tail),
                Tail::Left | Tail::Right => (egui::pos2(pos.x, inside.y), tail),
            }
        })
        .find(|(pos, _)| fits(egui::Rect::from_min_size(*pos, size), safe_rect));
    match around {
        Some((pos, tail)) => (pos, Some(aim(marker, size, pos, tail))),
        None => {
            let pos = egui::pos2(marker.right() - gap - size.x, marker.top() + gap);
            (clamp_into(pos, size, safe_rect), None)
        }
    }
}

/// 꼬리가 마커 가운데를 향하게 한다.
fn aim(marker: egui::Rect, size: egui::Vec2, pos: egui::Pos2, tail: Tail) -> Placement {
    let tail_offset = match tail {
        Tail::Up | Tail::Down => {
            LogicalPx(marker.center().x - pos.x).clamp(TAIL, LogicalPx(size.x) - TAIL)
        }
        Tail::Left | Tail::Right => {
            LogicalPx(marker.center().y - pos.y).clamp(TAIL, LogicalPx(size.y) - TAIL)
        }
    };

    Placement {
        pos,
        tail,
        tail_offset,
    }
}

/// Measure title and body with the same fonts and width as the rendered card.
pub fn measure_callout(
    ctx: &egui::Context,
    theme: &Theme,
    title: &str,
    body: &str,
    available: egui::Vec2,
) -> egui::Vec2 {
    let width = CALLOUT_W.value().min(
        (available.x - theme.spacing_lg.value() * 2.0)
            .max(theme.item_height_interactive.value() * 2.0),
    );
    let content_width = (width - theme.spacing_lg.value() * 2.0).max(theme.spacing_lg.value());
    let text_height = ctx.fonts_mut(|f| {
        f.layout(
            title.to_owned(),
            egui::FontId::proportional(theme.font_size_body.value()),
            theme.text_primary().to_egui(),
            content_width,
        )
        .size()
        .y + f
            .layout(
                body.to_owned(),
                egui::FontId::proportional(theme.font_size_caption.value()),
                theme.text_secondary().to_egui(),
                content_width,
            )
            .size()
            .y
    });
    let height =
        text_height + theme.item_height_interactive.value() * 3.0 + theme.spacing_lg.value() * 3.0;
    egui::vec2(
        width,
        height.min(
            (available.y - theme.spacing_lg.value() * 2.0)
                .max(theme.item_height_interactive.value() * 3.0),
        ),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CalloutClick {
    None,
    Next,
    Back,
    Skip,
    Practice,
}

pub(super) fn remote_badge(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("tutorial_remote_badge");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let image = image::load_from_memory(include_bytes!("../assets/remote-workspace.png"))
        .expect("bundled remote workspace screenshot")
        .to_rgba8();
    let pixels = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    let texture = ctx.load_texture(
        "remote workspace badge",
        pixels,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

pub struct CalloutProps<'a> {
    pub screenshot: Option<&'a egui::TextureHandle>,
    pub step: usize,
    pub total: usize,
    /// 단계 점을 그린다. 갈래가 있는 주제는 숫자만 보인다.
    pub dots: bool,
    pub title: &'a str,
    pub body: &'a str,
    pub first: bool,
    pub last: bool,
    pub ready: bool,
    pub prepare: bool,
    pub size: egui::Vec2,
    pub focus_next: bool,
    pub anchored: bool,
}

pub struct CalloutResponse {
    pub action: CalloutClick,
    pub rect: egui::Rect,
    pub clicked: bool,
}

/// 말풍선 Area의 레이어. 스포트라이트 scrim과 마커도 이 레이어에 말풍선보다 먼저 그려 말풍선
/// 아래에 합성한다.
pub fn callout_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("tutorial_callout"))
}

pub fn callout_frame(theme: &Theme) -> egui::Frame {
    egui::Frame::new()
        .fill(theme.surface_raised().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.border_frame().to_egui(),
        ))
        .corner_radius(theme.corner_radius.value())
        .shadow(theme.shadow_modal().to_egui())
        .inner_margin(tasty_ui_widgets::margin_sym(
            theme.spacing_lg,
            theme.spacing_md,
        ))
}

pub fn draw_callout(
    ctx: &egui::Context,
    theme: &Theme,
    placement: Placement,
    props: CalloutProps<'_>,
) -> CalloutResponse {
    let mut action = CalloutClick::None;
    let layer = callout_layer();
    let area = egui::Area::new(layer.id)
        .order(layer.order)
        .fixed_pos(placement.pos)
        .show(ctx, |ui| {
            callout_frame(theme)
                .show(ui, |ui| {
                    ui.set_width(
                        (props.size.x - theme.spacing_lg.value() * 2.0)
                            .max(theme.spacing_lg.value()),
                    );
                    ui.spacing_mut().item_spacing =
                        egui::vec2(theme.spacing_sm.value(), theme.spacing_xs.value());
                    ui.label(
                        egui::RichText::new(format!("{} / {}", props.step, props.total))
                            .monospace()
                            .size(theme.font_size_micro.value())
                            .color(theme.accent_primary_raised().to_egui()),
                    );
                    let body_height = (props.size.y
                        - theme.item_height_interactive.value() * 3.0
                        - theme.spacing_lg.value() * 2.0)
                        .max(theme.font_size_body.value());
                    // 제목 위 간격을 스크롤 영역 안에 둔다. 한자와 가나는 대체 글꼴에서 줄 위로 나오므로, 잘림 경계가
                    // 제목 줄과 붙으면 글자 윗부분이 잘린다.
                    let title_gap = theme.spacing_xs.value();
                    ui.add_space(-title_gap);
                    egui::ScrollArea::vertical()
                        .id_salt("tutorial_body")
                        .max_height(body_height + title_gap)
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Never,
                            ..Default::default()
                        })
                        .show(ui, |ui| {
                            ui.add_space(title_gap);
                            ui.label(
                                egui::RichText::new(props.title)
                                    .size(theme.font_size_body.value())
                                    .strong()
                                    .color(theme.text_primary().to_egui()),
                            );
                            if let Some(texture) = props.screenshot {
                                let width = ui.available_width().min(texture.size_vec2().x);
                                ui.image((
                                    texture.id(),
                                    egui::vec2(width, width / texture.aspect_ratio()),
                                ));
                            }
                            ui.label(
                                egui::RichText::new(props.body)
                                    .size(theme.font_size_caption.value())
                                    .color(theme.text_secondary_raised().to_egui()),
                            );
                        });
                    ui.horizontal(|ui| {
                        let dots = if props.dots { props.total } else { 0 };
                        for i in 0..dots {
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(STEP_RAIL_DOT_SIZE.value(), STEP_RAIL_DOT_SIZE.value()),
                                egui::Sense::hover(),
                            );
                            let color = if i + 1 == props.step {
                                theme.accent_primary()
                            } else {
                                theme.surface_active()
                            };
                            ui.painter().circle_filled(
                                r.center(),
                                STEP_RAIL_DOT_SIZE.value() * 0.5,
                                color.to_egui(),
                            );
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if !props.ready
                            && !props.prepare
                            && Button::new(t("tutorial.btn_try"))
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .show(ui, theme)
                                .clicked()
                        {
                            ui.memory_mut(|m| {
                                if let Some(id) = m.focused() {
                                    m.surrender_focus(id);
                                }
                            });
                            action = CalloutClick::Practice;
                        }

                        // 말풍선은 raised 바탕이라 ghost 글자도 raised 잉크로 그린다.
                        if Button::new(t("tutorial.btn_skip"))
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Sm)
                            .ground(Ground::Raised)
                            .show(ui, theme)
                            .clicked()
                        {
                            action = CalloutClick::Skip;
                        }
                        if !props.first
                            && Button::new(t("tutorial.btn_back"))
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .show(ui, theme)
                                .clicked()
                        {
                            action = CalloutClick::Back;
                        }
                        let label = if props.prepare {
                            t("tutorial.btn_prepare")
                        } else if props.last {
                            t("tutorial.btn_done")
                        } else {
                            t("tutorial.btn_next")
                        };
                        // 초기 포커스는 할당 직후 요청해 첫 표시 패스에 링이 있다.
                        let next = Button::new(label)
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .enabled(props.ready)
                            .request_focus(props.focus_next)
                            .show(ui, theme);
                        if next.clicked() {
                            action = CalloutClick::Next;
                        }
                    });
                })
                .response
                .rect
        });
    // Do not draw a misleading pointer on an unanchored summary/recovery card.
    if props.anchored {
        paint_tail(
            &ctx.layer_painter(area.response.layer_id),
            area.inner,
            theme,
            placement,
        );
    }
    let clicked = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| area.inner.contains(p))
    });
    CalloutResponse {
        action,
        rect: area.inner,
        clicked,
    }
}

/// tail 삼각형 — bubble 모서리에서 마커 방향으로 튀어나온다. 외곽 2변만 stroke.
pub(crate) fn paint_tail(p: &egui::Painter, bubble: egui::Rect, theme: &Theme, pl: Placement) {
    let fill = theme.surface_raised().to_egui();
    let stroke = egui::Stroke::new(theme.border_width.value(), theme.border_frame().to_egui());
    let h = TAIL / 2.0;
    let off = pl.tail_offset;
    let (a, b, apex) = match pl.tail {
        Tail::Up => {
            let cx = LogicalPx(bubble.min.x) + off;
            (
                egui::pos2((cx - h).value(), bubble.min.y),
                egui::pos2((cx + h).value(), bubble.min.y),
                egui::pos2(cx.value(), bubble.min.y - h.value()),
            )
        }
        Tail::Down => {
            let cx = LogicalPx(bubble.min.x) + off;
            (
                egui::pos2((cx - h).value(), bubble.max.y),
                egui::pos2((cx + h).value(), bubble.max.y),
                egui::pos2(cx.value(), bubble.max.y + h.value()),
            )
        }
        Tail::Left => {
            let cy = LogicalPx(bubble.min.y) + off;
            (
                egui::pos2(bubble.min.x, (cy - h).value()),
                egui::pos2(bubble.min.x, (cy + h).value()),
                egui::pos2(bubble.min.x - h.value(), cy.value()),
            )
        }
        Tail::Right => {
            let cy = LogicalPx(bubble.min.y) + off;
            (
                egui::pos2(bubble.max.x, (cy - h).value()),
                egui::pos2(bubble.max.x, (cy + h).value()),
                egui::pos2(bubble.max.x + h.value(), cy.value()),
            )
        }
    };
    p.add(egui::Shape::convex_polygon(
        vec![a, apex, b],
        fill,
        egui::Stroke::NONE,
    ));
    p.line_segment([a, apex], stroke);
    p.line_segment([apex, b], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 800.0))
    }
    const SIZE: egui::Vec2 = egui::Vec2 { x: 244.0, y: 150.0 };

    #[test]
    fn prefers_below_when_room() {
        let marker = egui::Rect::from_min_size(egui::pos2(400.0, 40.0), egui::vec2(120.0, 60.0));
        let p = place_callout(marker, SIZE, screen(), 12.0, 8.0);
        assert_eq!(p.tail, Tail::Up);
        assert!(p.pos.y > marker.bottom(), "callout below marker");
    }

    #[test]
    fn flips_above_when_no_room_below() {
        let marker = egui::Rect::from_min_size(egui::pos2(400.0, 720.0), egui::vec2(120.0, 60.0));
        let p = place_callout(marker, SIZE, screen(), 12.0, 8.0);
        assert_eq!(p.tail, Tail::Down);
        assert!(p.pos.y + SIZE.y <= marker.top(), "callout above marker");
    }

    #[test]
    fn clamps_into_safe_area() {
        let marker = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(40.0, 40.0));
        let p = place_callout(marker, SIZE, screen(), 12.0, 8.0);
        assert!(p.pos.x >= 8.0, "clamped to left safe margin: {}", p.pos.x);
    }

    #[test]
    fn tail_keeps_aiming_after_clamp() {
        let marker = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(40.0, 40.0));
        let p = place_callout(marker, SIZE, screen(), 12.0, 8.0);
        assert!(p.tail_offset >= TAIL && p.tail_offset <= LogicalPx(SIZE.x) - TAIL);
        let aim_x = LogicalPx(p.pos.x) + p.tail_offset;
        assert!(
            (aim_x - LogicalPx(marker.center().x)).abs() <= LogicalPx(SIZE.x),
            "tail aims near marker center"
        );
    }
    #[test]
    fn long_translations_keep_actions_inside_a_small_viewport() {
        // 다른 시험의 전역 번역 초기화와 경쟁하지 않도록 크기를 재기 전에 초기화한다.
        tasty_i18n::init("en");
        let theme = tasty_themes::theme();
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 300.0));
        for title in [
            "A long title that wraps across several lines",
            "워크스페이스와 페인 안에서 서피스를 분할하는 방법",
            "ワークスペースのサーフェスを分割する方法",
        ] {
            for _ in 0..3 {
                let mut rect = egui::Rect::NOTHING;
                ctx.run_pass(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        let body = "A long explanation. ".repeat(40);
                        let size = measure_callout(ctx, &theme, title, &body, screen.size());
                        let placement = place_callout(
                            egui::Rect::from_center_size(screen.center(), egui::Vec2::ZERO),
                            size,
                            screen,
                            theme.spacing_md.value(),
                            theme.spacing_sm.value(),
                        );
                        rect = draw_callout(
                            ctx,
                            &theme,
                            placement,
                            CalloutProps {
                                screenshot: None,
                                step: 2,
                                total: 6,
                                dots: true,
                                title,
                                body: &body,
                                first: false,
                                last: false,
                                ready: false,
                                prepare: false,
                                size,
                                focus_next: false,
                                anchored: false,
                            },
                        )
                        .rect;
                    },
                )
                .textures_delta
                .clear();
                assert!(screen.contains_rect(rect), "{title}: {rect:?}");
            }
        }
    }

    fn latte() -> Theme {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        Theme::with_colors(colors, is_light.unwrap_or(true))
    }

    /// WCAG 대비. 두 색 모두 불투명이다.
    fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
        let lum = |c: egui::Color32| {
            let lin = |v: u8| {
                let s = f64::from(v) / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// 그린 순서대로 모은 글자와 채움 사각형(그림자 흐림은 뺀다).
    #[derive(Debug)]
    enum Drawn {
        Text(String, egui::Rect, egui::Color32),
        Fill(egui::Rect, egui::Color32),
    }

    /// 말풍선을 그려 칠해진 글자와 채움 사각형을 그린 순서로 모은다. 새 Area는 첫 프레임에 크기만
    /// 재므로 두 번 그리고, 페이드인 중간 알파가 섞이지 않게 애니메이션 시간을 0으로 둔다.
    #[test]
    fn the_callout_uses_the_modal_shadow_and_frame_edge() {
        for th in [tasty_themes::mocha_fallback(), latte()] {
            let frame = callout_frame(&th);
            assert_eq!(frame.stroke.color, th.border_frame().to_egui());
            assert_eq!(frame.shadow, th.shadow_modal().to_egui());
            assert_eq!(
                frame.corner_radius,
                egui::CornerRadius::from(th.corner_radius.value())
            );
        }
    }

    fn painted_shapes(theme: &Theme) -> Vec<Drawn> {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let size = measure_callout(ctx, theme, "Title", "Body", screen.size());
                    let placement = place_callout(
                        egui::Rect::from_center_size(screen.center(), egui::Vec2::ZERO),
                        size,
                        screen,
                        theme.spacing_md.value(),
                        theme.spacing_sm.value(),
                    );
                    draw_callout(
                        ctx,
                        theme,
                        placement,
                        CalloutProps {
                            screenshot: None,
                            step: 2,
                            total: 6,
                            dots: true,
                            title: "Title",
                            body: "Body",
                            first: false,
                            last: false,
                            ready: true,
                            prepare: false,
                            size,
                            focus_next: false,
                            anchored: true,
                        },
                    );
                },
            );
            out.textures_delta.clear();
            fn collect(shape: &egui::Shape, out: &mut Vec<Drawn>) {
                match shape {
                    egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                    egui::Shape::Text(t) => {
                        let section = t.galley.job.sections.first().map(|s| s.format.color);
                        let color = t.override_text_color.unwrap_or(match section {
                            Some(c) if c != egui::Color32::PLACEHOLDER => c,
                            _ => t.fallback_color,
                        });
                        out.push(Drawn::Text(
                            t.galley.text().to_owned(),
                            t.visual_bounding_rect(),
                            color,
                        ));
                    }
                    egui::Shape::Rect(r) if r.blur_width == 0.0 => {
                        out.push(Drawn::Fill(r.rect, r.fill));
                    }
                    _ => {}
                }
            }
            texts.clear();
            for clipped in &out.shapes {
                collect(&clipped.shape, &mut texts);
            }
        }
        texts
    }

    #[test]
    fn topics_ghost_reads_the_raised_ink_and_clears_text_contrast() {
        tasty_i18n::init("en");
        let topics = t("tutorial.btn_skip");
        let latte = latte();
        // Latte에서 panel 잉크와 raised 잉크가 갈려야 이 시험이 바탕을 가린다.
        assert_ne!(latte.button_ghost_fg(), latte.button_ghost_raised_fg());
        for (name, theme) in [("mocha", tasty_themes::mocha_fallback()), ("latte", latte)] {
            let shapes = painted_shapes(&theme);
            let at: Vec<usize> = shapes
                .iter()
                .enumerate()
                .filter(|(_, d)| matches!(d, Drawn::Text(s, _, _) if s == topics))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(at.len(), 1, "{name}: {shapes:?}");
            let Drawn::Text(_, text_rect, ink) = &shapes[at[0]] else {
                unreachable!()
            };
            let ink = *ink;
            assert_eq!(ink, theme.button_ghost_raised_fg().to_egui(), "{name}");
            // 글자 아래 바탕: 글자보다 먼저 그려졌고 글자 중심을 덮는 마지막 불투명 채움(말풍선 프레임).
            let ground = shapes[..at[0]]
                .iter()
                .rev()
                .find_map(|d| match d {
                    Drawn::Fill(r, c) if c.a() == 255 && r.contains(text_rect.center()) => Some(*c),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{name}: no fill under {topics}"));
            assert_eq!(ground, theme.surface_raised().to_egui(), "{name}");
            let ratio = contrast(ink, ground);
            assert!(ratio >= 4.5, "{name}: {topics} {ratio:.2}:1");
        }
    }

    /// 줄 위로 나오는 대체 글꼴의 글자. 줄 간격까지 든 면 높이 1.5em을 1.16em 줄의 가운데에 맞추면 이만큼 올라간다.
    const GLYPH_OVERHANG_EM: f32 = 0.17;

    /// 제목은 스크롤 영역의 첫 줄이다. 줄 위로 나온 글자가 잘리지 않게 잘림 경계가 줄보다 위에 있고, 단계 글자와의
    /// 간격과 카드 크기는 그대로다. 글꼴 파일에 기대지 않게 글자가 아니라 경계를 잰다.
    #[test]
    fn the_title_row_leaves_room_above_for_tall_glyphs() {
        // 잘림 경계를 올리기 전에 잰 카드 높이.
        for (zoom, height) in [(0.8, 94.0), (1.0, 116.0), (1.3, 146.0)] {
            let theme =
                Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
            let ctx = egui::Context::default();
            ctx.global_style_mut(|s| s.animation_time = 0.0);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
            let mut card = egui::Rect::NOTHING;
            let mut size = egui::Vec2::ZERO;
            let mut rows = Vec::new();
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let mut out = ctx.run_pass(input, |ctx| {
                    size = measure_callout(ctx, &theme, "Title", "Body", screen.size());
                    let placement = Placement {
                        pos: egui::pos2(100.0, 100.0),
                        tail: Tail::Up,
                        tail_offset: TAIL,
                    };
                    let props = CalloutProps {
                        screenshot: None,
                        step: 1,
                        total: 11,
                        dots: false,
                        title: "Title",
                        body: "Body",
                        first: true,
                        last: false,
                        ready: true,
                        prepare: false,
                        size,
                        focus_next: false,
                        anchored: false,
                    };
                    card = draw_callout(ctx, &theme, placement, props).rect;
                });
                out.textures_delta.clear();
                rows = out
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) => Some((
                            text.galley.text().to_owned(),
                            egui::Rect::from_min_size(text.pos, text.galley.size()),
                            shape.clip_rect,
                        )),
                        _ => None,
                    })
                    .collect();
            }
            let row = |wanted: &str| {
                rows.iter()
                    .find(|(text, ..)| text == wanted)
                    .unwrap_or_else(|| panic!("{wanted} is not drawn: {rows:?}"))
            };
            let (_, step, _) = row("1 / 11");
            let (_, title, clip) = row("Title");
            let (_, body, _) = row("Body");
            let gap = theme.spacing_xs.value();
            let room = title.top() - clip.top();
            let overhang = theme.font_size_body.value() * GLYPH_OVERHANG_EM;
            assert!(room >= overhang, "{zoom}: {room} above the title row");
            assert!((title.top() - step.bottom() - gap).abs() < 0.5, "{zoom}");
            assert!((body.top() - title.bottom() - gap).abs() < 0.5, "{zoom}");
            assert!((card.height() - height).abs() < 0.5, "{zoom}: {card:?}");
        }
    }
}
