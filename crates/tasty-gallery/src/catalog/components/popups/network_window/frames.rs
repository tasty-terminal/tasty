use super::*;
use NetworkTab::*;

fn one(ui: &mut Ui, th: &Theme, id: &str, sample: &Sample, win: Win<'_>) {
    frame(ui, th, id, |ui| win.draw(ui, th, sample));
}
fn stale() -> Sample {
    let mut s = initial();
    s.budget_down = true;
    s.round();
    s
}
fn budget(cpu: Axis, memory: Axis) -> Sample {
    let mut s = initial();
    s.budgets.insert(
        LAPTOP.into(),
        read(axis(Some(2000), 500, 0), axis(Some(4096), 512, 0)),
    );
    s.budgets.insert(DESK.into(), read(cpu, memory));
    s
}
fn over() -> Sample {
    budget(axis(Some(8000), 7500, 1500), axis(Some(16384), 12288, 6144))
}
pub fn draw_window(ui: &mut Ui, th: &Theme) {
    spec::stage(ui, th, StageVariant::Solo, |ui| live::draw(ui, th));
    frame(ui, th, "network-tools-menu", |ui| {
        let (builtins, index) = tools();
        let items = tools_menu::items(&builtins, tools_menu::PLUGIN);
        let menu = MenuBody::tools(th, &items);
        let size = menu.size(ui.ctx(), th, Vec2::INFINITY);
        kit::frame_card_menu(
            ui,
            th,
            tasty_type_geometry::length::LogicalPx(size.x),
            |ui| {
                kit::menu_body(
                    ui,
                    th,
                    &menu,
                    size,
                    kit::MenuStart {
                        path: &[index],
                        open: 0,
                    },
                )
            },
        );
    });
    let down = hub_down();
    frame(ui, th, "network-window-min-size", |ui| {
        for tab in TABS {
            Win {
                size: Size::Minimum,
                tab,
                ..Win::selected(HUB)
            }
            .draw(ui, th, &down)
        }
    });
    for code in translated_languages() {
        frame(ui, th, &format!("network-window-{code}"), |ui| {
            let base = Win {
                lang: Some(code),
                ..Default::default()
            };
            Win {
                selected: Some(RENDER),
                ..base
            }
            .draw(ui, th, &down);
            Win {
                tab: Nodes,
                selected: Some(HUB),
                ..base
            }
            .draw(ui, th, &down);
            Win {
                tab: Resources,
                ..base
            }
            .draw(ui, th, &stale());
            base.draw(ui, th, &failed());
            let mut hub = initial();
            hub.role = NetworkRole::Hub;
            Win {
                size: Size::Minimum,
                ..base
            }
            .draw(ui, th, &hub);
        });
    }
    frame(ui, th, "network-window-themes", |ui| {
        for t in themes() {
            Win::selected(HUB).draw(ui, &t, &down);
            Win {
                tab: Nodes,
                preview: NetworkPreview {
                    list_focused: true,
                    ..Default::default()
                },
                ..Win::selected(HUB)
            }
            .draw(ui, &t, &down);
            Win {
                tab: Resources,
                ..Default::default()
            }
            .draw(ui, &t, &over());
        }
    });
    spec::meta(
        ui,
        th,
        &[
            (
                "Window size",
                "880 × 560 · minimum 640 × 360 · narrow below 560",
            ),
            (
                "Tabs",
                "Configure → Nodes → Network · pointer, Enter or Space",
            ),
            (
                "Keys",
                "Tab visits the tabs, the body and finally Close. Escape closes a detail first.",
            ),
            (
                "Status",
                "Missing maps (null and undefined) share one Rust value. An empty map and an absent device entry can also be selected.",
            ),
        ],
        &[
            TokenChip::without_color("network-window-width", "opening width"),
            TokenChip::without_color("network-window-height", "opening height"),
            TokenChip::without_color("network-window-min-width", "minimum width"),
            TokenChip::without_color("network-window-min-height", "minimum height"),
            TokenChip::without_color("network-narrow-below", "switch layout"),
        ],
    );
    spec::note(
        ui,
        th,
        "The host opens one independent OS window from Tools, after Remote connections. Opening again brings it forward. Closing leaves a running configuration alone. The specimen simulates these actions.",
    );
    spec::do_(
        ui,
        th,
        "Start a configuration only on request. Keep the selection and the last good graph.",
    );
    spec::dont(
        ui,
        th,
        "Do not change membership, connect to a machine or add a settings tab here.",
    );
}
pub fn draw_header(ui: &mut Ui, th: &Theme) {
    let base = Win {
        size: Size::Header,
        ..Default::default()
    };
    let s = initial();
    frame(ui, th, "network-header", |ui| {
        base.draw(ui, th, &s);
        super::super::plugins_window::installed_frame(ui, th);
    });
    one(
        ui,
        th,
        "network-header-hover",
        &s,
        Win {
            preview: NetworkPreview {
                hover_tab: Some(Nodes),
                ..Default::default()
            },
            ..base
        },
    );
    frame(ui, th, "network-header-focus", |ui| {
        for tab in [Nodes, Configure] {
            Win {
                preview: NetworkPreview {
                    focus_tab: Some(tab),
                    ..Default::default()
                },
                ..base
            }
            .draw(ui, th, &s)
        }
    });
    one(
        ui,
        th,
        "network-header-os-close",
        &s,
        Win {
            os_close: true,
            ..base
        },
    );
    one(
        ui,
        th,
        "network-header-narrow",
        &s,
        Win {
            size: Size::SmallHeader,
            tab: Resources,
            preview: NetworkPreview {
                focus_tab: Some(Resources),
                ..Default::default()
            },
            ..base
        },
    );
    spec::meta(
        ui,
        th,
        &[
            (
                "Header order",
                "Network glyph, title, divider and Plugins segments without counts",
            ),
            (
                "Overflow",
                "Scroll the group to expose the focused tab and ring",
            ),
            ("End", "Omit Close when the OS provides it"),
        ],
        &[
            TokenChip::without_color("network-header-height", "band"),
            TokenChip::without_color("network-header-pad-left", "before glyph"),
            TokenChip::without_color("network-header-pad-right", "after close"),
            TokenChip::new(
                "network-header-glyph",
                "ornament",
                th.network_header_glyph().to_egui(),
            ),
        ],
    );
}
pub fn draw_configure(ui: &mut Ui, th: &Theme) {
    let base = Win::default();
    let mut render = |id: &str, s: &Sample, win: Win<'_>| one(ui, th, id, s, win);
    let s = initial();
    render("network-initial", &s, base);
    let mut run = initial();
    run.configure();
    render("network-configuring", &run, base);
    run.finish();
    let mut configured = run.clone();
    configured.round();
    render("network-configured", &configured, base);
    let failed = failed();
    render("network-configure-failed", &failed, base);
    let attempt = Win {
        view: MapView::Attempt,
        ..Win::selected(HUB)
    };
    render("network-failed-attempt", &failed, attempt);
    let mut hub = initial();
    hub.role = NetworkRole::Hub;
    render("network-not-master", &hub, base);
    render("network-unconfigured", &unconfigured(), base);
    let mut error = initial();
    error.read = NetworkRead::Error(
        "network.toml: line 14: expected a string for the machine address, found a table".into(),
    );
    render("network-read-error", &error, base);
    error.read = NetworkRead::Loading;
    render("network-reading", &error, base);
    let mut down = hub_down();
    render("network-hub-down", &down, Win::selected(RENDER));
    down.down.remove(HUB);
    down.round();
    render("network-hub-recovered", &down, Win::selected(RENDER));
    render("network-first-observation", &run, Win::selected(DESK));
    let mut retry = initial();
    retry.down.insert(DESK.into());
    retry.round();
    render("network-transient-failure", &retry, Win::selected(DESK));
    for (id, status) in [
        ("network-no-status-null", Status::Null),
        ("network-no-status-empty", Status::Empty),
        ("network-no-status-missing", Status::Missing),
    ] {
        render(
            id,
            &s,
            Win {
                status,
                ..Win::selected(HUB)
            },
        );
    }
    render(
        "network-no-status-with-failed-attempt",
        &failed,
        Win {
            status: Status::Null,
            ..Win::selected(HUB)
        },
    );
    render(
        "network-failed-attempt-no-status",
        &failed,
        Win {
            status: Status::Null,
            ..attempt
        },
    );
    render("network-multipath", &multipath(), base);
    render("network-unidentified", &unidentified(), base);
    render("network-cycle", &cycle(), base);
    render("network-link-failed", &failed_link(), Win::selected(RENDER));
    render("network-results", &results(), Win::selected(REJECTED));
    render("network-many", &many(), base);
    render("network-node-selected", &s, Win::selected(DESK));
    render(
        "network-input-invalid",
        &s,
        Win {
            invalid: true,
            preview: NetworkPreview {
                focused_field: Some(0),
                ..Default::default()
            },
            ..base
        },
    );
    frame(ui, th, "network-card-focus", |ui| {
        for selected in [None, Some(HUB)] {
            Win {
                selected,
                preview: NetworkPreview {
                    card_focus: Some(HUB),
                    ..Default::default()
                },
                ..base
            }
            .draw(ui, th, &s)
        }
    });
    spec::meta(
        ui,
        th,
        &[
            ("Inputs", "1–600 s and 64–1024 KiB, starting at 10 and 1024"),
            (
                "Paths",
                "Solid arrow for flow, dashed for another link, cross for a failure",
            ),
            (
                "Keys",
                "One canvas stop. Arrows follow the tree or row. Home and End go to the ends. Enter or Space selects.",
            ),
            (
                "Counts",
                "Cycle through a state. Escape returns from the detail. Below 560 the detail covers the canvas.",
            ),
            (
                "Missing data",
                "network-no-status-null also covers network-no-status-undefined",
            ),
        ],
        &[
            TokenChip::without_color("network-canvas-min-height", "canvas"),
            TokenChip::without_color("network-layer-gap", "depth"),
            TokenChip::new(
                "network-edge-flow",
                "parent",
                th.network_edge_flow().to_egui(),
            ),
            TokenChip::new(
                "network-edge-link",
                "additional",
                th.network_edge_link().to_egui(),
            ),
            TokenChip::new(
                "network-edge-failed",
                "failed link",
                th.network_edge_failed().to_egui(),
            ),
            TokenChip::without_color("network-edge-dash", "dash"),
            TokenChip::without_color("network-edge-dash-gap", "gap"),
        ],
    );
    spec::dont(
        ui,
        th,
        "A failed link alone says nothing about a machine’s response.",
    );
}
pub fn draw_nodes(ui: &mut Ui, th: &Theme) {
    let lost = format!("?{HUB}/nas");
    let win = |id| Win {
        tab: Nodes,
        ..Win::selected(id)
    };
    let down = hub_down();
    one(
        ui,
        th,
        "network-nodes",
        &down,
        Win {
            preview: NetworkPreview {
                list_focused: true,
                ..Default::default()
            },
            ..win(RENDER)
        },
    );
    one(
        ui,
        th,
        "network-nodes-no-status",
        &initial(),
        Win {
            status: Status::Null,
            ..win(HUB)
        },
    );
    one(
        ui,
        th,
        "network-nodes-unidentified",
        &unidentified(),
        win(&lost),
    );
    one(ui, th, "network-nodes-results", &results(), win(REJECTED));
    one(ui, th, "network-nodes-long-names", &long(), win(LAPTOP));
    frame(ui, th, "network-nodes-narrow", |ui| {
        ui.horizontal_wrapped(|ui| {
            for drilled in [false, true] {
                Win {
                    size: Size::Narrow,
                    drilled,
                    ..win(RENDER)
                }
                .draw(ui, th, &down)
            }
        })
        .inner
    });
    spec::meta(
        ui,
        th,
        &[
            (
                "Order",
                "Depth, first name and identity. Up, Down, Home and End move the selection without wrapping.",
            ),
            (
                "Below 560",
                "Enter opens the machine. Back or Escape returns to the selected row.",
            ),
        ],
        &[
            TokenChip::without_color("network-list-width", "list"),
            TokenChip::new(
                "network-list-focus-ring",
                "key focus",
                th.network_list_focus_ring().to_egui(),
            ),
            TokenChip::new(
                "network-list-focus-ring-hover",
                "hover and focus",
                th.network_list_focus_ring_hover().to_egui(),
            ),
        ],
    );
}
pub fn draw_resources(ui: &mut Ui, th: &Theme) {
    let base = Win {
        tab: Resources,
        ..Default::default()
    };
    one(
        ui,
        th,
        "network-resources",
        &initial(),
        Win {
            selected: Some(DESK),
            ..base
        },
    );
    let mut partial = initial();
    partial
        .budgets
        .insert(RENDER.into(), BudgetRead::Loading(None));
    let mut refreshing = budget(axis(Some(8000), 2000, 1000), axis(Some(16384), 4096, 2048));
    refreshing.budgets.insert(
        DESK.into(),
        BudgetRead::Loading(refreshing.budgets[DESK].values().cloned()),
    );
    for (id, s) in [
        (
            "network-resources-unlimited",
            budget(axis(None, 2000, 1000), axis(Some(16384), 4096, 2048)),
        ),
        (
            "network-resources-zero-budget",
            budget(axis(Some(0), 1000, 0), axis(Some(0), 0, 0)),
        ),
        ("network-resources-over", over()),
        ("network-resources-partial-failure", partial),
        ("network-resources-stale", stale()),
        ("network-resources-refreshing", refreshing),
        ("network-resources-unidentified", unidentified()),
    ] {
        one(ui, th, id, &s, base)
    }
    one(
        ui,
        th,
        "network-resources-narrow",
        &stale(),
        Win {
            size: Size::Narrow,
            ..base
        },
    );
    spec::meta(
        ui,
        th,
        &[
            (
                "Amounts",
                "Approved reservations + direct sessions, once per device ID",
            ),
            ("Units", "1000 millicores per core · 1024 MiB per GiB"),
            (
                "Reading again",
                "Keep earlier values muted with the time of the read. Other rows update independently.",
            ),
        ],
        &[
            TokenChip::new(
                "network-bar-over",
                "budget exceeded",
                th.network_bar_over().to_egui(),
            ),
            TokenChip::without_color("network-axis-label-min-width", "stacked label"),
        ],
    );
    spec::dont(
        ui,
        th,
        "Do not draw a ratio for an unlimited or zero budget. These figures do not measure OS utilization.",
    );
}
