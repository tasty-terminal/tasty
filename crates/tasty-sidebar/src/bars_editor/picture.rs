//! 창 그림(정본 `BarsPicture`): 제목 줄 띠, 작업 영역, 네 변의 바(위젯 칩) 또는 점선 슬롯, 두 바가 만나는 모서리 버튼.
//! 그림은 도식이라 메인 창 배치 계산을 쓰지 않는다. 사각형 계산은 [`picture_layout`]이 순수 함수로 한다.

use tasty_settings::{BarCorner, BarEdge};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{ControlSize, IconButton, Tooltip, TooltipPlacement};

use super::{BarsCopy, BarsView, EdgeView, corner_index, edge_index, edge_name};

/// 그림 안 사각형.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureLayout {
    /// 제목 줄 띠.
    pub titlebar: egui::Rect,
    /// 작업 영역(가운데 칸).
    pub work: egui::Rect,
    /// 변마다의 컨트롤 사각형([`BarEdge::ORDER`] 순서). 켜진 바는 바, 꺼진 변은 슬롯이다.
    pub edges: [egui::Rect; 4],
    /// 켜진 바의 칩이 서는 사각형(바 안쪽 여백과 남이 가진 모서리를 뺀 자리).
    pub chips: [egui::Rect; 4],
    /// 두 바가 모두 켜진 모서리의 버튼 칸([`BarCorner::ORDER`] 순서).
    pub corners: [Option<egui::Rect>; 4],
}

/// 사이드바 폭 단계의 그림 두께.
fn sidebar_thickness(th: &Theme, step: &str) -> f32 {
    match step {
        "narrow" => th.bars_picture_sidebar_narrow(),
        "wide" => th.bars_picture_sidebar_wide(),
        _ => th.bars_picture_sidebar_medium(),
    }
    .value()
}

/// 바가 모서리를 차지하는지: 그 바가 켜졌고, 모서리를 가졌거나 다른 바가 꺼졌다. 꺼진 슬롯은 모서리를 차지하지 않는다
/// (정본 `takes`).
fn takes(view: &BarsView, edge: BarEdge, corner: BarCorner) -> bool {
    let (band, side) = corner.edges();
    let other = if edge == band { side } else { band };
    view.edge(edge).on && (view.corner_owner(corner) == edge || !view.edge(other).on)
}

/// 그림 `outer`(바깥 테두리 포함) 안의 사각형을 정한다. 칸은 열 [왼쪽 두께, 나머지, 오른쪽 두께], 행 [위 두께, 나머지,
/// 아래 두께]이고 두께는 켜진 사이드바가 폭 단계, 켜진 상·하 바가 band, 꺼진 변이 off다.
pub fn picture_layout(th: &Theme, outer: egui::Rect, view: &BarsView) -> PictureLayout {
    let border = th.border_width.value();
    let inner = outer.shrink(border);
    let titlebar = egui::Rect::from_min_size(
        inner.min,
        egui::vec2(inner.width(), th.bars_picture_titlebar_height().value()),
    );
    let grid = egui::Rect::from_min_max(egui::pos2(inner.left(), titlebar.bottom()), inner.max);
    let off = th.bars_picture_off().value();
    let band = th.bars_picture_band().value();
    let on = |e: BarEdge| view.edge(e).on;
    let thick_left = if on(BarEdge::Left) {
        sidebar_thickness(th, &view.edge(BarEdge::Left).width)
    } else {
        off
    };
    let thick_right = if on(BarEdge::Right) {
        sidebar_thickness(th, &view.edge(BarEdge::Right).width)
    } else {
        off
    };
    let thick_top = if on(BarEdge::Top) { band } else { off };
    let thick_bottom = if on(BarEdge::Bottom) { band } else { off };
    let xs = [
        grid.left(),
        grid.left() + thick_left,
        grid.right() - thick_right,
        grid.right(),
    ];
    let ys = [
        grid.top(),
        grid.top() + thick_top,
        grid.bottom() - thick_bottom,
        grid.bottom(),
    ];
    // 칸 범위(열 a..=b, 행 c..=d)의 사각형.
    let cells = |cols: (usize, usize), rows: (usize, usize)| {
        egui::Rect::from_min_max(
            egui::pos2(xs[cols.0], ys[rows.0]),
            egui::pos2(xs[cols.1 + 1], ys[rows.1 + 1]),
        )
    };
    let span = |a: bool| if a { 0 } else { 1 };
    let span_end = |a: bool| if a { 2 } else { 1 };
    let edge_rect = |edge: BarEdge| match edge {
        BarEdge::Top if on(edge) => cells(
            (
                span(takes(view, edge, BarCorner::TopLeft)),
                span_end(takes(view, edge, BarCorner::TopRight)),
            ),
            (0, 0),
        ),
        BarEdge::Bottom if on(edge) => cells(
            (
                span(takes(view, edge, BarCorner::BottomLeft)),
                span_end(takes(view, edge, BarCorner::BottomRight)),
            ),
            (2, 2),
        ),
        BarEdge::Left if on(edge) => cells(
            (0, 0),
            (
                span(takes(view, edge, BarCorner::TopLeft)),
                span_end(takes(view, edge, BarCorner::BottomLeft)),
            ),
        ),
        BarEdge::Right if on(edge) => cells(
            (2, 2),
            (
                span(takes(view, edge, BarCorner::TopRight)),
                span_end(takes(view, edge, BarCorner::BottomRight)),
            ),
        ),
        BarEdge::Top => cells((1, 1), (0, 0)),
        BarEdge::Bottom => cells((1, 1), (2, 2)),
        BarEdge::Left => cells((0, 0), (1, 1)),
        BarEdge::Right => cells((2, 2), (1, 1)),
    };
    let edges = BarEdge::ORDER.map(edge_rect);
    let pad = th.spacing_xs.value();
    // 칩 자리: 바 안쪽 여백 space-xs, 그리고 이 바가 차지한 모서리에 다른 바가 켜져 있으면(모서리 버튼 자리) 그 두께만큼
    // 더 들인다(정본 `pad`).
    let chips = BarEdge::ORDER.map(|edge| {
        let rect = edges[edge_index(edge)].shrink(pad);
        if !on(edge) {
            return rect;
        }
        let corner_pad = |corner: BarCorner, other: BarEdge, thick: f32| {
            if takes(view, edge, corner) && on(other) {
                thick
            } else {
                0.0
            }
        };
        match edge {
            BarEdge::Left | BarEdge::Right => {
                let (tc, bc) = if edge == BarEdge::Left {
                    (BarCorner::TopLeft, BarCorner::BottomLeft)
                } else {
                    (BarCorner::TopRight, BarCorner::BottomRight)
                };
                egui::Rect::from_min_max(
                    egui::pos2(
                        rect.left(),
                        rect.top() + corner_pad(tc, BarEdge::Top, thick_top),
                    ),
                    egui::pos2(
                        rect.right(),
                        rect.bottom() - corner_pad(bc, BarEdge::Bottom, thick_bottom),
                    ),
                )
            }
            BarEdge::Top | BarEdge::Bottom => {
                let (lc, rc) = if edge == BarEdge::Top {
                    (BarCorner::TopLeft, BarCorner::TopRight)
                } else {
                    (BarCorner::BottomLeft, BarCorner::BottomRight)
                };
                egui::Rect::from_min_max(
                    egui::pos2(
                        rect.left() + corner_pad(lc, BarEdge::Left, thick_left),
                        rect.top(),
                    ),
                    egui::pos2(
                        rect.right() - corner_pad(rc, BarEdge::Right, thick_right),
                        rect.bottom(),
                    ),
                )
            }
        }
    });
    let corners = BarCorner::ORDER.map(|corner| {
        let (band_edge, side) = corner.edges();
        if !on(band_edge) || !on(side) {
            return None;
        }
        let col = if side == BarEdge::Left { 0 } else { 2 };
        let row = if band_edge == BarEdge::Top { 0 } else { 2 };
        Some(cells((col, col), (row, row)))
    });
    PictureLayout {
        titlebar,
        work: cells((1, 1), (1, 1)),
        edges,
        chips,
        corners,
    }
}

/// 그림의 입력.
pub(super) struct PictureProps<'a> {
    pub view: &'a BarsView,
    pub chosen: BarEdge,
    pub copy: BarsCopy<'a>,
    /// 툴팁을 고정으로 연 모서리(갤러리 프레임).
    pub corner_tip: Option<BarCorner>,
    /// 포커스 모양을 고정으로 그릴 변·모서리(갤러리 프레임).
    pub pinned_edge: Option<BarEdge>,
    pub pinned_corner: Option<BarCorner>,
    /// 포인터가 올라간 모양을 고정으로 그릴 변(갤러리 프레임).
    pub hover_edge: Option<BarEdge>,
}

/// 그림이 돌려주는 조작.
pub(super) enum PictureAction {
    Choose(BarEdge),
    GiveCorner(BarCorner, BarEdge),
}

/// 그림을 그린다. 변 컨트롤 넷(왼쪽 → 위 → 오른쪽 → 아래)을 먼저, 모서리 버튼을 그다음 등록해 Tab 순서가 정본과 같다.
pub(super) fn draw_picture(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &PictureProps<'_>,
) -> Option<PictureAction> {
    let height = th.bars_picture_height().value();
    let (outer, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    let layout = picture_layout(th, outer, props.view);
    let radius = th.corner_radius.value();
    let painter = ui.painter().clone();
    painter.rect_filled(outer, radius, th.bg_app().to_egui());
    painter.rect_filled(layout.titlebar, 0.0, th.titlebar_bg().to_egui());
    let line = egui::Stroke::new(
        th.border_width.value(),
        th.separator.to_egui_premultiplied(),
    );
    painter.hline(
        layout.titlebar.x_range(),
        layout.titlebar.bottom() - th.border_width.value() / 2.0,
        line,
    );
    painter.rect_filled(
        layout.work,
        0.0,
        th.surface("terminal").focused_bg.to_egui(),
    );
    let mut action = None;
    for edge in BarEdge::ORDER {
        let i = edge_index(edge);
        let response = draw_edge(ui, th, props, edge, layout.edges[i], layout.chips[i]);
        if response.clicked() {
            action = Some(PictureAction::Choose(edge));
        }
    }
    for corner in BarCorner::ORDER {
        let Some(cell) = layout.corners[corner_index(corner)] else {
            continue;
        };
        if let Some(to) = draw_corner(ui, th, props, corner, cell) {
            action = Some(PictureAction::GiveCorner(corner, to));
        }
    }
    painter.rect_stroke(
        outer,
        radius,
        egui::Stroke::new(th.border_width.value(), th.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
    action
}

/// 작업 영역 쪽 변에 긋는 바의 구분선.
fn separator_toward_work(rect: egui::Rect, edge: BarEdge, width: f32) -> [egui::Pos2; 2] {
    let half = width / 2.0;
    match edge {
        BarEdge::Left => [
            egui::pos2(rect.right() - half, rect.top()),
            egui::pos2(rect.right() - half, rect.bottom()),
        ],
        BarEdge::Right => [
            egui::pos2(rect.left() + half, rect.top()),
            egui::pos2(rect.left() + half, rect.bottom()),
        ],
        BarEdge::Top => [
            egui::pos2(rect.left(), rect.bottom() - half),
            egui::pos2(rect.right(), rect.bottom() - half),
        ],
        BarEdge::Bottom => [
            egui::pos2(rect.left(), rect.top() + half),
            egui::pos2(rect.right(), rect.top() + half),
        ],
    }
}

fn draw_edge(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &PictureProps<'_>,
    edge: BarEdge,
    rect: egui::Rect,
    chips: egui::Rect,
) -> egui::Response {
    let bar: &EdgeView = props.view.edge(edge);
    let id = ui.scope_id().with(("bars-edge", edge.name()));
    let response = ui.interact(rect, id, egui::Sense::click());
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let bw = th.border_width.value();
    let name = edge_name(props.copy, edge);
    if bar.on {
        painter.rect_filled(rect, 0.0, th.bg_sidebar().to_egui());
        painter.line_segment(
            separator_toward_work(rect, edge, bw),
            egui::Stroke::new(bw, th.separator.to_egui_premultiplied()),
        );
        draw_chips(ui, th, props.copy, bar, edge, chips);
    } else {
        tasty_ui_widgets::paint_dashed_outline(
            &painter,
            th,
            rect,
            0.0,
            th.border_control().to_egui(),
        );
        let glyph = th.icon_glyph_size_xs.value();
        tasty_icons::PLUS
            .image(glyph, th.text_muted().to_egui())
            .paint_at(
                ui,
                egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph)),
            );
    }
    if response.hovered() || props.hover_edge == Some(edge) {
        painter.rect_filled(rect, 0.0, th.hover_overlay.to_egui_premultiplied());
    }
    if props.chosen == edge {
        painter.rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(
                th.selection_edge_width.value(),
                th.accent_primary().to_egui(),
            ),
            egui::StrokeKind::Inside,
        );
    }
    let focused = response.has_focus() || props.pinned_edge == Some(edge);
    if focused {
        // 링은 바의 테두리와 고른 선 안쪽에 focus-ring-offset만큼 띄운다(정본 outline-offset).
        let inset = th.border_width + th.selection_edge_width + th.focus_ring_offset;
        tasty_ui_widgets::paint_inset_ring(
            &painter,
            th,
            rect,
            inset,
            tasty_ui_widgets::control_ring_color(th, tasty_ui_widgets::Ground::Panel),
        );
    }
    if !bar.on {
        // 슬롯의 이름은 title(정본)이라 포인터를 올리면 툴팁으로 보인다.
        let label = format!("{name}: {}", (props.copy)("settings.bars.edge_off"));
        tasty_ui_widgets::hover_tooltip_toward(ui, th, &response, &label, TooltipPlacement::Bottom);
    }
    response
}

/// 바 안의 위젯 칩. 사이드바는 위에서 아래로, 상·하 바는 왼쪽에서 오른쪽으로 놓고 간격 space-xs다. 사이드바의 채우기
/// 위젯은 남은 길이를 채운다.
fn draw_chips(
    ui: &egui::Ui,
    th: &Theme,
    copy: BarsCopy<'_>,
    bar: &EdgeView,
    edge: BarEdge,
    area: egui::Rect,
) {
    if bar.widgets.is_empty() || !area.is_positive() {
        return;
    }
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    let gap = th.spacing_xs.value();
    let chip_h = th.bars_picture_chip_height().value();
    let pad = th.spacing_xs.value();
    let font = egui::FontId::proportional(th.font_size_micro.value());
    let ink = th.text_secondary_raised().to_egui();
    let names: Vec<String> = bar.widgets.iter().map(|w| w.widget.name(copy)).collect();
    let mut rects = Vec::with_capacity(names.len());
    if edge.down() {
        let fills = bar
            .widgets
            .iter()
            .filter(|w| w.length == tasty_settings::WidgetLength::Fill)
            .count();
        let fixed = (names.len() - fills) as f32 * chip_h;
        let gaps = names.len().saturating_sub(1) as f32 * gap;
        let fill_h = if fills > 0 {
            ((area.height() - fixed - gaps) / fills as f32).max(chip_h)
        } else {
            0.0
        };
        let mut y = area.top();
        for w in &bar.widgets {
            let h = if w.length == tasty_settings::WidgetLength::Fill {
                fill_h
            } else {
                chip_h
            };
            rects.push(egui::Rect::from_min_size(
                egui::pos2(area.left(), y),
                egui::vec2(area.width(), h),
            ));
            y += h + gap;
        }
    } else {
        let mut x = area.left();
        for name in &names {
            let text = painter
                .layout_no_wrap(name.clone(), font.clone(), ink)
                .size()
                .x;
            let w = (text + pad * 2.0 + th.border_width.value() * 2.0).min(area.right() - x);
            rects.push(egui::Rect::from_min_size(
                egui::pos2(x, area.top()),
                egui::vec2(w.max(0.0), area.height().max(chip_h)),
            ));
            x += w + gap;
            if x >= area.right() {
                break;
            }
        }
    }
    let radius = th.corner_radius_sm.value();
    let stroke = egui::Stroke::new(th.border_width.value(), th.border_default().to_egui());
    for ((rect, name), w) in rects.iter().zip(&names).zip(&bar.widgets) {
        painter.rect(
            *rect,
            radius,
            th.surface_raised().to_egui(),
            stroke,
            egui::StrokeKind::Inside,
        );
        let room = (rect.width() - pad * 2.0).max(0.0);
        let mut job = egui::text::LayoutJob::single_section(
            name.clone(),
            egui::TextFormat::simple(font.clone(), ink),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: room,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let galley = painter.layout_job(job);
        // 채우기 칩의 글자는 위에 붙는다(정본 `alignItems: flex-start`), 나머지는 가운데.
        let y = if edge.down() && w.length == tasty_settings::WidgetLength::Fill {
            rect.top() + (chip_h - galley.size().y) / 2.0
        } else {
            rect.center().y - galley.size().y / 2.0
        };
        painter.galley(egui::pos2(rect.left() + pad, y), galley, ink);
    }
}

/// 모서리 버튼: 가진 바를 툴팁에 보이고, 누르면 다른 바에게 준다.
fn draw_corner(
    ui: &mut egui::Ui,
    th: &Theme,
    props: &PictureProps<'_>,
    corner: BarCorner,
    cell: egui::Rect,
) -> Option<BarEdge> {
    let owner = props.view.corner_owner(corner);
    let (band, side) = corner.edges();
    let other = if owner == band { side } else { band };
    let side_len = ControlSize::Sm.height(th);
    let rect = egui::Rect::from_center_size(cell.center(), egui::vec2(side_len, side_len));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .id_salt(("bars-corner", corner_index(corner))),
    );
    let paint = |ui: &mut egui::Ui, r: egui::Rect, c: egui::Color32| {
        tasty_icons::SWAP.image(r.width(), c).paint_at(ui, r);
    };
    let pinned = props.pinned_corner == Some(corner);
    let response = if pinned {
        tasty_ui_widgets::pinned_focus(&mut child, |ui| {
            IconButton::new().size(ControlSize::Sm).show(ui, th, &paint)
        })
    } else {
        IconButton::new()
            .size(ControlSize::Sm)
            .show(&mut child, th, &paint)
    };
    let name = (props.copy)(corner_key(corner));
    let taken = tasty_i18n::fill_args(
        &(props.copy)("settings.bars.corner_taken_by"),
        &[&edge_name(props.copy, owner)],
    );
    let text = format!("{name}\n{taken}");
    let placement = if band == BarEdge::Top {
        TooltipPlacement::Bottom
    } else {
        TooltipPlacement::Top
    };
    if props.corner_tip == Some(corner) && ui.is_rect_visible(response.rect) {
        Tooltip::new(&text)
            .placement(placement)
            .id_source(("bars-corner-tip", corner_index(corner)))
            .show(ui, th, response.rect);
    } else {
        tasty_ui_widgets::hover_tooltip_toward(ui, th, &response, &text, placement);
    }
    response.clicked().then_some(other)
}

fn corner_key(corner: BarCorner) -> &'static str {
    match corner {
        BarCorner::TopLeft => "settings.bars.corner_tl",
        BarCorner::TopRight => "settings.bars.corner_tr",
        BarCorner::BottomLeft => "settings.bars.corner_bl",
        BarCorner::BottomRight => "settings.bars.corner_br",
    }
}
