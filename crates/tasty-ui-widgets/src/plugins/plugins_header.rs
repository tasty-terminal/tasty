//! Plugins 창의 헤더 내용: 글리프와 제목, 구분선, 세그먼트 탭, 검색 입력, 닫기(X). 본체와 갤러리가 함께 호출한다.
//!
//! 헤더 밴드의 높이·여백·바탕은 호출부가 정하고, 이 view는 받은 `Ui`의 줄 하나를 채운다. 문구는 호출부가 넘긴다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::drawing::spacing::hspace;

/// semantic 역할을 지정하지 않은 탭 라벨의 primitive 폰트 크기(docs/design/systems/theme.md).
const SEGMENT_TAB_LABEL_PRIMITIVE_12: LogicalPx = LogicalPx(12.0);

/// 세그먼트 탭 하나의 표시 값.
#[derive(Clone, Copy, Debug)]
pub struct PluginsHeaderTab<'a> {
    pub label: &'a str,
    pub count: Option<usize>,
    /// 개수를 danger 배지로 그리고 0이면 숨긴다.
    pub danger: bool,
    pub selected: bool,
}

/// 검색 입력. 걸러 낼 목록이 있는 탭에서만 둔다.
pub struct PluginsHeaderFilter<'a> {
    pub text: &'a mut String,
    pub placeholder: &'a str,
}

/// 헤더에 보일 것.
pub struct PluginsHeader<'a> {
    pub title: &'a str,
    pub tabs: &'a [PluginsHeaderTab<'a>],
    pub filter: Option<PluginsHeaderFilter<'a>>,
    /// 닫기(X)를 둔다. OS 제목 줄에 닫기 버튼이 있으면 두지 않는다.
    pub close: bool,
}

/// 헤더에서 일어난 일.
#[derive(Debug, Default)]
pub struct PluginsHeaderOutput {
    /// 누른 탭의 순서.
    pub picked: Option<usize>,
    pub close: bool,
    /// 탭 상자. `tabs`와 같은 순서다.
    pub tab_rects: Vec<egui::Rect>,
}

/// 헤더 한 줄을 `ui`에 채운다. `ui`는 세로 가운데 정렬한 가로 배치여야 한다.
pub fn plugins_header(
    ui: &mut egui::Ui,
    theme: &Theme,
    header: PluginsHeader<'_>,
) -> PluginsHeaderOutput {
    let mut out = PluginsHeaderOutput::default();
    segment_group(
        ui,
        theme,
        tasty_icons::PLUG,
        theme.plugins_header_glyph().to_egui(),
        header.title,
        header.tabs,
        |i, resp| {
            if resp.clicked() {
                out.picked = Some(i);
            }
            out.tab_rects.push(resp.rect);
        },
    );
    // 우측 클러스터: 검색 입력 → X 닫기. 자리는 오른쪽 끝에서 정하고, Tab 이 화면 순서를 따르도록 왼쪽 것부터 만든다.
    let area = ui.available_rect_before_wrap();
    let ending_at = |right: f32| {
        egui::UiBuilder::new()
            .max_rect(area.with_max_x(right))
            .layout(egui::Layout::right_to_left(egui::Align::Center))
    };
    // X와 그 왼쪽 간격. 가로 item_spacing 에 `spacing_sm` 을 더한다. X가 없으면 검색 입력이 헤더 오른쪽 여백에 붙는다.
    let close_w = if header.close {
        crate::ControlSize::Md.height(theme)
            + ui.spacing().item_spacing.x
            + theme.spacing_sm.value()
    } else {
        0.0
    };
    if let Some(filter) = header.filter {
        ui.scope_builder(ending_at(area.right() - close_w), |ui| {
            let edit = egui::TextEdit::singleline(filter.text)
                .hint_text(tasty_egui_theme::hint_text(theme, filter.placeholder));
            // 탭 넷과 필터가 가장 좁은 창에 함께 들도록 필터가 먼저 줄어든다.
            let width = ui.available_width().clamp(
                theme.plugins_filter_min_width().value(),
                theme.field_width_lg.value(),
            );
            ui.add(tasty_egui_theme::TextField::new(edit).desired_width(width));
        });
    }
    if header.close {
        ui.scope_builder(ending_at(area.right()), |ui| {
            out.close = crate::IconButton::new()
                .show(ui, theme, &|ui, rect, color| {
                    tasty_icons::CLOSE
                        .image(rect.width(), color)
                        .paint_at(ui, rect);
                })
                .clicked();
        });
    }
    out
}

/// 제목과 탭 사이 세로 구분선 (보더 폭 × `plugins-header-divider-height`).
fn divider(ui: &mut egui::Ui, theme: &Theme) {
    let w = theme.border_width.value();
    let h = theme.plugins_header_divider_height().value();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme.separator.to_egui_premultiplied());
}

/// 디자인 pill 세그먼트 탭 한 개. active 면 surface-raised 배경 + inset border,
/// hover 면 overlay. `count` 가 있으면 라벨 우측에 카운트를 덧붙인다.
/// `danger` 면 카운트를 mono 텍스트 대신 accent-danger 필 배지로 그리고,
/// `count == 0` 일 땐 배지를 숨긴다 (확인 필요 0건이면 깔끔하게).
pub fn plugins_segment_tab(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    count: Option<usize>,
    danger: bool,
    selected: bool,
) -> egui::Response {
    let label_color = if selected {
        egui::Color32::from(theme.text_primary())
    } else {
        egui::Color32::from(theme.text_muted())
    };
    let count_color = if selected {
        egui::Color32::from(theme.text_secondary_raised())
    } else {
        egui::Color32::from(theme.text_muted())
    };
    let label_galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(SEGMENT_TAB_LABEL_PRIMITIVE_12.value()),
        label_color,
    );

    // danger 배지로 그릴지 / mono 카운트로 그릴지 결정.
    let badge = count.filter(|c| danger && *c > 0).map(|c| {
        let text = c.to_string();
        let size = crate::badge_size(ui.painter(), theme, &text);
        (text, size)
    });
    let count_galley = if !danger {
        count.map(|c| {
            ui.painter().layout_no_wrap(
                c.to_string(),
                egui::FontId::monospace(theme.font_size_micro.value()),
                count_color,
            )
        })
    } else {
        None
    };

    let pad_x = 12.0;
    // 라벨과 개수(또는 배지) 사이는 정본 `space-sm` 이다.
    let gap = theme.spacing_sm.value();
    let height = theme.plugins_tab_height().value();
    let mut width = label_galley.size().x + pad_x * 2.0;
    if let Some(g) = &count_galley {
        width += gap + g.size().x;
    }
    if let Some((_, size)) = &badge {
        width += gap + size.x;
    }

    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let radius = theme.corner_radius.value();
    if selected {
        ui.painter().rect(
            rect,
            radius,
            egui::Color32::from(theme.surface_raised()),
            egui::Stroke::new(
                theme.border_width.value(),
                egui::Color32::from(theme.border_strong()),
            ),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, theme.overlay_hover().to_egui_premultiplied());
    }

    let mut x = rect.left() + pad_x;
    let label_y = rect.center().y - label_galley.size().y / 2.0;
    let label_w = label_galley.size().x;
    ui.painter()
        .galley(egui::pos2(x, label_y), label_galley, label_color);
    if let Some(g) = count_galley {
        x += label_w + gap;
        let cy = rect.center().y - g.size().y / 2.0;
        ui.painter().galley(egui::pos2(x, cy), g, count_color);
    }
    if let Some((text, size)) = badge {
        x += label_w + gap;
        crate::paint_badge_at(
            ui.painter(),
            theme,
            egui::pos2(x, rect.center().y - size.y / 2.0),
            &text,
            crate::BadgeVariant::Danger,
        );
    }
    // 탭 사이(plugins_tab_gap)가 링 폭보다 넓어 탭 안에서 그려도 이웃 탭에 덮이지 않는다.
    if resp.has_focus() {
        crate::paint_control_ring(
            ui.painter(),
            theme,
            rect,
            radius,
            crate::control_ring_gap(theme),
            theme.border_focus().to_egui(),
        );
    }
    resp
}

pub(crate) fn segment_group(
    ui: &mut egui::Ui,
    theme: &Theme,
    glyph: tasty_icons::Icon,
    ink: egui::Color32,
    title: &str,
    tabs: &[PluginsHeaderTab<'_>],
    mut on_tab: impl FnMut(usize, &egui::Response),
) {
    ui.add(glyph.image(theme.icon_glyph_size_md.value(), ink));
    hspace(ui, theme.spacing_xs);
    ui.label(
        egui::RichText::new(title)
            .size(theme.font_size_max.value())
            .strong()
            .color(egui::Color32::from(theme.text_primary())),
    );
    hspace(ui, theme.spacing_sm);
    divider(ui, theme);
    hspace(ui, theme.spacing_sm);

    // 탭 사이는 정본 `plugins-tab-gap` 이다. 가로 item_spacing 이 이미 들어가므로 그 나머지만 더한다.
    let tab_gap = theme.plugins_tab_gap() - LogicalPx(ui.spacing().item_spacing.x);
    for (i, tab) in tabs.iter().enumerate() {
        if i > 0 {
            hspace(ui, tab_gap);
        }
        let resp = plugins_segment_tab(ui, theme, tab.label, tab.count, tab.danger, tab.selected);
        on_tab(i, &resp);
    }
}
