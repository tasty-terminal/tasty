//! 접힌 바를 다시 여는 탭. 바가 접히면 창에서 사라지고, 작업 영역의 그 변에 탭 하나만 남는다.
//! 탭은 바를 다시 여는 일만 하고 개수·점·배지를 그리지 않는다. 키보드 정지점이 아니다.
//!
//! 변을 따라 잰 길이는 `bar-reopen-length`, 변에서 튀어나온 깊이는 `bar-reopen-depth`다. 변에 붙은
//! 쪽에는 테두리와 둥근 모서리가 없다. 글리프는 창 안쪽을 가리키는 홑 chevron이다.

use tasty_type_appearance::theme::Theme;

/// 탭이 붙는 작업 영역의 변.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarReopenEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl BarReopenEdge {
    /// 창 안쪽을 가리키는 글리프.
    fn glyph(self) -> tasty_icons::Icon {
        match self {
            Self::Left => tasty_icons::CHEVRON_RIGHT,
            Self::Right => tasty_icons::CHEVRON_LEFT,
            Self::Top => tasty_icons::CHEVRON_DOWN,
            Self::Bottom => tasty_icons::CHEVRON_UP,
        }
    }

    /// 툴팁이 뜨는 쪽. 창 안쪽이다.
    fn tooltip_placement(self) -> crate::TooltipPlacement {
        match self {
            Self::Left => crate::TooltipPlacement::Right,
            Self::Right => crate::TooltipPlacement::Left,
            Self::Top => crate::TooltipPlacement::Bottom,
            Self::Bottom => crate::TooltipPlacement::Top,
        }
    }
}

/// 작업 영역 `work`의 `edge` 변에 붙는 탭의 사각형.
///
/// 좌·우 변에서 `along`은 작업 영역 위 끝부터 잰 탭의 위 끝이다. 변의 양 끝에서 `bar-reopen-edge-inset`
/// 안으로 잡고, 변이 탭보다 짧으면 위 끝 쪽을 지킨다. `None`이면 위 끝에서 `bar-reopen-edge-inset`이다.
/// 위 변 탭은 오른쪽 끝에서, 아래 변 탭은 왼쪽 끝에서 `bar-reopen-corner-inset` 안쪽이며 `along`을 쓰지 않는다.
pub fn bar_reopen_rect(
    theme: &Theme,
    work: egui::Rect,
    edge: BarReopenEdge,
    along: Option<f32>,
) -> egui::Rect {
    let length = theme.bar_reopen_length().value();
    let depth = theme.bar_reopen_depth().value();
    let inset = theme.bar_reopen_edge_inset().value();
    let corner = theme.bar_reopen_corner_inset().value();
    let top = || {
        let wanted = along.unwrap_or(inset);
        work.top() + wanted.min(work.height() - length - inset).max(inset)
    };
    match edge {
        BarReopenEdge::Left => {
            egui::Rect::from_min_size(egui::pos2(work.left(), top()), egui::vec2(depth, length))
        }
        BarReopenEdge::Right => egui::Rect::from_min_size(
            egui::pos2(work.right() - depth, top()),
            egui::vec2(depth, length),
        ),
        BarReopenEdge::Top => egui::Rect::from_min_size(
            egui::pos2(work.right() - corner - length, work.top()),
            egui::vec2(length, depth),
        ),
        BarReopenEdge::Bottom => egui::Rect::from_min_size(
            egui::pos2(work.left() + corner, work.bottom() - depth),
            egui::vec2(length, depth),
        ),
    }
}

/// 하단바 탭이 서 있는 동안 상태 표시줄의 보이는 첫 칸이 시작하는 자리(상태 표시줄 왼쪽 끝에서). 탭 끝
/// (`bar-reopen-corner-inset` + `bar-reopen-length`)과 `space-xs`이고 모두 UI 배율 안이다(배율 1에서 48).
/// 탭이 작업 영역을 덮는 규칙의 유일한 예외다.
pub fn bar_reopen_status_lead(theme: &Theme) -> tasty_type_geometry::length::LogicalPx {
    theme.bar_reopen_corner_inset() + theme.bar_reopen_length() + theme.spacing_xs
}

/// 탭의 겉모양 상태. 갤러리 표본은 상태를 고정해 그린다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarReopenState {
    Rest,
    Hover,
    Press,
}

/// `rect`에 탭을 그리고 응답을 돌려준다. `label`은 툴팁 문구다(`sidebar.show_button` 등).
/// 포인터가 대기 시간 넘게 머물면 툴팁을 창 안쪽으로 띄운다.
pub fn bar_reopen_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    edge: BarReopenEdge,
    label: &str,
) -> egui::Response {
    // 포인터만 받는다. `Sense::click()`은 키보드 정지점(FOCUSABLE)도 만든다.
    let response = ui.allocate_rect(rect, egui::Sense::CLICK);
    let state = if response.is_pointer_button_down_on() {
        BarReopenState::Press
    } else if response.hovered() {
        BarReopenState::Hover
    } else {
        BarReopenState::Rest
    };
    paint_bar_reopen(ui, theme, rect, edge, state);
    if crate::tooltip_hover_delay_elapsed(ui.ctx(), theme, response.id, response.hovered()) {
        crate::Tooltip::new(label)
            .id_source(response.id)
            .placement(edge.tooltip_placement())
            .show(ui, theme, rect);
    }
    response
}

/// 탭의 모양만 그린다. 변에 붙은 쪽을 뺀 세 변에 테두리를 긋고, 변에서 떨어진 두 모서리만 둥글린다.
/// 누름·hover 바탕은 테두리 안쪽에 덮는다.
pub fn paint_bar_reopen(
    ui: &egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    edge: BarReopenEdge,
    state: BarReopenState,
) {
    let border = theme.border_width.value();
    let radius = theme.bar_reopen_radius().value();
    let inner_radius = (radius - border).max(0.0);
    let corners = |r: f32| {
        let r = r.round() as u8;
        match edge {
            BarReopenEdge::Left => egui::CornerRadius {
                nw: 0,
                sw: 0,
                ne: r,
                se: r,
            },
            BarReopenEdge::Right => egui::CornerRadius {
                nw: r,
                sw: r,
                ne: 0,
                se: 0,
            },
            BarReopenEdge::Top => egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: r,
                se: r,
            },
            BarReopenEdge::Bottom => egui::CornerRadius {
                nw: r,
                ne: r,
                sw: 0,
                se: 0,
            },
        }
    };
    // 바깥을 테두리 색으로 채우고, 변에 붙은 쪽만 빼고 테두리 폭만큼 들인 안쪽을 바탕으로 채운다.
    let inner = match edge {
        BarReopenEdge::Left => egui::Rect::from_min_max(
            rect.min + egui::vec2(0.0, border),
            rect.max - egui::vec2(border, border),
        ),
        BarReopenEdge::Right => egui::Rect::from_min_max(
            rect.min + egui::vec2(border, border),
            rect.max - egui::vec2(0.0, border),
        ),
        BarReopenEdge::Top => egui::Rect::from_min_max(
            rect.min + egui::vec2(border, 0.0),
            rect.max - egui::vec2(border, border),
        ),
        BarReopenEdge::Bottom => egui::Rect::from_min_max(
            rect.min + egui::vec2(border, border),
            rect.max - egui::vec2(border, 0.0),
        ),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, corners(radius), theme.bar_reopen_border());
    painter.rect_filled(inner, corners(inner_radius), theme.bar_reopen_bg());
    let wash = match state {
        BarReopenState::Rest => None,
        BarReopenState::Hover => Some(theme.bar_reopen_bg_hover()),
        BarReopenState::Press => Some(theme.bar_reopen_bg_press()),
    };
    if let Some(wash) = wash {
        painter.rect_filled(inner, corners(inner_radius), wash.to_egui_premultiplied());
    }
    let size = theme.bar_reopen_icon_size().value();
    let glyph = egui::Rect::from_center_size(inner.center(), egui::vec2(size, size));
    edge.glyph()
        .image(size, theme.bar_reopen_fg().into())
        .paint_at(ui, glyph);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(zoom: f32) -> Theme {
        Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom)
    }

    const WORK: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 36.0),
        max: egui::pos2(800.0, 600.0),
    };

    #[test]
    fn a_side_tab_keeps_the_height_it_is_given_inside_the_edge() {
        for zoom in [1.0, 1.2] {
            let th = theme(zoom);
            let length = th.bar_reopen_length().value();
            let depth = th.bar_reopen_depth().value();
            let inset = th.bar_reopen_edge_inset().value();

            let left = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, Some(12.0));
            assert_eq!(left.min, egui::pos2(0.0, 36.0 + 12.0), "zoom {zoom}");
            assert_eq!(left.size(), egui::vec2(depth, length), "zoom {zoom}");

            let right = bar_reopen_rect(&th, WORK, BarReopenEdge::Right, Some(12.0));
            assert_eq!(right.min, egui::pos2(800.0 - depth, 36.0 + 12.0));

            // 기록이 없으면 위 끝에서 inset.
            let unset = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, None);
            assert_eq!(unset.top(), 36.0 + inset);

            // 양 끝에서 inset 안으로 잡는다.
            let high = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, Some(-50.0));
            assert_eq!(high.top(), 36.0 + inset);
            let low = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, Some(10_000.0));
            assert_eq!(low.bottom(), 600.0 - inset);
        }
    }

    #[test]
    fn a_short_edge_keeps_the_tab_at_its_top_end() {
        let th = theme(1.0);
        let inset = th.bar_reopen_edge_inset().value();
        let short = egui::Rect::from_min_size(egui::pos2(0.0, 36.0), egui::vec2(800.0, 10.0));
        let tab = bar_reopen_rect(&th, short, BarReopenEdge::Left, Some(100.0));
        assert_eq!(tab.top(), 36.0 + inset);
    }

    #[test]
    fn top_and_bottom_tabs_stand_a_corner_inset_from_their_corner() {
        let th = theme(1.0);
        let length = th.bar_reopen_length().value();
        let depth = th.bar_reopen_depth().value();
        let corner = th.bar_reopen_corner_inset().value();
        assert_eq!(corner, depth + th.spacing_xs.value());

        let top = bar_reopen_rect(&th, WORK, BarReopenEdge::Top, Some(300.0));
        assert_eq!(top.min, egui::pos2(800.0 - corner - length, 36.0));
        assert_eq!(top.size(), egui::vec2(length, depth));

        let bottom = bar_reopen_rect(&th, WORK, BarReopenEdge::Bottom, None);
        assert_eq!(bottom.min, egui::pos2(corner, 600.0 - depth));
        assert_eq!(bottom.size(), egui::vec2(length, depth));
    }

    #[test]
    fn the_glyph_and_the_tooltip_point_into_the_window() {
        use crate::TooltipPlacement as P;
        assert_eq!(BarReopenEdge::Left.tooltip_placement(), P::Right);
        assert_eq!(BarReopenEdge::Right.tooltip_placement(), P::Left);
        assert_eq!(BarReopenEdge::Top.tooltip_placement(), P::Bottom);
        assert_eq!(BarReopenEdge::Bottom.tooltip_placement(), P::Top);
        assert_eq!(
            BarReopenEdge::Left.glyph().uri,
            tasty_icons::CHEVRON_RIGHT.uri
        );
        assert_eq!(
            BarReopenEdge::Right.glyph().uri,
            tasty_icons::CHEVRON_LEFT.uri
        );
        assert_eq!(
            BarReopenEdge::Top.glyph().uri,
            tasty_icons::CHEVRON_DOWN.uri
        );
        assert_eq!(
            BarReopenEdge::Bottom.glyph().uri,
            tasty_icons::CHEVRON_UP.uri
        );
    }

    #[test]
    fn a_press_on_the_tab_reports_a_click() {
        let th = theme(1.0);
        let ctx = tasty_egui_theme::new_context();
        let rect = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, Some(20.0));
        let pos = rect.center();
        let mut clicked = false;
        let events = [
            vec![egui::Event::PointerMoved(pos)],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ];
        for events in events {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            clicked |= bar_reopen_button(
                                ui,
                                &th,
                                rect,
                                BarReopenEdge::Left,
                                "Show sidebar",
                            )
                            .clicked();
                        })
                });
            })
            .textures_delta
            .clear();
        }
        assert!(clicked);
    }

    #[test]
    fn the_tab_is_not_a_keyboard_stop() {
        let th = theme(1.0);
        let ctx = tasty_egui_theme::new_context();
        let rect = bar_reopen_rect(&th, WORK, BarReopenEdge::Left, None);
        let mut sense = None;
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        sense = Some(
                            bar_reopen_button(ui, &th, rect, BarReopenEdge::Left, "Show sidebar")
                                .sense,
                        );
                    })
            });
        })
        .textures_delta
        .clear();
        let sense = sense.expect("drawn");
        assert!(sense.senses_click());
        assert!(!sense.is_focusable());
    }
}
