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
    cover: Option<bool>,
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
    let covered = cover.unwrap_or_else(|| rect.width() < theme.graph_drawer_cover_below().value());
    let width = if covered {
        rect.width()
    } else {
        theme.graph_drawer_width().value().min(rect.width())
    };
    let boundary = rect.right() - width * progress;
    let exposed = egui::Rect::from_min_max(rect.min, egui::pos2(boundary, rect.bottom()));
    let mut surface = ui.new_child(egui::UiBuilder::new().id_salt("canvas").max_rect(exposed));
    surface.shrink_clip_rect(exposed);
    if cover == Some(true) && selected.is_some() {
        surface.disable();
    }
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
    drawer_heading_focus(ui, theme, title, close_label, false)
}
pub(crate) fn drawer_heading_focus(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    close_label: &str,
    focus: bool,
) -> bool {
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
        .on_hover_text(close_label);
    if focus {
        close.request_focus();
        close.scroll_to_me(None);
    }
    close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close_label));
    let close = close.clicked();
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

/// 버린 출력의 양. 1024 미만은 바이트 그대로, 그 위는 소수 한 자리 KiB·MiB·GiB다.
/// 가운데 값은 올린다. 반올림해 1024.0이 되는 값은 다음 단위로 올리고 GiB에서 멈춘다.
/// 단위는 번역하지 않는다.
pub fn drop_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let tenths = |unit: u128| (u128::from(bytes) * 10 + unit / 2) / unit;
    let mut unit = 1024;
    let mut name = "KiB";
    for next in ["MiB", "GiB"] {
        if tenths(unit) < 10240 {
            break;
        }
        unit *= 1024;
        name = next;
    }
    let shown = tenths(unit);
    format!("{}.{} {name}", shown / 10, shown % 10)
}

/// 버린 출력을 알리는 한 줄. 정보 아이콘은 첫 줄 높이의 가운데에 두고 글은 폭에 맞춰 줄을 바꾼다.
pub fn drawer_output_cut(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    let line_height = theme.font_size_caption.value() * theme.line_height_ui;
    let icon = theme.icon_glyph_size_sm.value();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = theme.workflow_detail_cut_gap().value();
        let (slot, _) = ui.allocate_exact_size(egui::vec2(icon, line_height), egui::Sense::hover());
        let glyph = egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(icon));
        tasty_icons::INFO
            .image(icon, theme.workflow_detail_cut_glyph().to_egui())
            .paint_at(ui, glyph);
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .size(theme.font_size_caption.value())
                    .line_height(Some(line_height))
                    .color(theme.workflow_detail_cut_fg().to_egui()),
            )
            .selectable(false)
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
    drawer_log_block(ui, theme, label, Some(body), None, max_h, copy_tooltip);
}

/// 출력 블록. `cut`은 머리글과 로그 사이, 스크롤 영역 밖에 두는 버린 출력 한 줄이다.
/// `body`가 없으면 복사 버튼과 로그 없이 머리글과 그 한 줄만 그린다. 줄 사이 간격은 [`drawer_body`]가 정한다.
pub fn drawer_log_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    body: Option<&str>,
    cut: Option<&str>,
    max_h: LogicalPx,
    copy_tooltip: Option<&str>,
) {
    if let (Some(body), Some(tooltip)) = (body, copy_tooltip) {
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
    if let Some(cut) = cut {
        drawer_output_cut(ui, theme, cut);
    }
    let Some(body) = body else { return };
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
            for (width, cover) in [
                (360.0, None),
                (479.0, None),
                (480.0, None),
                (560.0, None),
                (980.0, None),
                (980.0, Some(true)),
                (479.0, Some(false)),
            ] {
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
                                        cover,
                                        |ui, key| (ui.clip_rect(), key.to_owned()),
                                        |ui, layout_width| {
                                            (ui.clip_rect(), layout_width, ui.is_enabled())
                                        },
                                    );
                                    assert_eq!(frame.viewport, size);
                                    assert_eq!(frame.canvas.1.value(), width);
                                    if let Some(key) = selection {
                                        let (covered, shown) = frame.drawer.unwrap();
                                        assert_eq!(shown, key);
                                        let expected = if cover.unwrap_or(
                                            width < theme.graph_drawer_cover_below().value(),
                                        ) {
                                            width
                                        } else {
                                            theme.graph_drawer_width().value()
                                        };
                                        assert_eq!(covered.width(), expected);
                                        assert_eq!(frame.canvas.2, cover != Some(true));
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

    /// 정본 `dropSize`와 같은 표기.
    #[test]
    fn drop_size_counts_in_1024_with_one_decimal() {
        const KIB: f64 = 1024.0;
        let bytes = |n: f64| n.round() as u64;
        for (amount, shown) in [
            (9, "9 B"),
            (1023, "1023 B"),
            (1024, "1.0 KiB"),
            (1280, "1.3 KiB"),
            (1792, "1.8 KiB"),
            (1024 * 1024 + 256 * 1024, "1.3 MiB"),
            (bytes(64.2 * KIB), "64.2 KiB"),
            (bytes(1.2 * KIB * KIB), "1.2 MiB"),
            (bytes(381.5 * KIB * KIB), "381.5 MiB"),
            (bytes(2.4 * KIB * KIB * KIB), "2.4 GiB"),
            (1024 * 1024 - 1, "1.0 MiB"),
            (1024 * 1024 * 1024 - 1, "1.0 GiB"),
            (5000 * 1024 * 1024 * 1024, "5000.0 GiB"),
        ] {
            assert_eq!(drop_size(amount), shown, "{amount}");
        }
    }

    /// 출력 블록 하나를 그려 (글과 자리, 로그 바탕, 이미지 수)를 돌려준다.
    fn log_block_shapes(
        theme: &Theme,
        body: Option<&str>,
        cut: Option<&str>,
    ) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>, usize) {
        fn walk(
            shape: &egui::Shape,
            log_bg: egui::Color32,
            out: &mut (Vec<(String, egui::Rect)>, Vec<egui::Rect>, usize),
        ) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, log_bg, out)),
                egui::Shape::Text(text) => out.0.push((
                    text.galley.text().to_owned(),
                    text.galley.rect.translate(text.pos.to_vec2()),
                )),
                egui::Shape::Rect(rect) if rect.brush.is_some() => out.2 += 1,
                egui::Shape::Rect(rect) if rect.fill == log_bg => out.1.push(rect.rect),
                _ => {}
            }
        }
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        let size = egui::vec2(theme.graph_drawer_width().value(), 400.0);
        let mut found = (Vec::new(), Vec::new(), 0);
        // 아이콘 텍스처는 첫 프레임에 올라간다.
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            drawer_body(ui, theme, |ui| {
                                let max = theme.workflow_detail_out_max_height();
                                drawer_log_block(ui, theme, "Output", body, cut, max, Some("Copy"));
                            });
                        });
                });
            });
            out.textures_delta.clear();
            found = (Vec::new(), Vec::new(), 0);
            let log_bg = theme.workflow_detail_log_bg().to_egui();
            for clipped in &out.shapes {
                walk(&clipped.shape, log_bg, &mut found);
            }
        }
        found
    }

    #[test]
    fn the_dropped_line_sits_between_the_header_and_the_log() {
        let theme = tasty_themes::mocha_fallback();
        let cut = "Some output (1.2 MiB total) was dropped.";
        let (texts, logs, icons) = log_block_shapes(&theme, Some("last line"), Some(cut));
        let at = |text: &str| texts.iter().find(|(t, _)| t == text).expect(text).1;
        let gap = theme.spacing_xs.value();
        assert_eq!(logs.len(), 1);
        assert!((logs[0].top() - at(cut).bottom() - gap).abs() < 0.6);
        assert!(at("Output").bottom() < at(cut).top());
        assert!(logs[0].contains_rect(at("last line")));
        assert_eq!(icons, 2, "the copy button and the info icon");
    }

    #[test]
    fn output_with_nothing_kept_has_no_log_and_no_copy_button() {
        let theme = tasty_themes::mocha_fallback();
        let cut = "All output (381.5 MiB) was dropped.";
        let (texts, logs, icons) = log_block_shapes(&theme, None, Some(cut));
        let texts: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(texts, ["Output", cut]);
        assert!(logs.is_empty());
        assert_eq!(icons, 1, "only the info icon");

        let (texts, logs, icons) = log_block_shapes(&theme, Some("whole"), None);
        assert_eq!(texts.len(), 2);
        assert_eq!((logs.len(), icons), (1, 1));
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
