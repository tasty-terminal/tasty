//! 시안 `Tab` 컴포넌트의 정적 예제. 아이콘 · 제목 · 오른쪽 점 · 닫기 순서다.
//! 실행 중인 탭에만 점을 그린다. 제목은 본체의 attention 우선순위를 따른다.

use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Attention, tab_title_color};

use crate::catalog::icons::{CLOSE, MARKDOWN, MockGlyph, TERMINAL};
use crate::catalog::spec::{StageVariant, TokenChip, meta, note, stage};

struct TabSpec {
    label: &'static str,
    icon: MockGlyph,
    active: bool,
    busy: bool,

    /// 제목의 attention. 있으면 본체와 같은 `tab_title_color`로 칠한다(활성 탭에서도 이긴다).
    attention: Option<Attention>,
}

const TABS: [TabSpec; 4] = [
    TabSpec {
        label: "build.sh",
        icon: TERMINAL,
        active: true,
        busy: true,

        attention: None,
    },
    TabSpec {
        label: "README.md",
        icon: MARKDOWN,
        active: false,
        busy: false,

        attention: Some(Attention::NeedsInput),
    },
    TabSpec {
        label: "tests.log",
        icon: TERMINAL,
        active: false,
        busy: false,

        attention: Some(Attention::Completion),
    },
    REST_TAB,
];

/// 시안 둘째 Stage: attention을 지우지 못한 활성 탭이 제목 색을 지킨다. (캡션, 활성 탭, 옆 rest 탭).
const ACTIVE_ATTENTION: [(&str, TabSpec, TabSpec); 2] = [
    (
        "active · needs-input · OS window inactive",
        TabSpec {
            label: "deploy.sh",
            icon: TERMINAL,
            active: true,
            busy: false,

            attention: Some(Attention::NeedsInput),
        },
        REST_TAB,
    ),
    (
        "active · completion · surface hard occupied",
        TabSpec {
            label: "README.md",
            icon: MARKDOWN,
            active: true,
            busy: false,

            attention: Some(Attention::Completion),
        },
        REST_TAB,
    ),
];

const REST_TAB: TabSpec = TabSpec {
    label: "server.log",
    icon: TERMINAL,
    active: false,
    busy: false,

    attention: None,
};

pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    stage(ui, theme, StageVariant::Tight, |ui| {
        let tabs = TABS.iter().collect::<Vec<_>>();
        ui.vertical(|ui| {
            strip(ui, theme, &tabs, false, false);
            strip(ui, theme, &tabs, true, false);
            strip(ui, theme, &tabs[..1], true, true);
        });
    });
    stage(ui, theme, StageVariant::Column, |ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_md.value();
        for (cap, active, rest) in &ACTIVE_ATTENTION {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
                ui.label(
                    egui::RichText::new(*cap)
                        .size(theme.font_size_caption.value())
                        .color(egui::Color32::from(theme.text_muted())),
                );
                strip(ui, theme, &[active, rest], true, false);
            });
        }
    });

    meta(
        ui,
        theme,
        &[
            ("height", "24px control-height-tab"),
            ("width", "150px tab-width"),
            (
                "active",
                "indicator on mantle or raised, panel background in Fill",
            ),
            ("title", "needs input, completion, active, hover, rest"),
            ("close", "hover-revealed"),
        ],
        &[
            TokenChip::new(
                "bg-panel",
                "active fill",
                egui::Color32::from(theme.bg_panel()),
            ),
            TokenChip::new(
                "accent-primary",
                "active bar",
                egui::Color32::from(theme.tab_indicator()),
            ),
            TokenChip::new(
                "tab-fg-needs-input",
                "needs input",
                theme.tab_fg_needs_input().into(),
            ),
            TokenChip::new(
                "tab-fg-completion",
                "completion",
                theme.tab_fg_completion().into(),
            ),
            TokenChip::without_color("separator", "dividers"),
        ],
    );
    note(
        ui,
        theme,
        "Like the body tab strip (src/adapters/ui/chrome/tab_bar/tab.rs), this spec draws every tab \
         icon and the resting close in text-secondary, active or not; the close shows on the \
         active tab here (hover is left out of the static specimen).",
    );
}

/// sidebar 바탕의 탭 줄. 탭마다 오른쪽 테두리로 칸을 나누고 줄 아래에 구분선을 긋는다.
fn strip(ui: &mut egui::Ui, theme: &Theme, tabs: &[&TabSpec], raised: bool, fill: bool) {
    let strip_h = theme.item_height_tab.value();
    let tab_w = theme.tab_width.value();
    let strip_w = tab_w * tabs.len() as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(strip_w, strip_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let sep = egui::Stroke::new(
        theme.border_width.value(),
        theme.separator.to_egui_premultiplied(),
    );

    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from(if raised {
            theme.tab_bg_raised()
        } else {
            theme.bg_sidebar()
        }),
    );

    for (i, tab) in tabs.iter().enumerate() {
        let x = rect.left() + tab_w * i as f32;
        let tab_rect =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(tab_w, strip_h));
        draw_tab(ui, &painter, theme, tab_rect, tab, raised, fill);
        // 시안 탭은 오른쪽 테두리로 칸을 나눈다.
        painter.vline(tab_rect.right(), tab_rect.y_range(), sep);
    }
}

fn draw_tab(
    ui: &egui::Ui,
    painter: &egui::Painter,
    theme: &Theme,
    rect: egui::Rect,
    tab: &TabSpec,
    raised: bool,
    fill: bool,
) {
    if tab.active && fill {
        painter.rect_filled(rect, 0.0, egui::Color32::from(theme.bg_panel()));
    } else if tab.active {
        let bar = egui::Rect::from_min_size(
            rect.min,
            egui::vec2(rect.width(), theme.tab_indicator_width().value()),
        );
        painter.rect_filled(bar, 0.0, egui::Color32::from(theme.tab_indicator()));
    }

    // 시안 `.tasty-tab`: padding 0 space-sm 0 space-md, gap space-sm.
    let gap = theme.spacing_sm.value();
    let cy = rect.center().y;
    let label_color = if let Some(attention) = tab.attention {
        egui::Color32::from(tab_title_color(theme, Some(attention), tab.active))
    } else if !tab.active && raised {
        egui::Color32::from(theme.tab_fg_raised())
    } else if tab.active {
        egui::Color32::from(theme.text_primary())
    } else {
        egui::Color32::from(theme.tab_fg())
    };

    let icon = theme.icon_glyph_size_sm.value();
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + theme.spacing_md.value(), cy - icon * 0.5),
        egui::vec2(icon, icon),
    );
    // 아이콘과 hover가 아닌 닫기는 활성 여부와 관계없이 text-secondary다(시안 Tab.active·Tab.inactive 계약,
    // 본체 tab.rs와 같다).
    let glyph_ink = egui::Color32::from(theme.text_secondary());
    tab.icon.image(icon, glyph_ink).paint_at(ui, icon_rect);

    // 오른쪽 끝부터 닫기 · 점 순서로 자리를 잡는다. 닫기는 활성 탭에서만 보인다(hover 는 정적 예제에서 생략).
    let close = theme.tab_close_size().value();
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - gap - close * 0.5, cy),
        egui::vec2(close, close),
    );
    if tab.active {
        let glyph = theme.icon_glyph_size_xs.value();
        CLOSE.image(glyph, glyph_ink).paint_at(
            ui,
            egui::Rect::from_center_size(close_rect.center(), egui::vec2(glyph, glyph)),
        );
    }
    let mut label_right = close_rect.left() - gap;
    if tab.busy {
        let d = theme.tab_dot_size().value();
        let c = egui::pos2(label_right - d * 0.5, cy);
        painter.circle_filled(c, d * 0.5, egui::Color32::from(theme.status_dot_success()));
        label_right = c.x - d * 0.5 - gap;
    }

    // 시안 제목은 `text-overflow: ellipsis` 로 남는 폭에서 말줄임한다.
    let text_x = icon_rect.right() + gap;
    let mut job = egui::text::LayoutJob::single_section(
        tab.label.to_owned(),
        egui::TextFormat::simple(
            egui::FontId::proportional(theme.font_size_body.value()),
            label_color,
        ),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: (label_right - text_x).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('\u{2026}'),
    };
    let galley = painter.layout_job(job);
    painter.galley(
        egui::pos2(text_x, cy - galley.size().y * 0.5),
        galley,
        label_color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::{mocha_latte, paint};

    /// 둘째 Stage의 활성 탭이 attention 제목 색으로, 옆 rest 탭이 rest 색으로 칠해지는지 그린 글자로 본다.
    #[test]
    fn active_attention_tabs_keep_their_title_tint() {
        for (name, th) in mocha_latte() {
            assert_ne!(th.tab_fg_needs_input(), th.tab_fg_active(), "{name}");
            assert_ne!(th.tab_fg_completion(), th.tab_fg_active(), "{name}");
            let painted = paint(|ui| draw(ui, &th));
            let colors = |label: &str| -> Vec<egui::Color32> {
                painted
                    .texts
                    .iter()
                    .filter(|t| t.text == label)
                    .map(|t| t.color)
                    .collect()
            };
            for (attention, label, want) in [
                (Attention::NeedsInput, "deploy.sh", th.tab_fg_needs_input()),
                (Attention::Completion, "README.md", th.tab_fg_completion()),
            ] {
                assert_eq!(want, tab_title_color(&th, Some(attention), true));
                assert!(
                    colors(label).contains(&egui::Color32::from(want)),
                    "{name} {label}: {:?}",
                    colors(label)
                );
            }
            let rests = colors(REST_TAB.label);
            assert_eq!(rests[0], egui::Color32::from(th.tab_fg()));
            assert_eq!(
                rests[1..],
                vec![egui::Color32::from(th.tab_fg_raised()); 1 + ACTIVE_ATTENTION.len()]
            );
            let tints = |c: egui::Color32| painted.glyphs.iter().filter(|(_, t)| *t == c).count();
            let icons = TABS.len() * 2 + 1 + ACTIVE_ATTENTION.len() * 2;
            let closes = 3 + ACTIVE_ATTENTION.len();
            let (secondary, muted) = (th.text_secondary().into(), th.text_muted().into());
            assert_eq!(tints(secondary), icons + closes, "{name}");
            if secondary != muted {
                assert_eq!(tints(muted), 0, "{name}");
            }
            let caps = ACTIVE_ATTENTION.map(|(cap, _, _)| cap);
            for cap in caps {
                assert_eq!(colors(cap).len(), 1, "{name} {cap}");
            }
        }
    }
}
