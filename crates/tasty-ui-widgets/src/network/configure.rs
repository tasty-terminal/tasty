use super::*;
use crate::{ButtonVariant, Input};

pub(super) fn show(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    narrow: bool,
    out: &mut NetworkWindowOutput,
) {
    let height = ui.available_height();
    scroll("configure").show(ui, |ui| {
        let end = ui.cursor().top() + height;
        ui.spacing_mut().item_spacing.y = 0.;
        let form = padded(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = t.spacing_md.value();
            fields(ui, t, v, s, out);
        });
        rule(ui, t, form.response.rect.bottom());
        if let Some(a) = v.attempt {
            alert(ui, t, v, s, a, out);
        }
        if s.view == MapView::Current && v.graph.at.is_some() {
            counts(ui, t, v, s, out)
        }
        graph::show(ui, t, v, s, narrow, out, end);
        s.submitted = out.configure.is_some();
        if s.submitted {
            s.view = MapView::Current;
        }
        s.running = v.running.is_some();
    });
}
fn fields(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    out: &mut NetworkWindowOutput,
) {
    let c = v.copy;
    let running = v.running.is_some();
    let hold = ui.scope_id().with("running");
    let restore = s.running && !running && ui.memory(|m| m.has_focus(hold));
    let enter = ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    });
    let mut submit = false;
    let labels = [c.timeout_label, c.limit_label];
    let ranges = [c.timeout_range, c.limit_range];
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(t.font_size_caption.value()),
                Color32::PLACEHOLDER,
            )
            .size()
            .x
    };
    let mut widths = [0.; 3];
    for i in 0..2 {
        let unit = if i == 0 {
            c.timeout_unit
        } else {
            "KiB = 1 MiB"
        };
        widths[i] = measure(labels[i]).max(measure(ranges[i])).max(
            t.number_field_min_width().value()
                + t.number_field_unit_gap().value()
                + measure(unit)
                + t.spacing_sm.value(),
        );
    }
    let button = Button::new(c.configure_button).variant(ButtonVariant::Primary);
    widths[2] = (button.desired_width(ui, t) + t.help_hint_gap() + t.icon_glyph_size_md)
        .value()
        .max(measure(c.this_role) + crate::tag_width(ui, t, c.role(v.role)) + t.spacing_sm.value());
    let gap = t.spacing_xl;
    let mut start = 0;
    while start < 3 {
        let mut end = start + 1;
        let mut w = widths[start];
        while end < 3 && w + gap.value() + widths[end] <= ui.available_width() {
            w += gap.value() + widths[end];
            end += 1
        }
        columns(ui, &widths[start..end], gap, |ui, j| {
            ui.spacing_mut().item_spacing.y = t.spacing_xs.value();
            let i = j + start;
            if i < 2 {
                let text = &mut s.fields[i];
                ui.label(caption(t, labels[i]));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.number_field_unit_gap().value();
                    let id = ui.scope_id().with(("number", i));
                    let focused = ui.memory(|m| m.has_focus(id));
                    let r = Input::new()
                        .id(id)
                        .mono(true)
                        .align(Align::Max)
                        .width(t.number_field_min_width().value())
                        .enabled(!running)
                        .invalid(!running && field_value(LIMITS[i], text).is_none())
                        .focus_look(v.preview.focused_field == Some(i))
                        .show(ui, t, text);
                    digits_only(text);
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::TextInput,
                            !running,
                            format!("{} · {}", labels[i], ranges[i]),
                        )
                    });
                    out.fields.push(r.rect);
                    if enter && (focused || r.lost_focus() || r.has_focus()) {
                        submit = true
                    }
                    let unit = if i == 0 {
                        c.timeout_unit
                    } else if text == "1024" {
                        "KiB = 1 MiB"
                    } else {
                        "KiB"
                    };
                    crate::number_field_unit(ui, t, unit, true, !running);
                });
                let bad = !running && field_value(LIMITS[i], text).is_none();
                ui.label(
                    caption(t, ranges[i]).color(
                        if bad {
                            t.accent_danger_raised()
                        } else {
                            t.text_muted()
                        }
                        .to_egui(),
                    ),
                );
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.spacing_xs.value();
                    ui.label(caption(t, c.this_role));
                    tag(ui, t, c.role(v.role), TagVariant::Default, false);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.help_hint_gap().value();
                    let r = Button::new(c.configure_button)
                        .variant(ButtonVariant::Primary)
                        .request_focus(restore)
                        .enabled(!running && ConfigureRequest::from_fields(&s.fields).is_some())
                        .show(ui, t);
                    out.configure_rect = Some(r.rect);
                    submit |= r.clicked();
                    HelpHint::new(c.configure_hint).show(ui, t);
                });
            }
        });
        start = end;
    }
    if submit && !running {
        out.configure = ConfigureRequest::from_fields(&s.fields);
    }
    let status = ui
        .horizontal_wrapped(|ui| {
            let text = if let Some(id) = v.running {
                spinner(ui, t, v.preview.still);
                c.format(c.configuring, &[id])
            } else if let Some(at) = &v.graph.at {
                ui.add(tasty_icons::CHECK.image(
                    t.icon_glyph_size_sm.value(),
                    t.accent_success_raised().to_egui(),
                ));
                format!(
                    "{} · {}",
                    c.format(c.last_configured, &[at]),
                    v.graph.config_id.as_deref().unwrap_or(c.not_provided)
                )
            } else {
                format!("{} · {}", c.never_configured, c.never_body)
            };
            ui.label(caption(t, text).color(t.text_secondary().to_egui()));
        })
        .response;
    if running {
        let r = ui.interact(status.rect, hold, Sense::FOCUSABLE);
        if s.submitted {
            r.request_focus()
        }
    }
}
fn alert(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    a: &FailedAttempt,
    out: &mut NetworkWindowOutput,
) {
    let c = v.copy;
    let attempt = s.view == MapView::Attempt;
    let turn = std::mem::take(&mut s.turn);
    let frame = egui::Frame::NONE
        .fill(t.bg_sidebar().to_egui())
        .inner_margin(crate::margin_sym(t.spacing_lg, t.spacing_sm))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = t.spacing_xs.value();
            let label = if attempt {
                c.back_to_current
            } else {
                c.view_attempt
            };
            let controls = Button::new(label)
                .size(ControlSize::Sm)
                .desired_width(ui, t)
                + if attempt {
                    Px(0.)
                } else {
                    Button::new(c.retry)
                        .size(ControlSize::Sm)
                        .desired_width(ui, t)
                        + t.spacing_sm
                };
            let wide = ui.available_width()
                >= (controls + t.network_alert_text_basis() + t.spacing_sm).value();
            let words = |ui: &mut Ui| {
                if attempt {
                    ui.label(caption(t, c.format(c.attempt_banner, &[&a.id])));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            tasty_icons::ALERT_CIRCLE
                                .image(t.icon_glyph_size_md.value(), t.accent_danger().to_egui()),
                        );
                        // 시작이 거절되면 ID가 없고, 지도 없이 실패하면 구성 시각이 없다.
                        let mut title = if a.id.is_empty() {
                            a.reason.clone()
                        } else {
                            c.format(c.attempt_failed, &[&a.id])
                        };
                        if !a.at.is_empty() {
                            title.push_str(" · ");
                            title.push_str(&a.at);
                        }
                        ui.label(title);
                    });
                    if !a.id.is_empty() {
                        ui.label(caption(t, &a.reason));
                    }
                    ui.label(caption(t, c.attempt_kept));
                }
            };
            let mut actions = |ui: &mut Ui| {
                ui.horizontal_wrapped(|ui| {
                    if a.graph.is_some() {
                        let r = Button::new(label)
                            .size(ControlSize::Sm)
                            .variant(if attempt {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .request_focus(turn)
                            .show(ui, t);
                        out.turn_rect = Some(r.rect);
                        if r.clicked() {
                            s.view = if attempt {
                                MapView::Current
                            } else {
                                MapView::Attempt
                            };
                            s.turn = true;
                        }
                    }
                    if !attempt {
                        let req = ConfigureRequest::from_fields(&s.fields)
                            .filter(|_| v.running.is_none());
                        let r = Button::new(c.retry)
                            .size(ControlSize::Sm)
                            .enabled(req.is_some())
                            .show(ui, t);
                        out.retry_rect = Some(r.rect);
                        if r.clicked() {
                            out.configure = req;
                        }
                    }
                });
            };
            if wide {
                columns(
                    ui,
                    &[
                        ui.available_width() - controls.value() - t.spacing_sm.value(),
                        controls.value(),
                    ],
                    t.spacing_sm,
                    |ui, i| if i == 0 { words(ui) } else { actions(ui) },
                );
            } else {
                words(ui);
                actions(ui)
            }
        });
    rule(ui, t, frame.response.rect.bottom());
}
fn counts(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    out: &mut NetworkWindowOutput,
) {
    let list = machines(v.graph);
    let c = v.copy;
    let frame = egui::Frame::NONE
        .inner_margin(crate::margin_sym(t.spacing_lg, t.spacing_sm))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::splat(t.spacing_sm.value());
                for (kind, ids) in tally(&list, v.reach) {
                    if ids.is_empty()
                        && !matches!(kind, ReachKind::Ok | ReachKind::Silent | ReachKind::Blocked)
                    {
                        continue;
                    }
                    let label = c.reach(kind);
                    let text = format!("{label} {}", ids.len());
                    if ids.is_empty() {
                        tag(ui, t, &text, TagVariant::Default, false);
                        continue;
                    }
                    let r = egui::Frame::NONE
                        .inner_margin(crate::margin_sym(t.tag_padding_x(), t.border_width))
                        .fill(t.tag_bg().to_egui())
                        .stroke(Stroke::new(
                            t.border_width.value(),
                            t.tag_border().to_egui(),
                        ))
                        .corner_radius(t.corner_radius_sm.value())
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = t.spacing_xs.value();
                                reach_mark(ui, t, kind, MarkGround::Raised);
                                ui.label(caption(t, &text).color(t.tag_fg().to_egui()));
                            });
                        })
                        .response;
                    let resp = ui.interact(r.rect, ui.scope_id().with(kind), Sense::click());
                    let hint = c.format(c.find, &[label]);
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("{hint} · {}", ids.len()),
                        )
                    });
                    out.counts.push((kind, r.rect));
                    if resp.clicked() {
                        let i = s
                            .selected
                            .as_ref()
                            .and_then(|k| ids.iter().position(|id| id == k))
                            .map_or(0, |i| (i + 1) % ids.len());
                        // 이미 상세가 열려 있어도 좁은 창의 다음 찾기는 닫기로 포커스를 옮긴다.
                        s.covered = false;
                        s.selected = Some(ids[i].into());
                        s.current.reveal_node(ids[i]);
                        resp.request_focus();
                    }
                    if resp.has_focus()
                        || resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape))
                    {
                        crate::paint_control_ring(
                            ui.painter(),
                            t,
                            r.rect,
                            t.corner_radius_sm.value(),
                            crate::control_ring_gap(t),
                            t.border_focus().to_egui(),
                        );
                        if s.selected.is_some() && key(ui, Key::Escape) {
                            s.selected = None;
                            resp.request_focus()
                        }
                    }
                    resp.on_hover_text(hint)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                }
            });
        });
    rule(ui, t, frame.response.rect.bottom());
}
