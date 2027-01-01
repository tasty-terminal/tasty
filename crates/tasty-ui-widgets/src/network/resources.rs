use super::*;
pub(super) fn show(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    narrow: bool,
) {
    let list = machines(v.graph);
    let c = v.copy;
    let changed = s.last_resource != s.selected;
    s.last_resource = s.selected.clone();
    scroll("budgets").show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        padded(ui, t, |ui| {
            ui.label(caption(t, c.resources_caption));
        });
        let gap = t.spacing_xl;
        let col = (ui.available_width() - 2. * (gap + t.spacing_lg).value()) / 3.;
        if !narrow {
            egui::Frame::NONE
                .fill(t.bg_sidebar().to_egui())
                .inner_margin(crate::margin_sym(t.spacing_lg, t.spacing_sm))
                .show(ui, |ui| {
                    columns(ui, &[col; 3], gap, |ui, i| {
                        ui.label(caption(t, [c.col_machine, c.col_cpu, c.col_memory][i]));
                    });
                });
        }
        let mut omitted = 0;
        for m in &list {
            let Some(id) = m.id.as_deref() else {
                omitted += 1;
                continue;
            };
            let b = v.budgets.get(id);
            let state = budget_state(b);
            let values = b.and_then(BudgetRead::values);
            let row = padded(ui, t, |ui| {
                ui.spacing_mut().item_spacing.y = t.spacing_xs.value();
                let name = |ui: &mut Ui| {
                    let j = judge(m, v.reach);
                    let status = c.status(&list, j);
                    ui.horizontal(|ui| {
                        let r = reach_mark(ui, t, j.kind, MarkGround::Base);
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Image, true, &status)
                        });
                        r.on_hover_text(&status);
                        let name = c.name(m);
                        ui.add(egui::Label::new(&name).truncate())
                            .on_hover_text(format!("{name} · {status}"));
                    });
                };
                let reading = |ui: &mut Ui| {
                    ui.horizontal_wrapped(|ui| {
                        spinner(ui, t, v.preview.still);
                        ui.label(caption(t, c.budget_reading));
                    });
                };
                let note = |ui: &mut Ui| {
                    if let Some(data) = values {
                        ui.label(caption(t, c.format(c.budget_stale, &[&data.at])));
                    }
                    if let Some(BudgetRead::Failed { reason, .. }) = b {
                        ui.label(caption(t, c.budget_failed).color(t.text_secondary().to_egui()));
                        ui.label(caption(t, reason));
                    } else {
                        reading(ui)
                    }
                };
                let old = matches!(state, BudgetState::Refreshing | BudgetState::Stale);
                if narrow {
                    name(ui);
                    if let Some(data) = values {
                        for (label, axis, a) in [
                            (c.col_cpu, Resource::Cpu, data.cpu),
                            (c.col_memory, Resource::Memory, data.memory),
                        ] {
                            let w = t.network_axis_label_min_width().value();
                            columns(
                                ui,
                                &[w, ui.available_width() - w - t.spacing_sm.value()],
                                t.spacing_sm,
                                |ui, i| {
                                    if i == 0 {
                                        ui.label(caption(t, label));
                                    } else {
                                        cell(ui, t, c, axis, a, old)
                                    }
                                },
                            );
                        }
                    }
                    if state != BudgetState::Ok {
                        note(ui)
                    }
                } else if let Some(data) = values {
                    columns(ui, &[col; 3], gap, |ui, i| match i {
                        0 => name(ui),
                        1 => cell(ui, t, c, Resource::Cpu, data.cpu, old),
                        _ => cell(ui, t, c, Resource::Memory, data.memory, old),
                    });
                    if old {
                        columns(ui, &[col, col * 2. + gap.value()], gap, |ui, i| {
                            if i == 1 {
                                note(ui)
                            }
                        });
                    }
                } else {
                    columns(ui, &[col, col * 2. + gap.value()], gap, |ui, i| {
                        if i == 0 { name(ui) } else { note(ui) }
                    });
                }
            })
            .response
            .rect;
            rule(ui, t, row.bottom());
            if s.selected.as_deref() == Some(id) {
                ui.painter().rect_filled(
                    row.with_max_x(row.left() + t.selection_edge_width.value()),
                    0.,
                    t.accent_primary().to_egui(),
                );
                if changed {
                    ui.scroll_to_rect(row, None);
                }
            }
        }
        if omitted > 0 {
            padded(ui, t, |ui| {
                ui.label(caption(
                    t,
                    c.format(
                        if omitted == 1 {
                            c.omitted_one
                        } else {
                            c.omitted
                        },
                        &[&omitted.to_string()],
                    ),
                ));
            });
        }
    });
}
fn cell(ui: &mut Ui, t: &Theme, c: NetworkWindowCopy<'_>, axis: Resource, a: Axis, old: bool) {
    let u = axis_use(axis, a);
    let cores = |v: &str, one| c.format(if one { c.cores_one } else { c.cores }, &[v]);
    let part = |v: &str| {
        if axis == Resource::Cpu {
            cores(v, v == "1")
        } else {
            v.to_owned()
        }
    };
    let amount = match u.unit {
        Some("cores") => cores(&u.amount, u.one),
        Some(unit) => format!("{} {unit}", u.amount),
        None => u.amount,
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = t.spacing_xs.value();
        ui.label(
            RichText::new(amount)
                .monospace()
                .size(t.font_size_body.value())
                .color(
                    if old {
                        t.text_muted()
                    } else {
                        t.text_primary()
                    }
                    .to_egui(),
                ),
        );
        if u.budget.is_none() {
            ui.label(caption(t, c.no_limit));
        }
        if let Some(extra) = u.over.as_ref() {
            ui.label(
                caption(t, c.format(c.over, &[extra])).color(
                    if old {
                        t.text_muted()
                    } else {
                        t.accent_danger_raised()
                    }
                    .to_egui(),
                ),
            );
        }
        HelpHint::new(&c.format(c.breakdown, &[&part(&u.reserved), &part(&u.direct)])).show(ui, t);
    });
    if let Some(ratio) = u.ratio {
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), t.progress_height().value()),
            Sense::hover(),
        );
        let radius = t.progress_radius().value();
        ui.painter()
            .rect_filled(r, radius, t.progress_track_bg().to_egui());
        let color = if old {
            t.border_control()
        } else if u.over.is_some() {
            t.network_bar_over()
        } else {
            t.progress_fill_bg()
        };
        if ratio > 0. {
            ui.painter().rect_filled(
                r.with_max_x(r.left() + r.width() * ratio),
                radius,
                color.to_egui(),
            );
        }
    }
}
