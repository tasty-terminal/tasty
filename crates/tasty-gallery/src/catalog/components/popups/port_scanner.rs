//! 수신 포트 목록·상태 필터·즐겨찾기 예제. 실제 포트 조회는 실행하지 않는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, PortsColumn, StatusKind, TableAlign, TableColumn, TableColumnWidth,
    fixed_total_width, ports_process_cell, ports_star_column_width, ports_table, status_dot,
};

use crate::catalog::icons;
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::catalog::widgets::dialog as kit;

#[derive(Clone, Copy)]
pub(super) struct PortRow {
    pub(super) tab: &'static str,
    pub(super) port: &'static str,
    pub(super) proto: &'static str,
    pub(super) addr: &'static str,
    pub(super) proc: &'static str,
    pub(super) pid: &'static str,
    pub(super) ws: &'static str,
    pub(super) state: &'static str,
    pub(super) selected: bool,
    pub(super) favorited: bool,
}

pub(super) fn header(
    ui: &mut egui::Ui,
    theme: &Theme,
    heading: &str,
    tag: Option<&str>,
    table_controls: bool,
) {
    use tasty_ui_widgets::{PortsHeader, PortsHeaderButton};
    kit::region_sym(ui, theme.ports_pad_x(), theme.spacing_md, |ui| {
        PortsHeader {
            heading,
            tag,
            table_controls,
            placeholder: crate::i18n::t("port_scanner.search_placeholder"),
        }
        .show(ui, theme, &mut String::new(), |ui, button, resp| {
            if matches!(button, PortsHeaderButton::Columns) {
                let id = resp.id.with("columns");
                if resp.clicked() {
                    egui::Popup::toggle_id(ui.ctx(), id);
                }
                tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
                    tasty_egui_theme::popup_below_widget_unfocused(
                        ui,
                        id,
                        &resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.set_min_width(theme.port_columns_menu_min_width().value());
                            ui.label(
                                egui::RichText::new(crate::i18n::t(
                                    "port_scanner.columns_menu_title",
                                ))
                                .color(theme.text_muted_raised())
                                .size(theme.font_size_caption.value())
                                .strong(),
                            );
                            ui.add_space(theme.spacing_xs.value());
                            for name in [
                                "port_scanner.column_port",
                                "port_scanner.column_proto",
                                "port_scanner.column_address",
                                "port_scanner.column_process",
                                "port_scanner.column_workspace",
                                "port_scanner.column_tab",
                                "port_scanner.column_state",
                            ] {
                                let mut visible = true;
                                tasty_ui_widgets::checkbox(
                                    ui,
                                    theme,
                                    &mut visible,
                                    crate::i18n::t(name),
                                    name != "port_scanner.column_port",
                                    tasty_ui_widgets::Ground::Raised,
                                );
                            }
                        },
                    );
                });
            }
        });
    });
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        super::ports_window::tasty_frame(ui, theme);
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for width in [390.0, 480.0] {
            ui.push_id(width as u32, |ui| {
                kit::frame_card(
                    ui,
                    theme,
                    kit::border_box_inner(theme, LogicalPx(width)),
                    kit::panel_fill(theme),
                    |ui| {
                        header(
                            ui,
                            theme,
                            crate::i18n::t("port_scanner.title"),
                            Some(&crate::i18n::t_fmt("port_scanner.open_count", "4")),
                            true,
                        )
                    },
                );
            });
        }
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        funnel_button(ui, theme, "State", false);
        // 버튼에 붙는 드롭다운이므로 본체 egui popup 과 같은 메뉴 컨테이너 틀을 쓴다.
        kit::frame_card_menu(ui, theme, LogicalPx(216.0), |ui| {
            // 본체 egui 팝오버와 같은 앵커 메뉴 안쪽 둘레.
            let ring = theme.popup_content_margin();
            kit::region_sym(ui, ring, ring, |ui| {
                kit::caption(ui, theme, "Filter by state", true);
                ui.add_space(theme.spacing_xs.value());
                check_row(ui, theme, "LISTEN", true);
                check_row(ui, theme, "ESTABLISHED", false);
                check_row(ui, theme, "CLOSE_WAIT", false);
                kit::hsep(ui, theme);
                ui.horizontal(|ui| {
                    Button::new("Select all")
                        .variant(ButtonVariant::Ghost)
                        .show(ui, theme);
                    Button::new("Deselect all")
                        .variant(ButtonVariant::Ghost)
                        .show(ui, theme);
                });
                ui.horizontal(|ui| {
                    Button::new("Reset (LISTEN only)")
                        .variant(ButtonVariant::Ghost)
                        .show(ui, theme);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        Button::new("Apply")
                            .variant(ButtonVariant::Primary)
                            .show(ui, theme);
                    });
                });
            });
        });
    });

    spec::meta(
        ui,
        theme,
        &[
            ("frame width", "ports-window-width"),
            ("frame height", "ports-window-height"),
            ("frame", "bg-panel"),
            (
                "header",
                "icon · title · count · filter · columns · refresh · close",
            ),
            ("table", "min-width cols · h-scroll · sticky header"),
            ("fav column", "leading 28px, no header label, always shown"),
            ("columns", "chooser hides cols"),
            (
                "state filter",
                "funnel button · dropdown · default LISTEN-only",
            ),
            ("header bg", "bg-sidebar · mono caption"),
            ("footer", "count · Copy address · Close"),
            ("identity", "(addr, port)"),
            ("star", "22×22 hit · tight 28px column"),
        ],
        &[
            TokenChip::new("bg-panel", "frame", theme.bg_panel().to_egui()),
            TokenChip::new("bg-sidebar", "header row", theme.bg_sidebar().to_egui()),
            TokenChip::new(
                "surface-active",
                "selected row",
                theme.surface_active().to_egui(),
            ),
            TokenChip::new(
                "accent-success",
                "listening",
                theme.accent_success().to_egui(),
            ),
            TokenChip::without_color("font-mono", "port/addr/pid"),
            TokenChip::new(
                "accent-warning",
                "star on (favorited)",
                theme.accent_warning().to_egui(),
            ),
            TokenChip::new(
                "port-star-on",
                "registered star",
                theme.port_star_on().to_egui(),
            ),
            TokenChip::new(
                "port-star-off",
                "outline star",
                theme.port_star_off().to_egui(),
            ),
            TokenChip::without_color("port-process-col-min-width", "Process floor"),
            TokenChip::without_color("port-star-col-width", "leading star column"),
        ],
    );

    spec::note(
        ui,
        theme,
        "Port, Proto and Address cells are monospace so they line up by glyph; \
         Process and the other cells use the UI font. Each column has a minimum \
         width; when the visible columns' minimums exceed the frame the table \
         scrolls horizontally (instead of ellipsizing). The columns chooser \
         (header) toggles which columns show. \
         Selecting a row enables Copy address; the sticky header keeps column \
         labels visible while scrolling. The state filter (funnel button, filter \
         row) defaults to LISTEN-only; its dropdown is a shown set — checked \
         states are shown, Reset restores LISTEN-only, Apply commits the draft. \
         Click the star to save the address and port in Favorites.",
    );
}

pub fn stars(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for on in [false, true] {
            ui.allocate_ui_with_layout(
                egui::vec2(
                    theme.port_star_col_width().value(),
                    theme.table_cell_height().value(),
                ),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| star(ui, theme, on),
            );
        }
    });
}

/// 상태 필터 funnel 버튼 mock — 본체 `state_filter_button` 전사. applied 면 accent
/// 채움 + on-accent, 아니면 surface-raised + border.
pub(super) fn funnel_button(ui: &mut egui::Ui, theme: &Theme, label: &str, applied: bool) {
    let text_col = if applied {
        theme.text_on_accent().to_egui()
    } else {
        theme.text_primary().to_egui()
    };
    let fill = if applied {
        theme.accent_primary().to_egui()
    } else {
        theme.surface_raised().to_egui()
    };
    let stroke = if applied {
        egui::Stroke::NONE
    } else {
        egui::Stroke::new(theme.border_width.value(), theme.border_default().to_egui())
    };
    ui.add(
        egui::Button::image_and_text(
            icons::FUNNEL.image(theme.icon_glyph_size_sm.value(), text_col),
            egui::RichText::new(label)
                .color(text_col)
                .size(theme.font_size_body.value()),
        )
        .fill(fill)
        .stroke(stroke),
    );
}

/// 드롭다운 체크박스 행 mock — checked 면 accent 채움 + check, 아니면 빈 보더 박스.
fn check_row(ui: &mut egui::Ui, theme: &Theme, label: &str, checked: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        let s = theme.icon_glyph_size_md.value();
        let (r, _) = ui.allocate_exact_size(egui::vec2(s, s), egui::Sense::hover());
        if checked {
            ui.painter().rect_filled(
                r,
                theme.corner_radius_sm.value(),
                theme.accent_primary().to_egui(),
            );
            icons::CHECK
                .image(s, theme.text_on_accent().to_egui())
                .paint_at(ui, r);
        } else {
            ui.painter().rect_stroke(
                r,
                theme.corner_radius_sm.value(),
                egui::Stroke::new(theme.border_width.value(), theme.border_default().to_egui()),
                egui::StrokeKind::Inside,
            );
        }
        kit::body(ui, theme, label);
    });
}

pub(super) fn table(ui: &mut egui::Ui, theme: &Theme, rows: &[PortRow]) {
    let cell_h = theme.table_cell_height();
    let max_scroll = (LogicalPx(ui.available_height()) - cell_h).max(cell_h);
    ports_table(columns(theme, &PortsColumn::ALL), theme)
        .id_salt("ports_table")
        .max_scroll_height(max_scroll)
        .show(
            ui,
            theme,
            rows,
            |r| r.selected,
            |ui, theme, row, c| cell(ui, theme, row, column_at(&PortsColumn::ALL, c)),
        );
}

/// Process 열 예제가 보여 주는 열(별 열 제외). 시안 popup 컬럼 세트와 같고 Tab 은 숨긴 상태다.
const SPECIMEN_COLUMNS: &[PortsColumn] = &[
    PortsColumn::Port,
    PortsColumn::Proto,
    PortsColumn::Address,
    PortsColumn::Process,
    PortsColumn::Workspace,
    PortsColumn::State,
];

fn column_title(col: PortsColumn) -> &'static str {
    match col {
        PortsColumn::Port => "Port",
        PortsColumn::Proto => "Proto",
        PortsColumn::Address => "Address",
        PortsColumn::Process => "Process",
        PortsColumn::Workspace => "Workspace",
        PortsColumn::Tab => "Tab",
        PortsColumn::State => "State",
    }
}

/// 별 열과 `visible` 열의 공용 Table 열 정의.
fn columns(theme: &Theme, visible: &[PortsColumn]) -> Vec<TableColumn<'static, ()>> {
    let star = TableColumn {
        title: "",
        width: ports_star_column_width(theme),
        align: TableAlign::Left,
        sort_id: None,
    };
    std::iter::once(star)
        .chain(visible.iter().map(|c| TableColumn {
            title: column_title(*c),
            width: c.width(theme),
            align: c.align(),
            sort_id: None,
        }))
        .collect()
}

/// 표의 열 번호를 열 종류로 바꾼다. 0번은 별 열이라 `None` 이다.
fn column_at(visible: &[PortsColumn], index: usize) -> Option<PortsColumn> {
    index.checked_sub(1).map(|i| visible[i])
}

/// `PortStar` mock — 22×22, on(채운 STAR_FILL + accent-warning) / off(outline STAR
/// + text-muted). 본체 `port_scanner.rs::draw_port_star` 전사.
fn star(ui: &mut egui::Ui, theme: &Theme, on: bool) {
    let side = theme.item_height_tree.value();
    // 표의 별 칸을 디자인처럼 가운데 둔다.
    ui.add_space(((ui.available_width() - side) * 0.5).max(0.0));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let glyph = theme.icon_glyph_size_sm.value();
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(glyph, glyph));
    let selected = tasty_ui_widgets::in_selected_table_row(ui);
    if on {
        let fg = if selected {
            theme.port_star_on_active()
        } else {
            theme.port_star_on()
        };
        icons::STAR_FILL
            .image(glyph, fg.to_egui())
            .paint_at(ui, icon_rect);
    } else {
        let fg = if selected {
            theme.port_star_off_active()
        } else {
            theme.port_star_off()
        };
        icons::STAR
            .image(glyph, fg.to_egui())
            .paint_at(ui, icon_rect);
    }
}

fn cell(ui: &mut egui::Ui, theme: &Theme, row: &PortRow, col: Option<PortsColumn>) {
    // kit `Table` 의 td 는 font-size-body 이고 mono 열만 font-mono 다.
    let text = |ui: &mut egui::Ui, text: &str, mono: bool| {
        let rich = egui::RichText::new(text)
            .size(theme.font_size_body.value())
            .color(tasty_ui_widgets::table_cell_ink(
                ui,
                theme,
                theme.text_primary(),
            ));
        ui.label(if mono { rich.monospace() } else { rich });
    };
    let Some(col) = col else {
        // 별 열은 kit 의 tight 열이라 여백 없이 가운데 둔다.
        star(ui, theme, row.favorited);
        return;
    };
    // 값 셀은 본체·kit `Table` td 처럼 정렬 쪽에 table-cell-padding-x 를 둔다. 오른쪽 정렬 열은
    // 오른쪽에서 왼쪽으로 쌓으므로 같은 여백이 값 오른쪽에 붙는다.
    ui.add_space(theme.table_cell_padding_x().value());
    // kit 열 정의: Port·Proto·Address 는 mono, Process 는 strong(UI 글꼴)이라 모두
    // text-primary 다. Workspace 는 표의 행 글자색을 따르고 State 는 StatusDot 이다.
    match col {
        PortsColumn::Port => text(ui, row.port, true),
        PortsColumn::Proto => text(ui, row.proto, true),
        PortsColumn::Address => text(ui, row.addr, true),
        PortsColumn::Process => {
            ports_process_cell(ui, theme, row.proc, Some(row.pid))
                .0
                .on_elided(egui::Response::on_hover_text);
        }
        PortsColumn::Workspace | PortsColumn::Tab => {
            let value = if col == PortsColumn::Workspace {
                row.ws
            } else {
                row.tab
            };
            if value.is_empty() {
                ui.colored_label(
                    tasty_ui_widgets::table_cell_ink(ui, theme, theme.text_muted()),
                    "—",
                );
            } else {
                ui.label(egui::RichText::new(value).size(theme.font_size_body.value()));
            }
        }
        PortsColumn::State => {
            let listen = row.state == "LISTEN";
            let kind = if listen {
                StatusKind::Running
            } else {
                StatusKind::Waiting
            };
            status_dot(
                ui,
                theme,
                kind,
                row.state,
                listen,
                false,
                tasty_ui_widgets::Ground::Panel,
            );
        }
    }
}

/// 시안 "Process column" 예제의 표 폭: 열 하한 합보다 넓은 860, popup 폭 660.
const PROC_TABLE_WIDE: LogicalPx = LogicalPx(860.0);
const PROC_TABLE_POPUP: LogicalPx = LogicalPx(660.0);

/// 시안 예제의 세 행. 5432 는 Tasty 밖의 프로세스라 Workspace 가 비어 있다.
const PROC_ROWS: &[PortRow] = &[
    PortRow {
        tab: "",
        port: "3000",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "node /usr/local/bin/vite --host --strictPort",
        pid: "41822",
        ws: "Project A",
        state: "LISTEN",
        selected: false,
        favorited: false,
    },
    PortRow {
        tab: "",
        port: "5432",
        proto: "tcp",
        addr: "127.0.0.1",
        proc: "postgres: checkpointer",
        pid: "913",
        ws: "",
        state: "LISTEN",
        selected: false,
        favorited: false,
    },
    PortRow {
        tab: "",
        port: "8080",
        proto: "tcp",
        addr: "0.0.0.0",
        proc: "tasty-agent",
        pid: "50321",
        ws: "Project B",
        state: "LISTEN",
        selected: false,
        favorited: true,
    },
];

/// Overlays › Ports — Process 열은 고정 폭이 아니라 최소 폭이다. 본체 popup 의 열 정의와
/// 공용 Table 로 그리므로 헤더·행 높이·글꼴·여백이 popup 과 같다.
pub fn draw_process_column(ui: &mut egui::Ui, theme: &Theme) {
    let cols = columns(theme, SPECIMEN_COLUMNS);
    let widths: Vec<TableColumnWidth> = cols.iter().map(|c| c.width).collect();
    let budget = fixed_total_width(&widths, LogicalPx(ui.spacing().item_spacing.x));
    let addr = theme.port_addr_col_min_width();
    // 시안대로 두 예제 사이는 space-lg(Column stage 간격), 캡션 아래는 space-sm 이다.
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        for (label, w) in [
            (
                format!(
                    "860 — wider than the column budget ({:.0}): Process takes ALL the spare width, Address stays at {:.0}",
                    budget.value(),
                    addr.value()
                ),
                PROC_TABLE_WIDE,
            ),
            (
                format!(
                    "660 — popup width, under the budget ({:.0}): the body scrolls sideways; nothing shrinks or hides",
                    budget.value()
                ),
                PROC_TABLE_POPUP,
            ),
        ] {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                ui.label(
                    egui::RichText::new(label)
                        .size(theme.font_size_caption.value())
                        .color(theme.text_muted().to_egui()),
                );
                process_table(ui, theme, w);
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            ("component", "Table — the popup's column defs, shared"),
            (
                "Process",
                "Flex — min width port-process-col-min-width · ellipsis · PID Tag stays",
            ),
            ("value", "200 — unchanged"),
            ("Address", "fixed · port-addr-col-min-width (floor = width)"),
            ("spare width", "100% to Process"),
            (
                "stage gaps",
                "gallery Column stage space-lg between tables · cluster caption space-sm",
            ),
            (
                "overflow",
                "body scrolls horizontally below the column budget (also at 660); no column hides",
            ),
            (
                "fixed columns",
                "width = floor (star · Port · Proto · Workspace · State)",
            ),
            (
                "metrics",
                "Table's own — table-cell-height header and rows · table-cell-padding-x · caps header",
            ),
            ("zoom", "scales with the UI scale, like every width token"),
        ],
        &[
            TokenChip::without_color("port-process-col-min-width", "Process floor"),
            TokenChip::without_color("port-addr-col-min-width", "Address floor + width"),
            TokenChip::without_color("port-star-col-width", "leading star column"),
            TokenChip::without_color("table-cell-height", "header + rows"),
        ],
    );
    spec::note(
        ui,
        theme,
        "Drawn with the popup's own column definitions on the shared Table, so there are no \
         specimen-only numbers. New Table column width Flex (the design's minWidth) — additive.",
    );
}

/// `width` 폭 테두리 상자 안의 포트 표. 열 하한 합보다 좁으면 표 본문이 가로로 스크롤한다.
fn process_table(ui: &mut egui::Ui, theme: &Theme, width: LogicalPx) {
    let bw = theme.border_width.value();
    egui::Frame::new()
        .fill(theme.bg_panel().to_egui())
        .stroke(egui::Stroke::new(bw, theme.border_strong().to_egui()))
        .corner_radius(theme.corner_radius.value())
        .show(ui, |ui| {
            let inner = width.value() - bw * 2.0;
            ui.set_width(inner);
            ports_table(columns(theme, SPECIMEN_COLUMNS), theme)
                .id_salt(("ports_process_specimen", width.value() as u32))
                .show(
                    ui,
                    theme,
                    PROC_ROWS,
                    |r| r.selected,
                    |ui, theme, row, c| cell(ui, theme, row, column_at(SPECIMEN_COLUMNS, c)),
                );
        });
}
