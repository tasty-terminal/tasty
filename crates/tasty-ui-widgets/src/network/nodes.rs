use super::*;
use crate::{DrillDown, DrillDownView, ListCtrl, ListCtrlFocusRing, ListCtrlItem};

pub(super) fn show(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    narrow: bool,
    out: &mut NetworkWindowOutput,
) {
    let list = machines(v.graph);
    if list.is_empty() {
        return;
    }
    let area = ui.max_rect();
    let mut selected = list
        .iter()
        .position(|n| Some(&n.key) == s.selected.as_ref())
        .unwrap_or(0);
    let jump = std::mem::take(&mut s.jump);
    let detail = narrow && s.drilled;
    if !detail {
        let slot = if narrow {
            area
        } else {
            area.with_max_x(area.left() + t.network_list_width().value())
        };
        let mut u = child(ui, slot, "machines");
        u.painter().rect_filled(slot, 0., t.bg_sidebar().to_egui());
        let before = selected;
        let open = listing(&mut u, t, v, &list, &mut selected, narrow, jump);
        if open || selected != before {
            s.selected = Some(list[selected].key.clone())
        }
        if narrow {
            if open {
                s.drilled = true;
                s.jump = true;
            }
            return;
        }
        ui.painter().vline(
            slot.right(),
            slot.y_range(),
            Stroke::new(t.border_width.value(), t.separator.to_egui_premultiplied()),
        );
    }
    let n = &list[selected];
    let c = v.copy;
    let mut go = false;
    let mut content = |ui: &mut Ui, t: &Theme| {
        padded(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(c.name(n))
                        .size(t.font_size_max.value())
                        .strong(),
                );
                if let Some(role) = n.role {
                    tag(ui, t, c.role(role), TagVariant::Default, false);
                }
                if n.id.is_none() {
                    tag(ui, t, c.unidentified, TagVariant::Default, false);
                }
                let r = Button::new(c.view_in_graph)
                    .size(ControlSize::Sm)
                    .show(ui, t);
                out.jump_rect = Some(r.rect);
                go = r.clicked();
            });
            facts(ui, t, v, &list, n, None, out);
            let links = v
                .graph
                .links
                .iter()
                .filter(|l| l.from == n.key || link_target(l) == n.key);
            for (i, l) in links.enumerate() {
                if i == 0 {
                    crate::drawer_section(ui, t, c.field_links);
                }
                let dest = if l.from == n.key {
                    c.format(c.link_to, &[&c.by_key(&list, &link_target(l))])
                } else {
                    c.format(c.link_from, &[&c.by_key(&list, &l.from)])
                };
                let (icon, ink, result) = match l.result {
                    LinkResult::Reached => {
                        (tasty_icons::CHECK, t.accent_success_raised(), c.link_ok)
                    }
                    LinkResult::AlreadyVisited => (
                        tasty_icons::LINK,
                        t.text_secondary(),
                        c.state_already_visited,
                    ),
                    LinkResult::Failed(k) => (tasty_icons::CLOSE, t.accent_danger(), c.result(k)),
                };
                let side = t.icon_glyph_size_sm.value();
                columns(
                    ui,
                    &[side, ui.available_width() - side - t.spacing_sm.value()],
                    t.spacing_sm,
                    |ui, i| {
                        if i == 0 {
                            ui.add(icon.image(side, ink.to_egui()));
                        } else {
                            value(ui, t, &format!("{dest} · {} · {result}", l.machine), false);
                            if let Some(d) = &l.detail {
                                ui.label(caption(t, d));
                            }
                        }
                    },
                );
            }
        });
    };
    if detail {
        let back = DrillDown::new("network")
            .view(DrillDownView::Detail)
            .title(&c.name(n))
            .back_label(c.back_to_list)
            .focus_back(jump)
            .show(ui, t, |_, _| {}, content, None);
        if back.back_clicked || key(ui, Key::Escape) {
            s.drilled = false;
            s.jump = true;
        }
    } else {
        let mut u = child(
            ui,
            area.with_min_x(area.left() + t.network_list_width().value() + t.border_width.value()),
            "facts",
        );
        scroll("details").show(&mut u, |ui| content(ui, t));
    }
    if go {
        s.selected = Some(n.key.clone());
        s.tab = NetworkTab::Configure;
        s.view = MapView::Current;
        s.jump = true;
    }
}
fn listing(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    list: &[Machine],
    selected: &mut usize,
    narrow: bool,
    jump: bool,
) -> bool {
    let c = v.copy;
    let stop = ui.interact(ui.max_rect(), ui.scope_id().with("list"), Sense::FOCUSABLE);
    if jump {
        stop.request_focus()
    }
    let before = *selected;
    let mut open = false;
    if stop.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                stop.id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let last = list.len() - 1;
        if key(ui, Key::ArrowDown) {
            *selected = (*selected + 1).min(last)
        }
        if key(ui, Key::ArrowUp) {
            *selected = selected.saturating_sub(1)
        }
        if key(ui, Key::Home) {
            *selected = 0
        }
        if key(ui, Key::End) {
            *selected = last
        }
        open = key(ui, Key::Enter) || key(ui, Key::Space);
    }
    let rows: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let j = judge(n, v.reach);
            let role = if n.id.is_none() {
                Some(c.unidentified)
            } else {
                n.role.map(|r| c.role(r))
            };
            let status = c.status(list, j);
            let desc = role.map_or_else(|| status.clone(), |r| format!("{r} · {status}"));
            let g = if i == *selected {
                MarkGround::Active
            } else {
                MarkGround::Base
            };
            let icon = move |u: &mut Ui, r: Rect, _: Color32| {
                marks::paint(
                    u,
                    Rect::from_center_size(
                        r.center(),
                        egui::Vec2::splat(t.icon_glyph_size_sm.value()),
                    ),
                    t,
                    j.kind,
                    g,
                );
            };
            (c.name(n), desc, icon)
        })
        .collect();
    let items = rows
        .iter()
        .map(|(name, desc, icon)| ListCtrlItem::new(name).description(desc).icon(icon))
        .collect::<Vec<_>>();
    stop.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::ListBox,
            true,
            format!(
                "{} · {} · {}",
                c.list_label, rows[*selected].0, rows[*selected].1
            ),
        )
    });
    let ring = (stop.has_focus() || v.preview.list_focused).then(|| ListCtrlFocusRing {
        rest: t.network_list_focus_ring().to_egui(),
        hovered: t.network_list_focus_ring_hover().to_egui(),
    });
    let width = ui.available_width();
    scroll("rows").show(ui, |ui| {
        let top = ui.cursor().top();
        let drawn = ListCtrl::new()
            .chevron(narrow)
            .width(width)
            .single_stop(ring)
            .show(ui, t, &items, Some(*selected));
        if let Some(r) = drawn.selected_rect {
            if jump || before != *selected {
                ui.scroll_to_rect(r, None)
            }
            if let Some(p) = ui
                .ctx()
                .pointer_hover_pos()
                .filter(|p| ui.clip_rect().contains(*p) && p.y >= top)
                && let Some(row) = rows.get(((p.y - top) / r.height()) as usize)
            {
                stop.clone().on_hover_text(format!("{} · {}", row.0, row.1));
            }
        }
        if let Some(i) = drawn.clicked {
            stop.request_focus();
            *selected = i;
            open = true;
        }
    });
    open
}
fn value(ui: &mut Ui, t: &Theme, text: &str, mono: bool) {
    crate::selectable_text(
        ui,
        text,
        t.text_secondary().to_egui(),
        t.font_size_caption,
        mono,
        false,
        crate::TextWrap::Wrap,
    );
}
pub(super) fn facts(
    ui: &mut Ui,
    t: &Theme,
    v: NetworkWindow<'_>,
    list: &[Machine],
    n: &Machine,
    drawer: Option<MapView>,
    out: &mut NetworkWindowOutput,
) {
    let c = v.copy;
    let none = c.not_provided;
    let view = drawer.unwrap_or_default();
    let graph = if view == MapView::Attempt {
        v.attempt.and_then(|a| a.graph.as_ref()).unwrap_or(v.graph)
    } else {
        v.graph
    };
    let gap = if drawer.is_some() {
        t.spacing_sm
    } else {
        t.spacing_lg
    };
    let w = ui.available_width() - gap.value();
    let label = if drawer.is_some() {
        (w * 0.4).min(t.network_detail_label_max_width().value())
    } else {
        w * 0.4
    };
    let mut fact = |k: &str, body: &mut dyn FnMut(&mut Ui)| {
        columns(ui, &[label, w - label], gap, |ui, i| {
            if i == 0 {
                ui.label(caption(t, k));
            } else {
                body(ui)
            }
        });
    };
    let path = path_to(list, &n.key).map(|p| {
        p.into_iter()
            .map(|id| c.by_key(list, id))
            .collect::<Vec<_>>()
            .join(" → ")
    });
    if drawer.is_some() {
        fact(c.field_role, &mut |ui| {
            value(ui, t, n.role.map(|r| c.role(r)).unwrap_or(none), false)
        });
        fact(c.field_path, &mut |ui| {
            value(ui, t, path.as_deref().unwrap_or(none), false)
        });
    }
    let j = judge_on(view, n, v.reach);
    fact(c.field_reach, &mut |ui| {
        if let Some(j) = j {
            ui.horizontal_wrapped(|ui| {
                reach_mark(ui, t, j.kind, MarkGround::Base);
                ui.label(caption(t, c.status(list, j)));
            });
        } else {
            value(ui, t, c.reach_none, false)
        }
    });
    if let Some(r) = j.and_then(|j| j.observation) {
        let via = n.depth.is_some_and(|d| d > 1);
        fact(c.field_last_success, &mut |ui| {
            value(
                ui,
                t,
                if via {
                    c.via_hub_no_time
                } else {
                    r.last.as_deref().unwrap_or(none)
                },
                !via && r.last.is_some(),
            )
        });
        if let Some(since) = &r.since {
            fact(c.field_failing_since, &mut |ui| value(ui, t, since, true));
            fact(c.field_reason, &mut |ui| {
                value(ui, t, r.reason.as_deref().unwrap_or(none), false)
            });
        }
    }
    fact(c.field_config, &mut |ui| {
        ui.horizontal_wrapped(|ui| {
            use NodeConfigState::*;
            let words = c.result(n.state);
            if crate::tag_width(ui, t, words) > ui.available_width() {
                ui.label(caption(t, words));
            } else {
                tag(
                    ui,
                    t,
                    words,
                    if n.state == Connected {
                        TagVariant::Default
                    } else {
                        TagVariant::Warning
                    },
                    false,
                );
            }
            if matches!(n.state, Rejected | Left | NoMembership) {
                HelpHint::new(c.state_can_change).show(ui, t);
            }
        });
    });
    let details = graph
        .links
        .iter()
        .filter(|l| link_target(l) == n.key)
        .filter_map(|l| l.detail.as_deref())
        .collect::<Vec<_>>();
    if !details.is_empty() {
        fact(c.field_config_detail, &mut |ui| {
            value(ui, t, &details.join("\n"), false)
        })
    }
    if drawer.is_none() {
        fact(c.field_path, &mut |ui| {
            value(ui, t, path.as_deref().unwrap_or(none), false)
        });
        fact(c.field_parent, &mut |ui| {
            value(
                ui,
                t,
                n.parent
                    .as_ref()
                    .map(|id| c.by_key(list, id))
                    .as_deref()
                    .unwrap_or(none),
                false,
            )
        });
        fact(c.field_depth, &mut |ui| {
            value(
                ui,
                t,
                n.depth.map(|d| d.to_string()).as_deref().unwrap_or(none),
                true,
            )
        });
    }
    fact(c.field_device_id, &mut |ui| {
        value(ui, t, n.id.as_deref().unwrap_or(none), n.id.is_some());
        if drawer.is_none()
            && let Some(id) = &n.id
        {
            let r = IconButton::new()
                .size(ControlSize::Sm)
                .show(ui, t, &|u, r, col| {
                    tasty_icons::COPY.image(r.width(), col).paint_at(u, r)
                });
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, c.copy_id));
            if r.on_hover_text(c.copy_id).clicked() {
                out.copy_id = Some(id.clone());
            }
        }
    });
    fact(c.field_names, &mut |ui| {
        if n.names.is_empty() {
            value(ui, t, none, false)
        }
        for a in &n.names {
            value(
                ui,
                t,
                &c.format(c.name_on, &[&a.machine, &c.by_key(list, &a.hub)]),
                false,
            )
        }
    });
    if drawer.is_none() {
        fact(c.field_version, &mut |ui| {
            value(ui, t, n.version.as_deref().unwrap_or(none), true)
        });
        fact(c.field_labels, &mut |ui| {
            if n.labels.is_empty() {
                value(
                    ui,
                    t,
                    if n.version.is_some() {
                        c.no_labels
                    } else {
                        none
                    },
                    false,
                )
            }
            ui.horizontal_wrapped(|ui| {
                for label in &n.labels {
                    if crate::tag_mono_width(ui, t, label) > ui.max_rect().width() {
                        ui.label(caption(t, label));
                    } else {
                        crate::tag_mono(ui, t, label, TagVariant::Default, false);
                    }
                }
            });
        });
    }
}
