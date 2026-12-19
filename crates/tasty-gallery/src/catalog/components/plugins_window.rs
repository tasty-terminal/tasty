//! 플러그인 관리 창의 Installed·Attention·Add plugin 예제.
//! 본체 뷰는 Context에 직접 패널을 붙이므로 여기서는 같은 구성을 주어진 영역에 그린다.

mod add;
mod attention;
#[cfg(test)]
mod geometry_tests;
mod installed;
mod reserved;

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    BadgeVariant, ControlSize, badge_size, paint_badge_at, paint_dashed_outline,
};

use crate::catalog::icons::{CLOSE, PLUG};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 본체 SEGMENT_TAB_LABEL_PRIMITIVE_12와 같은 12px 글꼴. 대응 semantic 토큰이 없다.
const SEGMENT_TAB_LABEL_PRIMITIVE_12: LogicalPx = LogicalPx(12.0);

/// 확인한 매니페스트를 보이는 Add 예제 창의 높이. 예제 무대 전용 값이다.
const ADD_VERIFIED_STAGE_H: LogicalPx = LogicalPx(760.0);

/// 세그먼트 탭 셋 — 본체 `PluginsUiState.tab`. 세 탭은 서로 다른 본문을 그린다.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// Installed 는 상세가 세 갈래다 — 무선택 / 선택 / uninstall 확인.
    Installed { detail: installed::Detail },
    /// Attention 은 대상이 0 이면 본문이 통째로 안내로 바뀌고 세그먼트 배지도 사라진다.
    /// `selected` 는 상세에 펼칠 `attention::ENTRIES` 의 위치다.
    Attention { empty: bool, selected: usize },
    /// `Add plugin` 은 확인 단계마다 본문과 액션 바가 달라 어느 쪽을 그릴지 함께 든다.
    Add(add::Stage),
}

/// 목록 열의 폭. 본체·정본처럼 Installed 목록은 `plugins_list_width`, Attention 목록은
/// `plugins_attention_list_width` 를 읽는다. 두 토큰은 지금 같은 240 이라 그린 폭만으로는 어느 쪽을
/// 읽었는지 가를 수 없어, 탭별 폭을 이 값으로 묶어 시험이 서로 다른 폭을 넣어 볼 수 있게 한다.
#[derive(Clone, Copy)]
struct ListWidths {
    installed: LogicalPx,
    attention: LogicalPx,
}

impl ListWidths {
    fn of(theme: &Theme) -> Self {
        Self {
            installed: theme.plugins_list_width(),
            attention: theme.plugins_attention_list_width(),
        }
    }

    fn for_tab(self, tab: Tab) -> LogicalPx {
        match tab {
            Tab::Attention { .. } => self.attention,
            Tab::Installed { .. } | Tab::Add(_) => self.installed,
        }
    }
}

/// 예제 창의 크기. 폭은 본체 창 폭이다. 더 좁으면 검색 입력이 탭을 덮는다. 높이는 상세 정보를 한눈에 비교하도록
/// 상태마다 다르게 잡는다.
fn stage_size(theme: &Theme, tab: Tab) -> egui::Vec2 {
    let h = match tab {
        // Attention 액션 바는 Installed 처럼 열 바닥에 붙으므로 사유 detail 이 바 위에 다 들 높이가 필요하다.
        Tab::Installed { .. } | Tab::Attention { empty: false, .. } => theme.measure_xl,
        // 경로 선택 블록 아래 매니페스트 카드와 신뢰 상자, fingerprint 줄까지 담아야 액션 바가
        // 무대 안에 든다.
        Tab::Add(add::Stage::Verified) => ADD_VERIFIED_STAGE_H.scaled(theme.ui_zoom),
        _ => theme.measure_sm,
    };
    egui::vec2(theme.plugins_window_width().value(), h.value())
}

/// 한 세그먼트 탭의 표시 상태 — 본체 `segment_tab` 의 뒤쪽 인자 4개를 묶은 것.
struct Segment<'a> {
    label: &'a str,
    count: Option<usize>,
    danger: bool,
    selected: bool,
}

/// 본체 `segment_tab` 전사 — 라벨 + (count 또는 danger 배지), selected 면 채운 배경.
fn segment_tab(
    ui: &mut egui::Ui,
    theme: &Theme,
    p: &egui::Painter,
    at: egui::Pos2,
    seg: &Segment<'_>,
) -> f32 {
    let Segment {
        label,
        count,
        danger,
        selected,
    } = *seg;
    let label_color = if selected {
        theme.text_on_active().to_egui()
    } else {
        theme.text_muted().to_egui()
    };
    let count_color = if selected {
        theme.text_on_active().to_egui()
    } else {
        theme.text_muted().to_egui()
    };
    let label_font = egui::FontId::proportional(SEGMENT_TAB_LABEL_PRIMITIVE_12.value());
    let label_galley = p.layout_no_wrap(label.to_string(), label_font, label_color);

    let badge = count.filter(|c| danger && *c > 0).map(|c| {
        let text = c.to_string();
        let size = badge_size(p, theme, &text);
        (text, size)
    });
    let count_galley = (!danger)
        .then(|| {
            count.map(|c| {
                p.layout_no_wrap(
                    c.to_string(),
                    egui::FontId::monospace(theme.font_size_micro.value()),
                    count_color,
                )
            })
        })
        .flatten();

    let pad_x = theme.spacing_md.value();
    let gap = theme.spacing_sm.value();
    let height = theme.plugins_tab_height().value();

    let mut width = label_galley.size().x + pad_x * 2.0;
    if let Some(g) = &count_galley {
        width += gap + g.size().x;
    }
    if let Some((_, size)) = &badge {
        width += gap + size.x;
    }

    let rect = egui::Rect::from_min_size(at, egui::vec2(width, height));
    if selected {
        p.rect(
            rect,
            theme.corner_radius.value(),
            theme.surface_raised().to_egui(),
            egui::Stroke::new(theme.border_width.value(), theme.border_strong().to_egui()),
            egui::StrokeKind::Inside,
        );
    }

    let mut x = rect.min.x + pad_x;
    p.galley(
        egui::pos2(x, rect.center().y - label_galley.size().y * 0.5),
        label_galley.clone(),
        label_color,
    );
    x += label_galley.size().x;
    if let Some(g) = count_galley {
        x += gap;
        p.galley(
            egui::pos2(x, rect.center().y - g.size().y * 0.5),
            g,
            count_color,
        );
    }
    if let Some((text, size)) = badge {
        x += gap;
        let min = egui::pos2(x, rect.center().y - size.y * 0.5);
        paint_badge_at(p, theme, min, &text, BadgeVariant::Danger);
    }
    // 선택되지 않은 탭도 같은 폭을 차지한다 (본체 allocate_exact_size 와 동일).
    let _ = ui;
    width
}

/// 헤더 밴드 (높이 48) — 본체 `TopBottomPanel::top("plugins_header")`.
/// 선택 세그먼트와 필터 입력의 유무가 `tab` 에 달려 있다.
/// `os_close` 면 본체 `PluginsUiState::os_close` 처럼 닫기(X)와 그 옆 간격을 두지 않는다.
fn header(ui: &mut egui::Ui, theme: &Theme, rect: egui::Rect, tab: Tab, os_close: bool) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, theme.bg_sidebar().to_egui());
    p.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );

    let cy = rect.center().y;
    // 본체 헤더 틀처럼 정본 헤더 padding(1px 보더 안쪽 값)에 보더 폭을 더한다.
    let pad_left = (theme.plugins_header_pad_left() + theme.border_width).value();
    let pad_right = (theme.plugins_header_pad_right() + theme.border_width).value();
    let mut x = rect.min.x + pad_left;

    // 헤더 아이콘은 주의 환기가 아닌 장식용 색을 쓴다.
    let icon = theme.icon_glyph_size_md.value();
    PLUG.image(icon, theme.plugins_header_glyph().to_egui())
        .paint_at(
            ui,
            egui::Rect::from_center_size(egui::pos2(x + icon * 0.5, cy), egui::vec2(icon, icon)),
        );
    x += icon + theme.spacing_xs.value();

    let title_font = egui::FontId::proportional(theme.font_size_max.value());
    let title = p.layout_no_wrap(
        "Plugins".to_string(),
        title_font,
        theme.text_primary().to_egui(),
    );
    p.galley(
        egui::pos2(x, cy - title.size().y * 0.5),
        title.clone(),
        theme.text_primary().to_egui(),
    );
    x += title.size().x + theme.spacing_sm.value();

    // 본체 헤더 구분선과 같은 역할 토큰이다.
    let div_h = theme.plugins_header_divider_height().value();
    p.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(x, cy - div_h * 0.5),
            egui::vec2(theme.border_width.value(), div_h),
        ),
        0.0,
        theme.separator.to_egui_premultiplied(),
    );
    x += theme.border_width.value() + theme.spacing_sm.value();

    let tab_h = theme.plugins_tab_height().value();
    let tab_y = cy - tab_h * 0.5;
    let segments = [
        Segment {
            label: "Installed",
            count: Some(installed::ROWS.len()),
            danger: false,
            selected: matches!(tab, Tab::Installed { .. }),
        },
        Segment {
            label: "Attention",
            // 0개일 때 배지가 사라지는 규칙도 이 함수에서 확인한다.
            count: Some(match tab {
                Tab::Attention { empty: true, .. } => 0,
                _ => attention::ENTRIES.len(),
            }),
            danger: true,
            selected: matches!(tab, Tab::Attention { .. }),
        },
        Segment {
            label: "Add plugin",
            count: None,
            danger: false,
            selected: matches!(tab, Tab::Add(_)),
        },
    ];
    let mut ring = None;
    for (i, seg) in segments.iter().enumerate() {
        let w = segment_tab(ui, theme, &p, egui::pos2(x, tab_y), seg);
        if super::window_tab_focus::look() == Some(super::window_tab_focus::FocusLook::PluginTab(i))
        {
            ring = Some(egui::Rect::from_min_size(
                egui::pos2(x, tab_y),
                egui::vec2(w, tab_h),
            ));
        }
        // 앱 탭 막대(src/view/plugins/ui.rs)와 같은 탭 사이 간격이다.
        x += w + theme.plugins_tab_gap().value();
    }
    // 탭 사이가 링 폭보다 넓어 링은 mantle 위에만 놓인다. 세 탭을 모두 그린 뒤 얹는다.
    if let Some(rect) = ring {
        tasty_ui_widgets::paint_control_ring(
            &p,
            theme,
            rect,
            theme.corner_radius.value(),
            tasty_ui_widgets::control_ring_gap(theme),
            theme.border_focus().to_egui(),
        );
    }

    // 헤더 오른쪽 여백 안쪽 끝. X가 있으면 검색 입력은 그 왼쪽에 선다.
    let mut right = rect.max.x - pad_right;
    if !os_close {
        let close = theme.item_height_interactive.value();
        let close_rect = egui::Rect::from_min_size(
            egui::pos2(right - close, cy - close * 0.5),
            egui::vec2(close, close),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(close_rect), |ui| {
            tasty_ui_widgets::IconButton::new().show(ui, theme, &|ui, rect, color| {
                CLOSE.image(rect.width(), color).paint_at(ui, rect);
            });
        });
        // 정본의 검색 입력 ↔ X 간격은 헤더 gap 8 + space-sm 8 이다.
        right = close_rect.min.x - theme.spacing_sm.value() * 2.0;
    }

    if !matches!(tab, Tab::Installed { .. }) {
        return;
    }

    let filter_w = theme.field_width_lg.value();
    let filter_h = theme.item_height_interactive.value();
    let filter_rect = egui::Rect::from_min_size(
        egui::pos2(right - filter_w, cy - filter_h * 0.5),
        egui::vec2(filter_w, filter_h),
    );
    p.rect(
        filter_rect,
        theme.corner_radius.value(),
        theme.surface_raised().to_egui(),
        egui::Stroke::new(theme.border_width.value(), theme.border_default().to_egui()),
        egui::StrokeKind::Inside,
    );
    p.text(
        egui::pos2(
            filter_rect.min.x + theme.spacing_sm.value(),
            filter_rect.center().y,
        ),
        egui::Align2::LEFT_CENTER,
        "Filter installed…",
        egui::FontId::proportional(theme.font_size_body.value()),
        theme.text_placeholder().to_egui(),
    );
}

fn window(ui: &mut egui::Ui, theme: &Theme, tab: Tab) {
    window_with(ui, theme, tab, ListWidths::of(theme), false);
}

fn window_with(ui: &mut egui::Ui, theme: &Theme, tab: Tab, widths: ListWidths, os_close: bool) {
    let (rect, _) = ui.allocate_exact_size(stage_size(theme, tab), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        theme.corner_radius.value(),
        theme.bg_panel().to_egui(),
    );

    let header_h = theme.plugins_header_height().value();
    let header_rect = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), header_h));
    header(ui, theme, header_rect, tab, os_close);

    let body_top = header_rect.bottom();
    let body = egui::Rect::from_min_max(egui::pos2(rect.min.x, body_top), rect.max);

    let panes = |body: egui::Rect| {
        let list_rect = egui::Rect::from_min_max(
            body.min,
            egui::pos2(body.min.x + widths.for_tab(tab).value(), body.max.y),
        );
        let detail_rect = egui::Rect::from_min_max(egui::pos2(list_rect.max.x, body_top), body.max);
        (list_rect, detail_rect)
    };
    let divider = |ui: &mut egui::Ui, x: f32| {
        ui.painter().vline(
            x,
            egui::Rangef::new(body_top, body.max.y),
            egui::Stroke::new(
                theme.border_width.value(),
                theme.separator.to_egui_premultiplied(),
            ),
        );
    };

    match tab {
        Tab::Installed { detail } => {
            let (l, d) = panes(body);
            installed::list_pane(ui, theme, l, detail);
            installed::detail_pane(ui, theme, d, detail);
            divider(ui, l.max.x);
        }
        Tab::Attention { empty, selected } => {
            let (l, d) = panes(body);
            if empty {
                attention::empty_list_pane(ui, theme, l);
                attention::empty_detail_pane(ui, theme, d);
            } else {
                attention::list_pane(ui, theme, l, selected);
                attention::detail_pane(ui, theme, d, selected);
            }
            divider(ui, l.max.x);
        }
        Tab::Add(stage) => add::form_pane(ui, theme, body, stage),
    }
}

/// 창 안 탭 포커스 예제가 쓰는 Installed 창(첫 행 선택). 시안 `plugins-tab-focus`처럼 창을 탭 막대가 든 헤더와
/// 본문 첫 부분까지만 잘라 보인다.
pub(super) fn installed_frame(ui: &mut egui::Ui, theme: &Theme) {
    let tab = Tab::Installed {
        detail: installed::Detail::Selected(0),
    };
    header_frame(ui, theme, tab, false);
}

/// `tab` 창을 헤더와 본문 첫 부분까지만 잘라 보인다.
fn header_frame(ui: &mut egui::Ui, theme: &Theme, tab: Tab, os_close: bool) {
    let full = stage_size(theme, tab);
    let header_h = theme.plugins_header_height().value();
    let crop = egui::vec2(full.x, header_h * 2.0);
    let (rect, _) = ui.allocate_exact_size(crop, egui::Sense::hover());
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(rect.min, full)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    window_with(&mut child, theme, tab, ListWidths::of(theme), os_close);
}

/// 헤더의 닫기(X) 두 상태. OS 제목 줄에 닫기 버튼이 있으면 X가 없고, 없거나 모르면 X가 있다.
pub fn draw_header_close(ui: &mut egui::Ui, theme: &Theme) {
    for (title, os_close) in [
        ("The OS title bar closes the window", true),
        ("No OS close button, or not known", false),
    ] {
        for (name, tab) in [
            (
                "Installed",
                Tab::Installed {
                    detail: installed::Detail::Selected(0),
                },
            ),
            (
                "Attention",
                Tab::Attention {
                    empty: false,
                    selected: attention::SELECTED,
                },
            ),
            ("Add plugin", Tab::Add(add::Stage::Untouched)),
        ] {
            spec::cluster(ui, theme, &format!("{title} — {name}"), |ui| {
                spec::stage(ui, theme, StageVariant::Solo, |ui| {
                    header_frame(ui, theme, tab, os_close);
                });
            });
        }
    }
    spec::meta(
        ui,
        theme,
        &[
            (
                "no button",
                "the OS title bar has a close button: macOS, Windows, most Linux desktops",
            ),
            ("button", "no OS close button, or not known · IconButton 28"),
            (
                "right padding",
                "plugins-header-pad-right 15 inside the 1px border in both: the button or the Installed filter stands 16 from the window's outer edge",
            ),
            (
                "filter to button",
                "16 (header gap 8 + space-sm 8) · with no button the extra 8 goes too",
            ),
            (
                "without the filter",
                "Attention and Add plugin end at the tabs; nothing takes the button's place",
            ),
            (
                "change while open",
                "when the title bar comes or goes, the button follows",
            ),
        ],
        &[
            TokenChip::without_color(
                "plugins-header-pad-right",
                "15 — to the button or the filter",
            ),
            TokenChip::without_color("space-sm", "filter to button, with the header gap"),
        ],
    );
}

/// 디자인 `ThemePair` — Mocha·Latte를 `bg-app` 바탕에 그린다. 예제 폭이 560이라 위아래로 쌓는다.
fn theme_pair(
    ui: &mut egui::Ui,
    theme: &Theme,
    mocha: &Theme,
    latte: &Theme,
    draw: impl Fn(&mut egui::Ui, &Theme),
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_lg.value();
        for th in [mocha, latte] {
            egui::Frame::new()
                .fill(th.bg_app().to_egui())
                .inner_margin(egui::Margin::same(theme.spacing_lg.value() as i8))
                .show(ui, |ui| draw(ui, th));
        }
    });
}

pub use installed::draw_install_paths;

/// Add plugin의 안내 상자 자리 — 점선 빈 안내와 매니페스트 읽기 오류. Mocha·Latte 짝.
pub fn draw_hint_slot(ui: &mut egui::Ui, theme: &Theme) {
    let latte = crate::host_shell::latte_theme();
    let mocha = tasty_themes::mocha_fallback();
    spec::stage(ui, theme, StageVariant::Solo, |ui| {
        theme_pair(ui, theme, &mocha, &latte, |ui, th| {
            add::hint_slot(ui, th, th.measure_xl.value());
        });
    });
    spec::cluster(
        ui,
        theme,
        "dashed edge — radius vs square: dashes on the straight edges, solid corners",
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_lg.value();
                for radius in [theme.corner_radius.value(), 0.0] {
                    let size =
                        egui::vec2(theme.field_width_lg.value(), ControlSize::Md.height(theme));
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    paint_dashed_outline(
                        ui.painter(),
                        theme,
                        rect,
                        radius,
                        theme.border_default().to_egui(),
                    );
                }
            });
        },
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "empty hint",
                "dashed 1px border-default · radius · pad 14 / 16",
            ),
            (
                "dash",
                "4 on / 4 off · border-dash · border-dash-gap · OFF-SCALE",
            ),
            (
                "corners",
                "solid arc; dashes on straight edges only, centred",
            ),
            (
                "read error",
                "same box · solid accent-danger edge · no fill",
            ),
            (
                "title",
                "Can't read tasty-plugin.toml · body · accent-danger",
            ),
            ("reason", "mono caption · text-muted · untranslated"),
            (
                "invalid",
                "read but fails validation (binary path · extras) — same box · title “tasty-plugin.toml is not valid” · reason = validation message",
            ),
            ("action", "none — fix the path above and Verify again"),
        ],
        &[
            TokenChip::without_color("border-dash", "→ size-4"),
            TokenChip::without_color("border-dash-gap", "→ size-4"),
            TokenChip::new(
                "border-default",
                "hint edge",
                theme.border_default().to_egui(),
            ),
            TokenChip::new(
                "accent-danger",
                "read error",
                theme.accent_danger().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "The same dash pair draws the Scripts Add trigger… control (Misc › Scripts). The boxes are the shared paint_dashed_outline and plugin_add_read_error widgets the host calls. Strings: plugins.add_read_error “Can't read tasty-plugin.toml” · plugins.add_invalid “tasty-plugin.toml is not valid”.",
    );
}

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    for (label, tab) in [
        (
            "Installed",
            Tab::Installed {
                detail: installed::Detail::Selected(0),
            },
        ),
        (
            "Installed — health error",
            Tab::Installed {
                detail: installed::Detail::Selected(1),
            },
        ),
        (
            "Installed — no selection",
            Tab::Installed {
                detail: installed::Detail::None,
            },
        ),
        (
            "Installed — uninstall confirm",
            Tab::Installed {
                detail: installed::Detail::ConfirmUninstall(0),
            },
        ),
        (
            "Attention",
            Tab::Attention {
                empty: false,
                selected: attention::SELECTED,
            },
        ),
        (
            "Attention — signature invalid (description and homepage hidden)",
            Tab::Attention {
                empty: false,
                selected: attention::SIGNATURE_INVALID,
            },
        ),
        (
            "Attention — reserved id (remove only, folder name and id alone)",
            Tab::Attention {
                empty: false,
                selected: attention::RESERVED_SAMPLE,
            },
        ),
        (
            "Attention — empty",
            Tab::Attention {
                empty: true,
                selected: attention::SELECTED,
            },
        ),
        (
            "Add plugin — just opened: no Cancel, the bar stays empty",
            Tab::Add(add::Stage::Untouched),
        ),
        (
            "Add plugin — a path in the field: Cancel alone",
            Tab::Add(add::Stage::Path),
        ),
        (
            "Add plugin — verified manifest under the input (untrusted)",
            Tab::Add(add::Stage::Verified),
        ),
    ] {
        spec::cluster(ui, theme, label, |ui| {
            spec::stage(ui, theme, StageVariant::Solo, |ui| window(ui, theme, tab));
        });
    }
    spec::cluster(
        ui,
        theme,
        "Installed detail — command keycaps per platform (macOS: Ctrl · Option · Shift · Command order, user display style, Ctrl stays a word)",
        |ui| {
            spec::stage(ui, theme, StageVariant::Solo, |ui| {
                installed::keycap_platforms(ui, theme);
            });
        },
    );
    let latte = crate::host_shell::latte_theme();
    let mocha = tasty_themes::mocha_fallback();
    spec::cluster(
        ui,
        theme,
        "Add plugin — action bar (nothing to cancel · a path · busy with nothing to cancel · trusted · 4 unverified · adding · already installed)",
        |ui| {
            theme_pair(ui, theme, &mocha, &latte, |ui, th| {
                add::add_bars(ui, th, th.measure_xl.value());
            });
        },
    );
    spec::cluster(
        ui,
        theme,
        "Add plugin — open values (homepage link · None · long fingerprint)",
        |ui| {
            theme_pair(ui, theme, &mocha, &latte, |ui, th| {
                add::open_values(ui, th, th.measure_xl.value());
            });
        },
    );
    spec::cluster(
        ui,
        theme,
        "Add plugin — trust judgment (5 kinds, 4 unverified share one danger box)",
        |ui| {
            theme_pair(ui, theme, &mocha, &latte, |ui, th| {
                add::trust_boxes(ui, th, th.measure_xl.value());
            });
        },
    );
    spec::cluster(ui, theme, "attention reasons (4)", |ui| {
        attention::reason_cards(ui, theme);
    });
    reserved::draw_four_reasons(ui, theme, &mocha, &latte);
    reserved::draw(ui, theme, &mocha, &latte);

    spec::meta(
        ui,
        theme,
        &[
            (
                "header",
                "높이 48 · plug + 타이틀 + 1px 구분선 + 세그먼트 3",
            ),
            (
                "segments",
                "Installed N(mono count) / Attention N(danger 배지) / Add plugin",
            ),
            (
                "list",
                "폭 Installed `plugins_list_width` · Attention `plugins_attention_list_width` · 아바타 32 · 이름 13 + 부제 10 muted",
            ),
            (
                "builtin",
                "이름 뒤 `•` · 상세는 버전 Tag 뒤 기본 Tag built-in",
            ),
            (
                "installed detail",
                "identity(이름 font-size-max 보통 굵기 · 메타 작성자 · id · homepage 링크) → 설명(line-height-ui) → (health 박스) → Command(키캡 규칙) → Surface kinds Tag(있을 때만) → 경로",
            ),
            (
                "uninstall confirm",
                "액션 바 자리 교체 · alertTriangle 16 accent-attention-raised · 질문 body + 안내 caption muted · Cancel(ghost) · Uninstall(danger)",
            ),
            ("health error", "enabled + error 인 행만 우측 danger dot"),
            (
                "attention",
                "같은 2열 · 2번째 줄이 mono 사유 라벨(severity 색, 예약 id 는 raised) · 선택 행은 surface-active + selection-edge(severity) · 이름·라벨 말줄임 · 상세는 배너 + 사유 detail + 액션 바 · 서명 사유의 배너는 Add 탭과 같은 미인증 상자(fingerprint 줄 없음)이고 바 오른쪽이 Register anyway(danger) · 예약 id 는 Remove 뿐이다 · 0 건이면 배지가 사라지고 본문이 안내로 바뀐다",
            ),
            (
                "add",
                "단일 열 · 제목 없이 경로 선택 블록(Plugin folder 머리글 · mono 입력 + Find folder…(secondary) + Verify(primary) · 설명 문단) 바로 아래에 확인 전 안내 상자 또는 매니페스트 카드(아바타 lg · 이름 + 버전 Tag · id · 작성자 · 설명 · Surface kinds Tag, 비면 caption None · Source · Homepage 링크) + 신뢰 상자 · 액션 바는 왼쪽 막힌 이유(caption, text-muted, 막히지 않았으면 비움) + 오른쪽 Cancel(ghost) + Add plugin(primary), 미인증 네 가지는 Add anyway(danger, 모르는 키는 Trust key & add anyway)이고 처음 포커스는 Cancel, 추가 중에는 두 버튼 disabled + Spinner Adding…, 막힘은 이미 설치됨뿐 · Cancel 은 취소할 것(경로 글자 · 확인한 매니페스트 · 읽기·검사 오류 · 진행 중인 재설치)이 있거나 추가 중일 때만 있고, 없어도 바의 높이와 구분선은 같다",
            ),
            (
                "copy fingerprint",
                "IconButton sm copy · after the value · absent without a fingerprint",
            ),
            (
                "attention bar",
                "no Details — the reason panel already shows the blurb + fingerprint",
            ),
            ("add — blocked", "disabled Add plugin · reason on the left"),
            (
                "reasons",
                "Already installed · Signed, but the publisher's public key file is missing · Signature check failed",
            ),
            (
                "untrusted + .pub",
                "Trust key & add anyway — Danger (agent is for AI-agent surfaces only)",
            ),
        ],
        &[
            TokenChip::new(
                "accent-decorative",
                "header plug",
                theme.plugins_header_glyph().to_egui(),
            ),
            TokenChip::new(
                "accent-danger",
                "attention badge · health dot",
                theme.accent_danger().to_egui(),
            ),
            TokenChip::new(
                "surface-active",
                "selected row",
                theme.surface_active().to_egui(),
            ),
            TokenChip::new(
                "surface-raised",
                "selected tab",
                theme.surface_raised().to_egui(),
            ),
            TokenChip::new(
                "border-strong",
                "selected tab edge",
                theme.border_strong().to_egui(),
            ),
            TokenChip::new("bg-sidebar", "header · list", theme.bg_sidebar().to_egui()),
            TokenChip::without_color("tint-fill-alpha", "box fill"),
            TokenChip::without_color("tint-border-alpha", "box edge"),
            TokenChip::new(
                "accent-warning",
                "add + trust",
                theme.accent_warning().to_egui(),
            ),
            TokenChip::new(
                "accent-success",
                "trusted",
                theme.accent_success().to_egui(),
            ),
            TokenChip::new(
                "state-disabled-fg",
                "disabled ink",
                theme.state_disabled_fg().to_egui(),
            ),
            TokenChip::new("text-muted", "reason", theme.text_muted().to_egui()),
        ],
    );

    spec::note(
        ui,
        theme,
        "세 탭은 서로 다른 일을 한다 — Installed 는 설치된 plugin 의 상태·명령을 보고, \
         Attention 은 서명 문제로 등록이 거부됐거나 런타임에서 실패한 plugin 만 모아 \
         이유와 필요한 조치를 보여주며, Add plugin 은 로컬 폴더 경로로 설치한다. 검색 입력은 \
         목록이 있는 Installed 탭에서만 나타난다. 사용자가 직접 끈 plugin 은 error 가 아니라 \
         정상 종료이므로 danger dot 이 붙지 않는다.",
    );

    spec::note(
        ui,
        theme,
        "Attention 의 severity 는 사유로 갈린다 — 서명 계열(신뢰 안 됨 · 무효)과 예약 id 는 danger, \
         런타임 오류는 warning 이다. 이것은 Installed 목록의 health dot 과 다른 \
         축이다: health dot 은 '실행 중 실패' 하나만 보고, Attention 은 등록 거부까지 함께 \
         모은다. Add 는 미신뢰 plugin 에 공개키가 있을 때만 Add 버튼이 살아 있다 — 공개키가 \
         없거나 서명 오류면 신뢰를 등록할 방법이 없어 버튼이 꺼진다.",
    );
}

pub fn draw_recovery(ui: &mut egui::Ui, theme: &Theme) {
    use tasty_i18n::t;
    use tasty_ui_widgets::PluginRecoveryBar;
    // 마지막 줄은 이 창에서 이미 OS 인증에 성공한 상태다. 본체처럼 안내를 비운다.
    for (label, body, confirming, approved) in [
        (
            "plugins.attn_no_approval_label",
            "plugins.attn_no_approval_blurb",
            false,
            false,
        ),
        (
            "plugins.attn_files_changed_label",
            "plugins.attn_files_changed_blurb",
            true,
            false,
        ),
        (
            "plugins.attn_record_damaged_label",
            "plugins.attn_record_damaged_blurb",
            false,
            false,
        ),
        (
            "plugins.attn_no_approval_label",
            "plugins.attn_no_approval_blurb",
            false,
            true,
        ),
    ] {
        ui.push_id((label, approved), |ui| {
            ui.set_max_width(theme.plugin_trust_specimen_width().value());
            ui.label(egui::RichText::new(t(label)).color(theme.accent_danger_raised().to_egui()));
            ui.label(t(body));
            PluginRecoveryBar {
                title: if confirming {
                    t("plugins.attn_approve_title")
                } else {
                    t("plugins.attn_not_started")
                },
                note: if confirming {
                    t("plugins.attn_approve_note")
                } else if approved {
                    ""
                } else {
                    t("plugins.attn_recover_note")
                },
                secondary: Some(if confirming {
                    t("button.cancel")
                } else {
                    t("plugins.attn_approve_files")
                }),
                primary: if confirming {
                    t("plugins.attn_approve")
                } else {
                    t("plugins.attn_reinstall_pick")
                },
                confirming,
                busy: false,
            }
            .show(ui, theme);
        });
    }
}
