//! Tutorial topic picker drawn inside the host popup.
use crate::{TutorialRuntime, catalog::TRACKS};
use tasty_design_tokens::generated::component::tutorial::PICKER_SIZE;
use tasty_i18n::t;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::tokens::{STRUCT_GAP_2, TUTORIAL_STEP_GAP_X};
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, hspace, margin_all,
};

/// 기본 크기(510 × 510). 리스트는 헤더·탭과 푸터 사이 남는 높이를 채우고 넘치면 내부 스크롤한다.
pub fn tutorial_topics_default_size() -> egui::Vec2 {
    // UI 배율은 팝업을 등록하는 쪽이 곱한다.
    egui::Vec2::splat(PICKER_SIZE.value())
}

#[derive(Default)]
pub struct TopicKeys {
    pub left: bool,
    pub right: bool,
    pub down: bool,
    pub up: bool,
    pub confirm: bool,
}

/// Returns true when the host should close the picker.
pub fn draw_topics(
    ui: &mut egui::Ui,
    th: &Theme,
    tutorial: &mut TutorialRuntime,
    keys: TopicKeys,
) -> bool {
    let mut close = false;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
    let width = ui.available_width();

    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: th.spacing_lg.value() as i8,
            right: th.spacing_lg.value() as i8,
            top: th.spacing_md.value() as i8,
            bottom: th.spacing_md.value() as i8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("tutorial.popup_title"))
                        .size(th.font_size_body.value())
                        .strong()
                        .color(th.text_primary().to_egui()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if IconButton::new()
                        .variant(IconButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .show(ui, th, &|ui, rect, c| {
                            tasty_icons::CLOSE
                                .image(rect.height(), c)
                                .paint_at(ui, rect)
                        })
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });
    hsep(ui, th, width);

    let labels = [
        "tutorial.track_basic",
        "tutorial.track_advanced",
        "tutorial.track_depth",
        "tutorial.track_custom",
    ]
    .map(t);
    let current = TRACKS
        .iter()
        .position(|track| *track == tutorial.track)
        .unwrap_or(0);
    let range = ui.available_rect_before_wrap().x_range();
    let clicked = tasty_ui_widgets::draw_tab_strip(
        ui,
        th,
        &tasty_ui_widgets::TabStripData {
            labels: &labels,
            active: current,
            x_range: range,
        },
    );
    let next = clicked.unwrap_or_else(|| {
        if keys.left {
            current.saturating_sub(1)
        } else if keys.right {
            (current + 1).min(TRACKS.len() - 1)
        } else {
            current
        }
    });
    if current != next {
        tutorial.track = TRACKS[next];
    }
    let mut rows: Vec<usize> = (0..tutorial.progress.len())
        .filter(|&i| {
            let entry = tutorial.entry(i);
            entry.visible && entry.track == tutorial.track
        })
        .collect();
    if tutorial.track == crate::Track::Custom {
        rows.sort_by_key(|&index| {
            let guide = tutorial.entry(index).plugin.expect("custom guide");
            (guide.order, guide.owner.as_str())
        });
    }
    if rows.is_empty() {
        ui.label(t("tutorial.custom_empty"));
        return close;
    }
    let position = rows
        .iter()
        .position(|i| *i == tutorial.popup_selected)
        .unwrap_or(0);
    let position = if keys.up {
        position.saturating_sub(1)
    } else if keys.down {
        (position + 1).min(rows.len() - 1)
    } else {
        position
    };
    tutorial.popup_selected = rows[position];
    // 키로 옮긴 선택과 열 때의 선택이 보이는 범위 밖이면 스크롤이 따라간다. 누른 행은 이미 보인다.
    let shown_id = ui.scope_id().with("shown_selection");
    let shown = ui.data(|data| data.get_temp::<usize>(shown_id));
    let follow = shown != Some(tutorial.popup_selected);
    ui.data_mut(|data| data.insert_temp(shown_id, tutorial.popup_selected));
    let save_error = tutorial.save_error.then(|| {
        egui::WidgetText::from(t("tutorial.save_error")).into_galley(
            ui,
            None,
            width,
            egui::TextStyle::Body,
        )
    });
    // 리스트 아래에 그리는 구분선·푸터·저장 실패 문구의 높이를 먼저 빼서, 팝업이 작아져도 푸터가 바닥에 보인다.
    let below_list = th.border_width.value()
        + footer_height(ui, th)
        + save_error.as_ref().map_or(0.0, |galley| galley.size().y);
    let list_margin = egui::Margin::same(th.spacing_sm.value() as i8);
    let list_height = (ui.available_height() - below_list - list_margin.sum().y).max(0.0);
    egui::Frame::new().inner_margin(list_margin).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = th.spacing_xs.value();
                for (number, &i) in rows.iter().enumerate() {
                    let topic = tutorial.entry(i);
                    let sel = tutorial.popup_selected == i;
                    let status = if tutorial.progress[i].completed {
                        (
                            t("tutorial.status_done"),
                            tasty_ui_widgets::TagVariant::Success,
                        )
                    } else if tutorial.progress[i].started {
                        (
                            t("tutorial.status_progress"),
                            tasty_ui_widgets::TagVariant::Accent,
                        )
                    } else {
                        (
                            t("tutorial.status_new"),
                            tasty_ui_widgets::TagVariant::Default,
                        )
                    };
                    let row = TopicRow {
                        number: number + 1,
                        title: t(topic.title_key),
                        description: if topic.plugin.is_some() {
                            topic.description
                        } else {
                            t(topic.description)
                        },
                        provider: topic.plugin.is_some(),
                        selected: sel,
                        status,
                    };
                    let row = ui.push_id(topic.id, |ui| topic_row(ui, th, row));
                    if row.inner {
                        tutorial.popup_selected = i;
                    }
                    if follow && sel {
                        ui.scroll_to_rect(row.response.rect, None);
                    }
                }
            });
    });
    hsep(ui, th, width);

    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: th.spacing_lg.value() as i8,
            right: th.spacing_lg.value() as i8,
            top: th.spacing_md.value() as i8,
            bottom: th.spacing_md.value() as i8,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(t("tutorial.esc_hint"))
                        .family(tasty_ui_widgets::label_font_family())
                        .size(th.font_size_micro.value())
                        .color(th.text_muted().to_egui()),
                );
                let selected = tutorial.popup_selected;
                let progress = &tutorial.progress[selected];
                let resume = progress.resume > 0 || (progress.started && !progress.completed);
                let start = Button::new(t(if resume {
                    "tutorial.btn_resume"
                } else if progress.completed {
                    "tutorial.btn_replay"
                } else {
                    "tutorial.btn_start"
                }))
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm);
                let restart = resume.then(|| {
                    Button::new(t("tutorial.btn_restart"))
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Sm)
                });
                // Tab 순서가 화면 순서와 같도록 왼쪽부터 만든다.
                let used = start.desired_width(ui, th)
                    + restart.as_ref().map_or(LogicalPx(0.0), |button| {
                        button.desired_width(ui, th) + th.spacing_sm
                    });
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let free = LogicalPx(ui.available_width()) - used;
                    hspace(ui, free.max(LogicalPx(0.0)));
                    if let Some(restart) = restart {
                        // 호스트가 Enter를 egui 입력에서 먼저 지우므로 포커스와 `confirm`으로 누름을 가린다.
                        // 아래의 공통 확인 경로는 `resume`을 그대로 둬 이어서 시작하므로, 처음부터는 여기서 `resume`을 0으로 되돌린다.
                        let response = restart.show(ui, th);
                        if response.clicked() || (keys.confirm && response.has_focus()) {
                            tutorial.progress[selected].resume = 0;
                            tutorial.request_start(selected);
                            close = true;
                        }
                        hspace(ui, th.spacing_sm);
                    }
                    if start.show(ui, th).clicked() {
                        tutorial.request_start(selected);
                        close = true;
                    }
                });
            });
        });

    if keys.confirm {
        tutorial.request_start(tutorial.popup_selected);
        close = true;
    }
    if let Some(galley) = save_error {
        ui.label(galley);
    }
    close
}

/// 푸터 높이: 위아래 여백과 단추 줄. 단추 줄은 작은 단추와 egui 가로 줄의 최소 높이 중 큰 쪽이다.
fn footer_height(ui: &egui::Ui, th: &Theme) -> f32 {
    let margin = f32::from(th.spacing_md.value() as i8);
    margin * 2.0 + ControlSize::Sm.height(th).max(ui.spacing().interact_size.y)
}

/// 주제 행 — 인덱스 캡 + 제목/설명. 클릭되면 `true`(선택). 선택 시 surface-active
/// + accent 캡 + `tutorial-topic-selected-border` 보더.
struct TopicRow<'a> {
    number: usize,
    title: &'a str,
    description: &'a str,
    provider: bool,
    selected: bool,
    status: (&'a str, tasty_ui_widgets::TagVariant),
}
fn topic_row(ui: &mut egui::Ui, th: &Theme, row: TopicRow<'_>) -> bool {
    let TopicRow {
        number: n,
        title,
        description: desc,
        provider,
        selected: sel,
        status,
    } = row;
    let border = if sel {
        th.tutorial_topic_selected_border().to_egui()
    } else {
        egui::Color32::TRANSPARENT
    };
    let fill = if sel {
        th.surface_active().to_egui()
    } else {
        egui::Color32::TRANSPARENT
    };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(th.border_width.value(), border))
        .corner_radius(th.corner_radius.value())
        .inner_margin(margin_all(th.spacing_xs * 2.5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = TUTORIAL_STEP_GAP_X;
                let (cap, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                let (cap_bg, cap_fg) = if sel {
                    (th.accent_primary().to_egui(), th.text_on_accent().to_egui())
                } else {
                    (
                        th.surface_raised().to_egui(),
                        th.text_muted_raised().to_egui(),
                    )
                };
                ui.painter()
                    .rect_filled(cap, th.corner_radius_sm.value(), cap_bg);
                ui.painter().text(
                    cap.center(),
                    egui::Align2::CENTER_CENTER,
                    n.to_string(),
                    egui::FontId::monospace(th.font_size_micro.value()),
                    cap_fg,
                );
                let text_width = (ui.available_width()
                    - tasty_ui_widgets::tag_width(ui, th, status.0)
                    - TUTORIAL_STEP_GAP_X)
                    .max(0.0);
                ui.vertical(|ui| {
                    ui.set_width(text_width);
                    ui.spacing_mut().item_spacing.y = STRUCT_GAP_2.value();
                    let (title_fg, desc_fg) = if sel {
                        (th.text_on_active(), th.text_on_active())
                    } else {
                        (th.text_primary(), th.text_muted())
                    };
                    ui.label(
                        egui::RichText::new(title)
                            .size(th.font_size_body.value())
                            .color(title_fg.to_egui()),
                    );
                    if provider {
                        tasty_ui_widgets::tag_mono(
                            ui,
                            th,
                            desc,
                            tasty_ui_widgets::TagVariant::Default,
                            false,
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(desc)
                                .size(th.font_size_caption.value())
                                .color(desc_fg.to_egui()),
                        );
                    }
                });
                tasty_ui_widgets::tag(ui, th, status.0, status.1, false);
            });
        });
    // 포인터만 받는다. 행은 위아래 키로 고르므로 Tab 자리를 차지하지 않는다.
    ui.interact(
        resp.response.rect,
        resp.response.id.with("row"),
        egui::Sense::CLICK,
    )
    .clicked()
}

fn hsep(ui: &mut egui::Ui, th: &tasty_type_appearance::theme::Theme, width: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, th.border_width.value()),
        egui::Sense::hover(),
    );
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `size` 팝업 본문을 두 프레임 그려 시작 단추 글자의 가운데 y를 돌려준다.
    fn start_label_center_y(track: crate::Track, size: egui::Vec2, save_error: bool) -> f32 {
        fn find(shape: &egui::Shape, label: &str, out: &mut Vec<f32>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    out.push(text.visual_bounding_rect().center().y);
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, label, out)),
                _ => {}
            }
        }
        let th = tasty_themes::mocha_fallback();
        let ctx = egui::Context::default();
        let mut tutorial = TutorialRuntime::default();
        tutorial.track = track;
        tutorial.save_error = save_error;
        let mut found = Vec::new();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|ui| {
                    draw_topics(ui, &th, &mut tutorial, TopicKeys::default());
                });
            });
            out.textures_delta.clear();
            found.clear();
            out.shapes
                .iter()
                .for_each(|c| find(&c.shape, t("tutorial.btn_start"), &mut found));
        }
        assert_eq!(found.len(), 1, "{track:?} {size:?}: 시작 단추 수");
        found[0]
    }

    /// 심화 탭을 작은 높이로 열고 아래 키와 위 키로 끝까지 오가면, 고른 행은 늘 목록 안에 온전히 보인다.
    #[test]
    fn the_list_scrolls_to_the_row_chosen_with_the_arrow_keys() {
        fn fills(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(rect) => out.push(rect.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| fills(shape, out)),
                _ => {}
            }
        }
        let th = tasty_themes::mocha_fallback();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut tutorial = TutorialRuntime::default();
        tutorial.track = crate::Track::InDepth;
        let rows = crate::all_topics()
            .iter()
            .filter(|topic| topic.track == crate::Track::InDepth)
            .count();
        let size = egui::vec2(tutorial_topics_default_size().x, 260.0);
        let mut time = 0.0;
        let mut clipped = 0;
        for down in [vec![true; rows], vec![false; rows]].concat() {
            let mut selected = None;
            for pass in 0..20 {
                time += 0.1;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(time),
                    ..Default::default()
                };
                let keys = TopicKeys {
                    down: down && pass == 0,
                    up: !down && pass == 0,
                    ..Default::default()
                };
                let mut keys = Some(keys);
                let mut out = ctx.run_pass(input, |ctx| {
                    ctx.root_ui(|ui| {
                        let keys = keys.take().unwrap_or_default();
                        draw_topics(ui, &th, &mut tutorial, keys);
                    });
                });
                out.textures_delta.clear();
                let active = th.surface_active().to_egui();
                selected = out.shapes.iter().find_map(|shape| {
                    let mut rects = Vec::new();
                    fills(&shape.shape, &mut rects);
                    let row = rects.iter().find(|rect| rect.fill == active)?;
                    Some((row.rect, shape.clip_rect))
                });
            }
            let (row, clip) = selected.expect("the chosen row is drawn");
            assert!(
                row.top() >= clip.top() - 0.5 && row.bottom() <= clip.bottom() + 0.5,
                "{} {row:?} {clip:?}",
                tutorial.popup_selected
            );
            clipped += usize::from(row.height() * rows as f32 > clip.height());
        }
        assert!(clipped > 0, "목록이 다 보이면 스크롤을 가리지 못한다");
    }

    /// 진행 중인 주제의 두 버튼은 화면에서도 Tab 순서에서도 Restart, Resume이고 사이가 `space-sm`이다. Resume은
    /// 푸터의 오른쪽 여백에 닿는다.
    #[test]
    fn restart_comes_before_resume_with_the_design_gap() {
        fn fills(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(rect) => out.push(rect.clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| fills(shape, out)),
                _ => {}
            }
        }
        fn labels(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) => {
                    out.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| labels(shape, out)),
                _ => {}
            }
        }
        let th = tasty_themes::mocha_fallback();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut tutorial = TutorialRuntime::default();
        tutorial.progress[tutorial.popup_selected].started = true;
        // 닫기·탭·스크롤바와 두 버튼까지 닿고도 남는 횟수.
        let max_tabs = tutorial.progress.len() + 8;
        let size = tutorial_topics_default_size();
        let mut draw = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                focused: true,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|ui| {
                    draw_topics(ui, &th, &mut tutorial, TopicKeys::default());
                });
            });
            out.textures_delta.clear();
            let (mut rects, mut texts) = (Vec::new(), Vec::new());
            for shape in &out.shapes {
                fills(&shape.shape, &mut rects);
                labels(&shape.shape, &mut texts);
            }
            // 버튼 바탕: 글자 가운데를 덮는 버튼 높이의 채움.
            let button = |key: &str| {
                let label = t(key);
                let (_, text) = texts
                    .iter()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("{label} is not drawn: {texts:?}"));
                rects
                    .iter()
                    .map(|rect| rect.rect)
                    .find(|rect| {
                        rect.contains(text.center())
                            && (rect.height() - ControlSize::Sm.height(&th)).abs() < 0.5
                    })
                    .unwrap_or_else(|| panic!("{label} has no button: {rects:?}"))
            };
            (
                button("tutorial.btn_restart"),
                button("tutorial.btn_resume"),
            )
        };
        draw(Vec::new());
        let (restart, resume) = draw(Vec::new());
        assert!(
            (resume.left() - restart.right() - th.spacing_sm.value()).abs() < 0.5,
            "{restart:?} {resume:?}"
        );
        let edge = size.x - th.spacing_lg.value();
        assert!((resume.right() - edge).abs() < 1.0, "{resume:?} {edge}");

        let tab = |modifiers| egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        // 포커스가 두 버튼 중 어디에 있는지.
        let focused_button = || {
            let at = ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ctx.read_response(id))
                .map(|response| response.rect.center())?;
            [("restart", restart), ("resume", resume)]
                .into_iter()
                .find_map(|(name, rect)| rect.contains(at).then_some(name))
        };

        // Tab은 목록 위의 컨트롤에서 시작해 두 버튼까지 내려간다.
        let mut order = Vec::new();
        for _ in 0..max_tabs {
            draw(vec![tab(egui::Modifiers::NONE)]);
            draw(Vec::new());
            order.extend(focused_button());
            if order.last() == Some(&"resume") {
                break;
            }
        }
        assert_eq!(order, ["restart", "resume"]);
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });

        // 포커스가 없을 때 Shift+Tab은 마지막 위젯부터 거꾸로 간다.
        let mut order = Vec::new();
        for _ in 0..2 {
            draw(vec![tab(egui::Modifiers::SHIFT)]);
            draw(Vec::new());
            order.extend(focused_button());
        }
        assert_eq!(order, ["resume", "restart"]);
    }

    /// 진행 중인 주제를 열어 Tab으로 `button_key` 버튼에 포커스를 옮기고, 호스트처럼 Enter 이벤트 없이
    /// `confirm`만 넘긴다. `button_key`가 없으면 포커스 없이 넘긴다. 저장된 위치는 2에서 시작한다.
    fn confirm_with_focus_on(button_key: Option<&str>) -> (bool, TutorialRuntime) {
        fn find(shape: &egui::Shape, label: &str, out: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    out.push(text.visual_bounding_rect().center());
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, label, out)),
                _ => {}
            }
        }
        let th = tasty_themes::mocha_fallback();
        let ctx = egui::Context::default();
        let mut tutorial = TutorialRuntime::default();
        let selected = tutorial.popup_selected;
        tutorial.progress[selected].started = true;
        tutorial.progress[selected].resume = 2;
        let max_tabs = tutorial.progress.len() + 8;
        // 닫힘 여부와 버튼 글자의 가운데를 돌려준다.
        let mut draw = |events: Vec<egui::Event>, confirm: bool| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    tutorial_topics_default_size(),
                )),
                focused: true,
                events,
                ..Default::default()
            };
            let mut close = false;
            let mut out = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|ui| {
                    let keys = TopicKeys {
                        confirm,
                        ..Default::default()
                    };
                    close |= draw_topics(ui, &th, &mut tutorial, keys);
                });
            });
            out.textures_delta.clear();
            let mut centers = Vec::new();
            if let Some(key) = button_key {
                out.shapes
                    .iter()
                    .for_each(|clipped| find(&clipped.shape, t(key), &mut centers));
            }
            (close, centers)
        };
        draw(Vec::new(), false);
        if button_key.is_some() {
            let focused = (0..max_tabs).any(|_| {
                let tab = egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                draw(vec![tab], false);
                let (_, centers) = draw(Vec::new(), false);
                assert_eq!(centers.len(), 1, "{button_key:?}: 버튼 글자 수");
                ctx.memory(|memory| memory.focused())
                    .and_then(|id| ctx.read_response(id))
                    .is_some_and(|response| response.rect.contains(centers[0]))
            });
            assert!(focused, "{button_key:?}: Tab이 닿지 않는다");
        }
        let (close, _) = draw(Vec::new(), true);
        (close, tutorial)
    }

    /// 처음부터 버튼에서 Enter를 누르면 저장된 위치를 버리고 처음부터 시작한다.
    #[test]
    fn enter_on_restart_starts_from_the_beginning() {
        let (close, tutorial) = confirm_with_focus_on(Some("tutorial.btn_restart"));
        let selected = tutorial.popup_selected;
        assert_eq!(tutorial.progress[selected].resume, 0);
        assert_eq!(tutorial.pending_start, Some(selected));
        assert!(close);
    }

    /// 이어하기 버튼에서나 버튼에 포커스가 없을 때 Enter를 누르면 저장된 위치에서 시작한다.
    #[test]
    fn enter_elsewhere_keeps_the_saved_step() {
        for button_key in [Some("tutorial.btn_resume"), None] {
            let (close, tutorial) = confirm_with_focus_on(button_key);
            let selected = tutorial.popup_selected;
            assert_eq!(tutorial.progress[selected].resume, 2, "{button_key:?}");
            assert_eq!(tutorial.pending_start, Some(selected), "{button_key:?}");
            assert!(close, "{button_key:?}");
        }
    }

    /// 주제 행 하나만 그리고 `topic_row`의 결과와 행이 차지한 자리를 돌려준다.
    fn draw_one_row(ctx: &egui::Context, events: Vec<egui::Event>) -> (bool, egui::Rect) {
        let th = tasty_themes::mocha_fallback();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                tutorial_topics_default_size(),
            )),
            focused: true,
            events,
            ..Default::default()
        };
        let mut drawn = (false, egui::Rect::NOTHING);
        let mut out = ctx.run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let row = TopicRow {
                        number: 1,
                        title: "T",
                        description: "D",
                        provider: false,
                        selected: false,
                        status: ("New", tasty_ui_widgets::TagVariant::Default),
                    };
                    // 패널의 `min_rect`는 패널 전체라 행만 감싸 자리를 잰다.
                    let row = ui.scope(|ui| topic_row(ui, &th, row));
                    drawn = (row.inner, row.response.rect);
                })
            });
        });
        out.textures_delta.clear();
        drawn
    }

    /// 주제 행은 위아래 키로 고르므로 Tab이 서지 않는다.
    #[test]
    fn a_topic_row_is_not_a_tab_stop() {
        let ctx = egui::Context::default();
        draw_one_row(&ctx, Vec::new());
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // 누른 프레임에 받은 포커스가 다음 프레임에 지워지는 경우도 잡는다.
        for events in [vec![tab], Vec::new()] {
            draw_one_row(&ctx, events);
            assert_eq!(ctx.memory(|memory| memory.focused()), None);
        }
    }

    /// Tab이 서지 않아도 포인터로 누르면 행이 골라진다.
    #[test]
    fn a_topic_row_is_chosen_with_a_click() {
        let ctx = egui::Context::default();
        let (_, row) = draw_one_row(&ctx, Vec::new());
        let pos = row.center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let clicked: Vec<bool> = [egui::Event::PointerMoved(pos), button(true), button(false)]
            .into_iter()
            .map(|event| draw_one_row(&ctx, vec![event]).0)
            .collect();
        assert_eq!(clicked, [false, false, true]);
    }

    /// 푸터는 기본 크기에서도 작은 창에 맞춰 줄인 크기에서도 바닥에 붙는다. 저장 실패 문구는 그 아래에 보인다.
    #[test]
    fn footer_stays_at_the_bottom_at_every_popup_height() {
        /// 글자 가운데와 단추 가운데의 글꼴 차이 허용값.
        const TOLERANCE: f32 = 2.0;
        let th = tasty_themes::mocha_fallback();
        let from_bottom = th.spacing_md.value() + ControlSize::Sm.height(&th) / 2.0;
        for size in [tutorial_topics_default_size(), egui::vec2(478.0, 366.0)] {
            for track in [
                crate::Track::Basic,
                crate::Track::Advanced,
                crate::Track::InDepth,
            ] {
                let y = start_label_center_y(track, size, false);
                assert!(
                    (size.y - from_bottom - y).abs() <= TOLERANCE,
                    "{track:?} {size:?}: 시작 단추 가운데 y {y}"
                );
                let raised = start_label_center_y(track, size, true);
                assert!(
                    raised < y,
                    "{track:?} {size:?}: 저장 실패 문구 자리만큼 올라간다 ({raised} < {y})"
                );
            }
        }
    }

    /// 선택한 주제 행(surface-active 채움)의 테두리가 정본 토큰 색인지 그린 도형으로 본다. 반투명 accent
    /// 테마도 그려, 불투명에서는 같은 값이 되는 고정 알파와 갈리게 한다.
    #[test]
    fn selected_topic_row_border_paints_the_design_token() {
        fn flatten(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
            match shape {
                egui::Shape::Rect(r) => out.push(r.clone()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
                _ => {}
            }
        }
        // 반투명 accent 의 알파. 정본 식은 accent 알파에 비율을 곱한다.
        const TRANSLUCENT_ACCENT_ALPHA: u8 = 128;
        let mut colors = tasty_themes::mocha_fallback_colors();
        colors.blue = colors.blue.with_alpha(TRANSLUCENT_ACCENT_ALPHA);
        let translucent =
            tasty_type_appearance::theme::Theme::with_colors_and_zoom(colors, false, 1.0);
        assert_eq!(translucent.accent_primary().a(), TRANSLUCENT_ACCENT_ALPHA);
        for (name, th) in [
            ("mocha", tasty_themes::mocha_fallback()),
            ("translucent accent", translucent),
        ] {
            let ctx = egui::Context::default();
            let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        topic_row(
                            ui,
                            &th,
                            TopicRow {
                                number: 1,
                                title: "T",
                                description: "D",
                                provider: false,
                                selected: true,
                                status: ("New", tasty_ui_widgets::TagVariant::Default),
                            },
                        );
                    })
                });
            });
            out.textures_delta.clear();
            let mut rects = Vec::new();
            out.shapes
                .iter()
                .for_each(|c| flatten(&c.shape, &mut rects));
            let active = th.surface_active().to_egui();
            let borders: Vec<egui::Color32> = rects
                .iter()
                .filter(|r| r.fill == active && r.stroke.width > 0.0)
                .map(|r| r.stroke.color)
                .collect();
            assert_eq!(
                borders,
                vec![th.tutorial_topic_selected_border().to_egui()],
                "{name}: 선택 행 테두리"
            );
        }
    }
}
