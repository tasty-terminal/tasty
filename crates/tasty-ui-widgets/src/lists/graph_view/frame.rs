//! 그래프 뷰를 담는 틀과 상세(Drawer) 자리.
//! 상세는 캔버스 위에 겹치며, 가려진 영역은 캔버스 입력을 받지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::{ControlSize, IconButton, margin_all};

/// 그래프 뷰를 담는 틀. surface는 자체 헤더·줌 버튼을 그리고 팝업은 back bar의 버튼 동작을 받아 처리한다.
pub enum GraphFrame<A> {
    /// 탭 surface — 헤더 띠 + 캔버스 위 줌 클러스터를 그래프 뷰가 그린다.
    /// `bed_focused`는 캔버스가 칠할 포커스 값이다.
    Surface { bed_focused: bool },
    /// 본문보다 먼저 처리된 팝업 back bar 동작.
    Popup(Option<A>),
}

impl<A> GraphFrame<A> {
    /// 캔버스 바탕. 탭 surface는 포커스를 보이고, surface가 아닌 팝업은 그대로 `workflow-canvas-bg`다.
    pub fn canvas_bg(&self, theme: &Theme) -> egui::Color32 {
        match self {
            Self::Surface { bed_focused } => crate::surface_bed(theme, *bed_focused),
            Self::Popup(_) => theme.workflow_canvas_bg().to_egui(),
        }
    }

    /// 캔버스 위에 줌 클러스터를 직접 그리는 틀인지.
    pub fn owns_zoom_cluster(&self) -> bool {
        matches!(self, Self::Surface { .. })
    }
}

/// 상세 패널의 왼쪽 경계선.
pub fn paint_drawer_divider(painter: &egui::Painter, theme: &Theme, dock: egui::Rect) {
    let ends = [dock.left_top(), dock.left_bottom()];
    painter.line_segment(
        ends,
        egui::Stroke::new(
            theme.border_width.value(),
            theme.workflow_detail_border().to_egui(),
        ),
    );
}

/// 캔버스와 상세 자리를 나눈 결과.
pub struct GraphDrawerSplit<C, D> {
    pub canvas: C,
    /// 상세를 그렸을 때만 있다.
    pub drawer: Option<D>,
    /// 캔버스가 받은 크기. 맞춤·줌 앵커 계산에 쓴다.
    pub viewport: egui::Vec2,
}

/// Draw the full graph viewport with the drawer sliding over its right edge.
/// The canvas receives its full layout width and a Ui limited to the exposed area.
pub fn graph_with_drawer<C, D>(
    ui: &mut egui::Ui,
    theme: &Theme,
    selected: Option<&str>,
    drawer: impl FnOnce(&mut egui::Ui, &str) -> D,
    canvas: impl FnOnce(&mut egui::Ui, LogicalPx) -> C,
) -> GraphDrawerSplit<C, D> {
    let (rect, _) = ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
    let id = ui.scope_id().with("graph_drawer");
    let duration = if theme.reduced_motion {
        0.0
    } else {
        theme.graph_drawer_motion().to_secs_f32()
    };
    let progress = ui.ctx().animate_bool_with_time_and_easing(
        id,
        selected.is_some(),
        duration,
        egui::emath::easing::cubic_out,
    );
    // Keep drawing the last selection during its close animation.
    let shown = ui.data_mut(|data| {
        if let Some(key) = selected {
            if data.get_temp::<String>(id).as_deref() != Some(key) {
                data.insert_temp(id, key.to_owned());
            }
        } else if progress == 0.0 {
            data.remove::<String>(id);
        }
        data.get_temp::<String>(id)
    });
    let width = if rect.width() < theme.graph_drawer_cover_below().value() {
        rect.width()
    } else {
        theme.graph_drawer_width().value().min(rect.width())
    };
    let boundary = rect.right() - width * progress;
    let exposed = egui::Rect::from_min_max(rect.min, egui::pos2(boundary, rect.bottom()));
    let mut surface = ui.new_child(egui::UiBuilder::new().id_salt("canvas").max_rect(exposed));
    surface.shrink_clip_rect(exposed);
    let canvas = canvas(&mut surface, LogicalPx(rect.width()));
    let drawer = shown.filter(|_| progress > 0.0).map(|key| {
        let slot = egui::Rect::from_min_size(
            egui::pos2(boundary, rect.top()),
            egui::vec2(width, rect.height()),
        );
        let painter = ui.painter_at(rect);
        if width < rect.width() {
            painter.add(
                theme
                    .shadow_popover()
                    .to_egui()
                    .as_shape(slot, egui::CornerRadius::ZERO),
            );
        }
        painter.rect_filled(slot, 0.0, theme.workflow_detail_bg().to_egui());
        let mut panel = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("drawer", &key))
                .max_rect(slot)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        panel.shrink_clip_rect(slot.intersect(rect));
        if selected.is_none() {
            panel.disable();
        }
        let result = drawer(&mut panel, &key);
        if width < rect.width() {
            paint_drawer_divider(&painter, theme, slot);
        }
        result
    });
    GraphDrawerSplit {
        canvas,
        drawer,
        viewport: rect.size(),
    }
}

/// The title and close button remain accessible while the detail body scrolls.
pub fn drawer_heading(ui: &mut egui::Ui, theme: &Theme, title: &str, close_label: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(
            ui.available_width(),
            theme.graph_drawer_head_height().value(),
        ),
        egui::Sense::hover(),
    );
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("heading")
            .max_rect(rect.shrink2(egui::vec2(theme.spacing_xs.value(), 0.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    row.shrink_clip_rect(rect);
    let close = IconButton::new()
        .size(ControlSize::Sm)
        .show(&mut row, theme, &|ui, r, c| {
            tasty_icons::CLOSE.image(r.height(), c).paint_at(ui, r)
        })
        .on_hover_text(close_label)
        .clicked();
    let text = row.available_rect_before_wrap();
    let mut label = row.new_child(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    label.add_space((theme.workflow_detail_padding() - theme.spacing_xs).value());
    label.add(
        egui::Label::new(
            egui::RichText::new(title)
                .strong()
                .size(theme.font_size_body.value()),
        )
        .truncate(),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        egui::Stroke::new(
            theme.border_width.value(),
            theme.workflow_detail_border().to_egui(),
        ),
    );
    close
}

pub fn drawer_body<R>(
    ui: &mut egui::Ui,
    theme: &Theme,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let dock = ui.available_rect_before_wrap();
    ui.painter()
        .rect_filled(dock, 0.0, theme.workflow_detail_bg().to_egui());

    let mut out = None;
    egui::Frame::NONE
        .inner_margin(margin_all(theme.workflow_detail_padding()))
        .show(ui, |ui| {
            ui.set_min_width(dock.width() - theme.workflow_detail_padding().value() * 2.0);
            ui.spacing_mut().item_spacing =
                egui::vec2(theme.spacing_xs.value(), theme.spacing_xs.value());
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .show(ui, |ui| out = Some(add_contents(ui)));
        });
    out
}

/// 상세 캡션. 문구의 대소문자를 그대로 쓰고 caption 크기로 그린다.
pub fn drawer_section(ui: &mut egui::Ui, theme: &Theme, title: &str) {
    ui.label(
        egui::RichText::new(title)
            .size(theme.font_size_caption.value())
            .color(theme.text_muted().to_egui()),
    );
}

/// 라벨과 값. 값이 패널의 남은 폭보다 길면 그 폭 안에서 줄을 바꾼다.
pub fn drawer_row(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(theme.font_size_caption.value())
                .color(theme.text_muted().to_egui()),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(value)
                    .size(theme.font_size_caption.value())
                    .color(theme.text_primary().to_egui()),
            )
            .wrap(),
        );
    });
}

/// CLI에 그대로 쓰는 식별자는 mono 값으로 두고 선택·복사할 수 있게 한다. 긴 값은 줄을 바꾼다.
pub fn drawer_mono_row(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(theme.font_size_caption.value())
                .color(theme.text_muted().to_egui()),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(value)
                    .monospace()
                    .size(theme.font_size_caption.value())
                    .color(theme.text_primary().to_egui()),
            )
            .selectable(true)
            .wrap(),
        );
    });
}

/// 높이를 넘으면 스크롤하는 텍스트 블록. `copy_tooltip`이 있으면 복사 버튼도 표시한다.
pub fn drawer_text_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    body: &str,
    max_h: LogicalPx,
    copy_tooltip: Option<&str>,
) {
    if let Some(tooltip) = copy_tooltip {
        ui.horizontal(|ui| {
            drawer_section(ui, theme, label);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if IconButton::new()
                    .size(ControlSize::Sm)
                    .show(ui, theme, &|ui, rect, c| {
                        tasty_icons::COPY.image(rect.height(), c).paint_at(ui, rect)
                    })
                    .on_hover_text(tooltip)
                    .clicked()
                {
                    ui.ctx().copy_text(body.to_owned());
                }
            });
        });
    } else {
        drawer_section(ui, theme, label);
    }
    egui::Frame::NONE
        .fill(theme.workflow_detail_log_bg().to_egui())
        .inner_margin(margin_all(theme.spacing_xs))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(max_h.value())
                .auto_shrink([false, true])
                .id_salt(label)
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .monospace()
                                .size(theme.font_size_caption.value())
                                .color(theme.text_primary().to_egui()),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                });
        });
}

/// 높이를 넘으면 스크롤하는 산문 블록. 줄바꿈과 공백은 받은 그대로 두고 폭에 맞춰 줄을 바꾼다.
pub fn drawer_prose_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    body: &str,
    max_h: LogicalPx,
) {
    drawer_section(ui, theme, label);
    egui::Frame::NONE
        .fill(theme.workflow_detail_log_bg().to_egui())
        .inner_margin(margin_all(theme.spacing_xs))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(max_h.value())
                .auto_shrink([false, true])
                .id_salt(label)
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(body)
                                .size(theme.font_size_caption.value())
                                .color(theme.text_secondary().to_egui()),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latte() -> Theme {
        let file = tasty_themes::ThemeFile::parse(tasty_themes::LATTE_TOML_TEXT).expect("latte");
        let (partial, is_light) = file.to_partial();
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.apply_partial(&partial);
        Theme::with_colors(colors, is_light.unwrap_or(true))
    }

    #[test]
    fn drawer_preserves_viewport_and_clips_input_at_its_edge() {
        for mut theme in [tasty_themes::mocha_fallback(), latte()] {
            theme.reduced_motion = true;
            for width in [360.0, 479.0, 480.0, 560.0, 980.0] {
                let ctx = tasty_egui_theme::new_context();
                let size = egui::vec2(width, 280.0);
                for selection in [None, Some("a"), Some("b"), None] {
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    };
                    ctx.run_pass(raw, |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                root_ui,
                                |ui| {
                                    let frame = graph_with_drawer(
                                        ui,
                                        &theme,
                                        selection,
                                        |ui, key| (ui.clip_rect(), key.to_owned()),
                                        |ui, layout_width| (ui.clip_rect(), layout_width),
                                    );
                                    assert_eq!(frame.viewport, size);
                                    assert_eq!(frame.canvas.1.value(), width);
                                    if let Some(key) = selection {
                                        let (covered, shown) = frame.drawer.unwrap();
                                        assert_eq!(shown, key);
                                        let expected =
                                            if width < theme.graph_drawer_cover_below().value() {
                                                width
                                            } else {
                                                theme.graph_drawer_width().value()
                                            };
                                        assert_eq!(covered.width(), expected);
                                        assert_eq!(frame.canvas.0.right(), covered.left());
                                    } else {
                                        assert!(frame.drawer.is_none());
                                        assert_eq!(frame.canvas.0.width(), width);
                                    }
                                },
                            )
                        });
                    })
                    .textures_delta
                    .clear();
                }
            }
        }
    }

    /// 공백 없는 긴 값은 줄을 바꾸고, 본문 폭을 넓혀 다음 칸을 패널 밖으로 밀지 않는다.
    #[test]
    fn long_row_values_stay_inside_the_drawer() {
        let theme = tasty_themes::mocha_fallback();
        let long = "tr-ba5481277d5c474fa67285a810910107".repeat(3);
        let rows: [fn(&mut egui::Ui, &Theme, &str, &str); 2] = [drawer_row, drawer_mono_row];
        for row in rows {
            let ctx = tasty_egui_theme::new_context();
            let size = egui::vec2(theme.graph_drawer_width().value(), 280.0);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut measured = None;
            ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            measured = drawer_body(ui, &theme, |ui| {
                                let right = ui.max_rect().right();
                                row(ui, &theme, "Id", "short");
                                let short = ui.min_rect().height();
                                row(ui, &theme, "Id", &long);
                                (right, short, ui.min_rect())
                            });
                        });
                });
            })
            .textures_delta
            .clear();
            let (right, short, used) = measured.expect("drawer body");
            assert!(used.right() <= right + 0.5, "{} > {right}", used.right());
            assert!(used.height() > short * 3.0, "the long value did not wrap");
        }
    }

    /// 팝업의 그래프는 surface가 아니므로 포커스를 보이지 않는다. 탭 surface만 바탕 쌍을 읽는다.
    #[test]
    fn only_the_tab_surface_canvas_shows_focus() {
        for theme in [tasty_themes::mocha_fallback(), latte()] {
            assert_eq!(
                GraphFrame::<()>::Popup(None).canvas_bg(&theme),
                theme.workflow_canvas_bg().to_egui()
            );
            assert_eq!(
                GraphFrame::<()>::Surface { bed_focused: true }.canvas_bg(&theme),
                theme.surface_bed_focused().to_egui()
            );
            assert_eq!(
                GraphFrame::<()>::Surface { bed_focused: false }.canvas_bg(&theme),
                theme.surface_bed_unfocused().to_egui()
            );
        }
    }
}
