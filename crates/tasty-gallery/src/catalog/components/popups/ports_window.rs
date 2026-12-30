//! tasty-page의 ports-window.jsx와 같은 입력을 본체 공용 위젯에 준다.
use super::super::chrome::window_tab_focus::{self, FocusLook};
use super::port_scanner::{self, PortRow};
use crate::catalog::{
    icons,
    spec::{self, StageVariant},
    widgets::dialog as kit,
};
use crate::i18n::{t_lang, t_lang_fill};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, CenterState, FavoriteNote, FavoriteStatus, PortFavoriteRow,
    PortsFavorites, PortsTabs,
};

const PORTS: &[PortRow] = &[
    PortRow {
        port: "22",
        proto: "tcp",
        addr: "0.0.0.0",
        proc: "sshd",
        pid: "712",
        state: "LISTEN",
        ws: "",
        tab: "",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "3000",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "node",
        pid: "48213",
        state: "LISTEN",
        ws: "Project A",
        tab: "server",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "5173",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "vite",
        pid: "48990",
        state: "LISTEN",
        ws: "Project A",
        tab: "dev",
        selected: false,
        favorited: true,
    },
    PortRow {
        port: "5432",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "postgres",
        pid: "1192",
        state: "LISTEN",
        ws: "",
        tab: "",
        selected: false,
        favorited: true,
    },
    PortRow {
        port: "6379",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "redis-server",
        pid: "1456",
        state: "LISTEN",
        ws: "",
        tab: "",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "8080",
        proto: "tcp",
        addr: "0.0.0.0",
        proc: "tasty-agent",
        pid: "50321",
        state: "LISTEN",
        ws: "Project B",
        tab: "agent",
        selected: false,
        favorited: true,
    },
    PortRow {
        port: "8443",
        proto: "tcp6",
        addr: "::",
        proc: "tasty-agent",
        pid: "50321",
        state: "LISTEN",
        ws: "Project B",
        tab: "agent",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "9229",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "node",
        pid: "48213",
        state: "CLOSE_WAIT",
        ws: "Project A",
        tab: "server",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "11434",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "ollama",
        pid: "3920",
        state: "LISTEN",
        ws: "",
        tab: "",
        selected: false,
        favorited: false,
    },
    PortRow {
        port: "50051",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "tasty-host",
        pid: "50019",
        state: "LISTEN",
        ws: "",
        tab: "",
        selected: false,
        favorited: false,
    },
];
const LANGS: [&str; 4] = ["en", "ko", "ja", "zh-Hans"];
const COPY: &[&str] = &[
    "port_scanner.tools_menu_item",
    "port_scanner.title",
    "port_scanner.tab_favorites",
    "port_scanner.tab_tasty",
    "port_scanner.tab_all",
    "port_scanner.tabs_label",
    "port_scanner.add_placeholder",
    "port_scanner.add_button",
    "port_scanner.add_hint_range",
    "port_scanner.add_invalid",
    "port_scanner.add_duplicate",
    "port_scanner.favorites_empty_title",
    "port_scanner.favorites_empty_sub",
    "port_scanner.any_address",
    "port_scanner.remove_favorite",
    "port_scanner.favorites_count",
    "port_scanner.favorites_count_one",
    "port_scanner.state_open",
    "port_scanner.state_closed",
    "port_scanner.state_checking",
    "port_scanner.state_failed",
    "port_scanner.empty_tasty",
    "port_scanner.empty_all",
    "port_scanner.loading",
    "port_scanner.scan_failed_title",
    "port_scanner.scan_failed_sub",
    "port_scanner.retry",
    "port_scanner.open_count",
    "port_scanner.scanning",
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scan {
    #[default]
    Ready,
    Loading,
    Failed,
    Empty,
}
#[derive(Clone, Copy, Default)]
struct Frame {
    tab: usize,
    hover: Option<usize>,
    mixed: bool,
    many: bool,
    narrow: bool,
    scan: Scan,
    draft: &'static str,
    duplicate: bool,
    invalid: bool,
}

impl Frame {
    fn rows(self, lang: &str) -> Vec<PortFavoriteRow> {
        use FavoriteStatus::*;
        let mut rows = Vec::new();
        let mut add = |port: u16, addr: Option<&str>, detail: &str, status| {
            let status = match self.scan {
                Scan::Loading => Checking,
                Scan::Failed => Failed,
                _ => status,
            };
            let detail = if status == Open {
                detail
            } else {
                detail.split(" · ").next().unwrap_or_default()
            };
            let key = addr.map_or_else(|| port.to_string(), |a| format!("{a}:{port}"));
            rows.push(PortFavoriteRow {
                port,
                address: addr.map(str::to_owned),
                detail: detail.to_string(),
                status,
                remove: t_lang_fill(lang, "port_scanner.remove_favorite", None, &[&key]),
            });
        };
        let local = Some("127.0.0.1");
        if self.scan == Scan::Empty {
            return rows;
        }
        if self.mixed {
            add(3000, None, "", Open);
            add(5173, local, "vite · 48990 · Project A", Open);
            add(4000, None, "", Closed);
            add(9999, local, "python3", Closed);
            add(8000, None, "", Checking);
            add(5432, local, "postgres", Checking);
            add(9000, None, "", Failed);
            add(
                8443,
                Some("2001:db8:85a3::8a2e:370:7334"),
                "a long process name that takes more room than the row has left for it",
                Failed,
            );
        } else {
            add(5173, local, "vite · 48990 · Project A", Open);
            add(3000, None, "", Open);
            add(
                8080,
                Some("0.0.0.0"),
                "tasty-agent · 50321 · Project B",
                Open,
            );
            add(5432, local, "postgres · 1192", Open);
            add(4000, None, "", Closed);
            add(9999, local, "python3", Closed);
            if self.many {
                add(8443, None, "", Open);
                add(6379, local, "redis-server · 1456", Open);
                add(11434, local, "ollama · 3920", Open);
                add(8443, Some("::"), "tasty-agent · 50321 · Project B", Open);
                for port in [8000, 8081, 9000, 9090] {
                    add(port, None, "", Closed);
                }
                add(50051, None, "", Open);
            }
        }
        rows
    }

    fn show(self, ui: &mut egui::Ui, th: &Theme, lang: &str) {
        let tr = |k| t_lang(lang, k);
        let table = self.tab != 0;
        let rows = self.rows(lang);
        let ports: Vec<_> = PORTS
            .iter()
            .copied()
            .filter(|r| self.tab == 2 || !r.ws.is_empty())
            .collect();
        let (n, open) = if table {
            (
                ports.len(),
                ports.iter().filter(|r| r.state == "LISTEN").count(),
            )
        } else {
            (
                rows.len(),
                rows.iter()
                    .filter(|r| r.status == FavoriteStatus::Open)
                    .count(),
            )
        };
        let tag = match self.scan {
            Scan::Loading => Some(tr("port_scanner.scanning").to_owned()),
            Scan::Ready => Some(t_lang_fill(
                lang,
                "port_scanner.open_count",
                None,
                &[&open.to_string()],
            )),
            _ => None,
        };
        let width = if self.narrow {
            th.narrow_window_specimen_width()
        } else {
            th.ports_window_width()
        };
        kit::frame_card(
            ui,
            th,
            kit::border_box_inner(th, width),
            kit::panel_fill(th),
            |ui| {
                ui.set_height(kit::border_box_inner(th, th.ports_window_height()).value());
                ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                port_scanner::header(ui, th, tr("port_scanner.title"), tag.as_deref(), table);
                kit::hsep(ui, th);
                PortsTabs {
                    label: tr("port_scanner.tabs_label"),
                    labels: [
                        tr("port_scanner.tab_favorites"),
                        tr("port_scanner.tab_tasty"),
                        tr("port_scanner.tab_all"),
                    ],
                    active: self.tab,
                    focus_look: match window_tab_focus::look() {
                        Some(FocusLook::PortsTab(i)) => Some(i),
                        _ => None,
                    },
                    hover_look: self.hover,
                }
                .show(ui, th);
                if table {
                    kit::region_sym(ui, th.ports_pad_x(), th.spacing_sm, |ui| {
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    port_scanner::funnel_button(ui, th, "State · 1/3", true);
                                },
                            );
                        });
                    });
                    kit::hsep(ui, th);
                }
                let count = if !table {
                    t_lang_fill(
                        lang,
                        "port_scanner.favorites_count",
                        Some(n as u64),
                        &[&n.to_string()],
                    )
                } else {
                    match self.scan {
                        Scan::Loading | Scan::Failed => tr("port_scanner.external_dash").to_owned(),
                        _ => {
                            let n = if self.scan == Scan::Empty { 0 } else { n }.to_string();
                            tr("port_scanner.footer_counter")
                                .replace("{shown}", &n)
                                .replace("{total}", &n)
                        }
                    }
                };
                let footer = th.spacing_sm * 2.0
                    + LogicalPx(tasty_ui_widgets::ControlSize::Md.height(th))
                    + th.border_width;
                let (body, foot) = ui
                    .available_rect_before_wrap()
                    .split_top_bottom_at_y(ui.max_rect().bottom() - footer.value());
                ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(body));
                    if table {
                        let state = match self.scan {
                            Scan::Ready => {
                                port_scanner::table(ui, th, &ports);
                                return;
                            }
                            Scan::Loading => CenterState::loading(tr("port_scanner.loading")),
                            Scan::Empty => CenterState::empty(
                                icons::PORT,
                                tr(if self.tab == 1 {
                                    "port_scanner.empty_tasty"
                                } else {
                                    "port_scanner.empty_all"
                                }),
                            ),
                            Scan::Failed => {
                                CenterState::error(tr("port_scanner.scan_failed_title"))
                                    .sub_line(Some(tr("port_scanner.scan_failed_sub")))
                                    .action(tr("port_scanner.retry"), None)
                            }
                        };
                        state.show_in(ui, th, body);
                    } else {
                        let dup =
                            t_lang_fill(lang, "port_scanner.add_duplicate", None, &[self.draft]);
                        PortsFavorites {
                            placeholder: tr("port_scanner.add_placeholder"),
                            add: tr("port_scanner.add_button"),
                            note: if self.invalid {
                                FavoriteNote::Invalid(tr("port_scanner.add_invalid"))
                            } else if self.duplicate {
                                FavoriteNote::Duplicate(&dup)
                            } else {
                                FavoriteNote::Hint(tr("port_scanner.add_hint_range"))
                            },
                            empty_title: tr("port_scanner.favorites_empty_title"),
                            empty_sub: tr("port_scanner.favorites_empty_sub"),
                            any_address: tr("port_scanner.any_address"),
                            open: tr("port_scanner.state_open"),
                            closed: tr("port_scanner.state_closed"),
                            checking: tr("port_scanner.state_checking"),
                            failed: tr("port_scanner.state_failed"),
                            rows: &rows,
                            focus: None,
                            scroll_to_end: false,
                            reduced_motion: true,
                        }
                        .show(ui, th, &mut self.draft.to_owned());
                    }
                });
                ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
                    kit::hsep(ui, th);
                    kit::region_sym(ui, th.ports_pad_x(), th.spacing_sm, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(count)
                                    .size(th.font_size_caption.value())
                                    .color(th.text_disabled()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    Button::new(tr("port_scanner.close"))
                                        .variant(ButtonVariant::Secondary)
                                        .show(ui, th);
                                    if table {
                                        Button::new(tr("port_scanner.copy_address"))
                                            .variant(ButtonVariant::Ghost)
                                            .enabled(false)
                                            .show(ui, th);
                                    }
                                },
                            );
                        });
                    });
                });
            },
        );
    }
}

pub(super) fn tasty_frame(ui: &mut egui::Ui, th: &Theme) {
    Frame {
        tab: 1,
        ..Default::default()
    }
    .show(ui, th, crate::i18n::current_language());
}
pub(in super::super) fn focus_frame(ui: &mut egui::Ui, th: &Theme) {
    Frame::default().show(ui, th, crate::i18n::current_language());
}

fn pair(ui: &mut egui::Ui, th: &Theme, name: &str, lang: &str, frame: Frame) {
    spec::stage(ui, th, StageVariant::Wrap, |ui| {
        for (label, theme) in [
            ("Mocha", tasty_themes::mocha_fallback()),
            ("Latte", crate::host_shell::latte_theme()),
        ] {
            spec::wrap_item(ui, |ui| {
                ui.push_id((name, label, lang, frame.draft), |ui| {
                    egui::Frame::new()
                        .fill(theme.bg_app().to_egui())
                        .inner_margin(egui::Margin::same(theme.spacing_lg.value() as i8))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                kit::caption(
                                    ui,
                                    &theme,
                                    &format!("{name} · {lang} · {label} {}", frame.draft),
                                    false,
                                );
                                frame.show(ui, &theme, lang);
                            });
                        });
                });
            });
        }
    });
}

pub fn tabs(ui: &mut egui::Ui, th: &Theme) {
    let base = Frame::default();
    pair(ui, th, "ports-tab-favorites", "en", base);
    pair(ui, th, "ports-tab-tasty", "en", Frame { tab: 1, ..base });
    pair(ui, th, "ports-tab-all", "en", Frame { tab: 2, ..base });
    pair(
        ui,
        th,
        "ports-tab-hover",
        "en",
        Frame {
            hover: Some(2),
            ..base
        },
    );
    for lang in LANGS {
        pair(ui, th, "ports-langs", lang, base);
    }
}
pub fn favorites(ui: &mut egui::Ui, th: &Theme) {
    let base = Frame::default();
    for (name, frame) in [
        (
            "ports-favorites-empty",
            Frame {
                scan: Scan::Empty,
                ..base
            },
        ),
        (
            "ports-favorites-mixed",
            Frame {
                mixed: true,
                ..base
            },
        ),
        ("ports-favorites-scroll", Frame { many: true, ..base }),
        (
            "ports-favorites-loading",
            Frame {
                scan: Scan::Loading,
                ..base
            },
        ),
        (
            "ports-favorites-failed",
            Frame {
                scan: Scan::Failed,
                ..base
            },
        ),
        (
            "ports-add-typing",
            Frame {
                draft: "8000",
                ..base
            },
        ),
        (
            "ports-narrow-favorites",
            Frame {
                mixed: true,
                narrow: true,
                ..base
            },
        ),
        (
            "ports-add-invalid",
            Frame {
                invalid: true,
                draft: "80a",
                ..base
            },
        ),
        (
            "ports-add-invalid",
            Frame {
                invalid: true,
                draft: "0",
                ..base
            },
        ),
        (
            "ports-add-invalid",
            Frame {
                invalid: true,
                draft: "65536",
                ..base
            },
        ),
        (
            "ports-add-duplicate",
            Frame {
                duplicate: true,
                draft: "3000",
                ..base
            },
        ),
    ] {
        pair(ui, th, name, "en", frame);
    }
}
pub fn empty_states(ui: &mut egui::Ui, th: &Theme) {
    for (name, tab, scan) in [
        ("ports-table-empty", 1, Scan::Empty),
        ("ports-table-empty-all", 2, Scan::Empty),
        ("ports-table-loading", 1, Scan::Loading),
        ("ports-table-failed", 1, Scan::Failed),
    ] {
        pair(
            ui,
            th,
            name,
            "en",
            Frame {
                tab,
                scan,
                ..Default::default()
            },
        );
    }
}
pub fn copy(ui: &mut egui::Ui, th: &Theme) {
    egui::ScrollArea::horizontal()
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            egui::Grid::new("ports-copy").show(ui, |ui| {
                kit::caption(ui, th, "key", true);
                for lang in LANGS {
                    kit::caption(ui, th, lang, true);
                }
                ui.end_row();
                for &key in COPY {
                    kit::caption(ui, th, key, false);
                    for lang in LANGS {
                        let key = if lang != "en" {
                            key.strip_suffix("_one").unwrap_or(key)
                        } else {
                            key
                        };
                        ui.vertical(|ui| {
                            ui.set_width(th.field_width_lg.value());
                            kit::caption(ui, th, t_lang(lang, key), false);
                        });
                    }
                    ui.end_row();
                }
            });
        });
}
