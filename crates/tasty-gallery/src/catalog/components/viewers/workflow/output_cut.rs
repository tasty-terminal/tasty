//! 디자인 `gallery/workflow/output-cut.jsx` 의 Dropped output 구획 — 상세의 출력 블록이 버린 출력을 한 줄로 알린다.
//!
//! 한 줄과 양의 표기는 본체 상세와 같은 공용 함수(`drawer_output_cut`, `drop_size`)가 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{drawer_output_cut, margin_all};

use super::detail::{caption, output_block, output_cut_text};
use super::node::sample;
use super::{Node, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{current_language, t_lang};

/// 표본 상세 패널의 높이. 이 구획의 전시 크기다.
const DRAWER_HEIGHT: LogicalPx = LogicalPx(620.0);

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * KIB;
const GIB: f64 = 1024.0 * MIB;

const COPY_KEYS: [&str; 2] = [
    "workflow.detail.output_truncated",
    "workflow.detail.output_emptied",
];

fn bytes(amount: f64) -> u64 {
    amount.round() as u64
}

/// 통과한 시험 줄 `n` 개.
fn lines(from: usize, n: usize) -> String {
    let line = |i: usize| format!("test store::case_{} ... ok", from + i);
    (0..n).map(line).collect::<Vec<_>>().join("\n")
}

fn ended(id: &str, name: &str, dur: &str, exit: i32, cmd: &str) -> Node {
    let status = if exit == 0 {
        Status::Succeeded
    } else {
        Status::Failed
    };
    let mut n = sample(status, name, Some(dur));
    n.id = id.into();
    n.started = Some("10:41:02".into());
    n.exit = Some(exit);
    n.cmd = cmd.into();
    n
}

/// 버린 것이 없는 출력.
fn whole() -> Node {
    let mut n = ended("o_whole", "fmt:check", "2s", 0, "cargo fmt --check");
    n.out = Some("Checked 214 files.\nNo changes needed.".into());
    n
}

/// 일부를 버린 출력.
fn tail() -> Node {
    let mut n = ended("o_tail", "test:store", "1m 8s", 0, "cargo test -p store");
    n.out_dropped = bytes(1.2 * MIB);
    n.out = Some(format!(
        "{}\ntest result: ok. 4193 passed; 0 failed",
        lines(4180, 14)
    ));
    n
}

/// 통째로 버린 출력.
fn emptied() -> Node {
    let cmd = "cargo bench --bench replay";
    let mut n = ended("o_emptied", "bench:replay", "14m 2s", 0, cmd);
    n.out_dropped = bytes(381.5 * MIB);
    n.out_emptied = true;
    n
}

/// 두 스트림이 모두 상한을 넘었다. 남긴 글에는 둘의 줄이 함께 있고 양은 둘의 합이다.
fn both() -> Node {
    let cmd = "cargo test --test e2e";
    let mut n = ended("o_both", "test:e2e", "3m 41s", 101, cmd);
    n.out_dropped = bytes(96.4 * KIB);
    n.err = Some("command exited with code 101".into());
    n.out = Some(format!(
        "{}\ntest result: FAILED. 316 passed; 1 failed\nwarning: retrying connection (3 of 3)\n\
         thread 'attach' panicked at tests/e2e.rs:88\nerror: test failed, to rerun pass --test e2e",
        lines(310, 7)
    ));
    n
}

fn cases() -> [(&'static str, Node); 4] {
    [
        ("not dropped", whole()),
        ("part dropped", tail()),
        ("all dropped", emptied()),
        ("both streams dropped · failed", both()),
    ]
}

/// 시안 `DrawerBox` — 상세 바탕과 폭을 가진 상자 하나와 그 위의 이름.
fn drawer_box(ui: &mut egui::Ui, theme: &Theme, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    spec::wrap_item(ui, |ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        ui.label(
            egui::RichText::new(label)
                .monospace()
                .size(theme.font_size_micro.value())
                .color(theme.text_muted().to_egui()),
        );
        let edge = theme.workflow_detail_padding() + theme.border_width;
        egui::Frame::new()
            .fill(theme.workflow_detail_bg().to_egui())
            .stroke(egui::Stroke::new(
                theme.border_width.value(),
                theme.workflow_detail_border().to_egui(),
            ))
            .corner_radius(theme.corner_radius.value())
            .inner_margin(margin_all(theme.workflow_detail_padding()))
            .show(ui, |ui| {
                ui.set_width((theme.graph_drawer_width() - edge * 2.0).value());
                ui.push_id(label, body);
            });
    });
}

/// `output-cut` 섹션 Spec 1 — 네 경우의 상세.
pub fn draw_drawer(ui: &mut egui::Ui, theme: &Theme) {
    let nodes = cases().into_iter().map(|(_, node)| node).collect();
    super::input::panels(ui, theme, nodes, DRAWER_HEIGHT.value());
    spec::meta(
        ui,
        theme,
        &[
            (
                "place",
                "Output block: header · dropped line · log, gap space-xs · the line is outside the scrolling log",
            ),
            (
                "line",
                "info icon icon-size-sm + caption text, line-height-ui · wraps, never an ellipsis · no fill, no edge, no hover, no press",
            ),
            (
                "part dropped",
                "workflow.detail.output_truncated · the log below holds what was kept",
            ),
            (
                "all dropped",
                "workflow.detail.output_emptied · no log, no copy button",
            ),
            ("nothing dropped", "no line"),
            ("amount", "one total for standard output and standard error"),
        ],
        &[
            TokenChip::new(
                "workflow-detail-cut-fg",
                "text, 4.5:1 on the drawer",
                theme.workflow_detail_cut_fg().to_egui(),
            ),
            TokenChip::new(
                "workflow-detail-cut-glyph",
                "info glyph, 3:1 on the drawer",
                theme.workflow_detail_cut_glyph().to_egui(),
            ),
            TokenChip::without_color("workflow-detail-cut-gap", "glyph to text"),
        ],
    );
    spec::note(
        ui,
        theme,
        "One line and one amount: a task carries the kept text of both streams joined, and the sum \
         of what was dropped from them. Each stream keeps its own end, so the dropped part can be \
         in the middle of the joined text, and the line does not say where it was. Whether to say \
         which stream was cut is an open question for the product, since the task would have to \
         carry an amount for each.",
    );
    spec::dont(
        ui,
        theme,
        "Don't draw the line in a warning or failed color: dropped output is not a failure, and a \
         failed task has its own Error block. Don't put it inside the log, where it scrolls away \
         and is copied with the output.",
    );
}

/// `output-cut` 섹션 Spec 2 — 두 테마의 상세 바탕에 놓은 출력 블록.
pub fn draw_themes(ui: &mut egui::Ui, theme: &Theme) {
    let with_zoom =
        |base: Theme| Theme::with_colors_and_zoom(base.to_colors(), base.is_light, theme.ui_zoom);
    let grounds = [
        ("Mocha", with_zoom(tasty_themes::mocha_fallback())),
        ("Latte", with_zoom(crate::host_shell::latte_theme())),
    ];
    spec::stage(ui, theme, StageVariant::Column, |ui| {
        for (name, th) in &grounds {
            ui.push_id(name, |ui| theme_frame(ui, th, name));
        }
    });
}

/// 시안 `ThemeFrame` — 한 테마의 앱 바탕과 이름.
fn theme_frame(ui: &mut egui::Ui, th: &Theme, name: &str) {
    egui::Frame::new()
        .fill(th.bg_app().to_egui())
        .stroke(egui::Stroke::new(
            th.border_width.value(),
            th.border_default().to_egui(),
        ))
        .corner_radius(th.corner_radius.value())
        .inner_margin(margin_all(th.spacing_md))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = th.spacing_sm.value();
            ui.label(
                egui::RichText::new(name)
                    .strong()
                    .size(caption(th))
                    .color(th.text_secondary().to_egui()),
            );
            let row = egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true);
            ui.with_layout(row, |ui| {
                ui.spacing_mut().item_spacing =
                    egui::vec2(th.spacing_lg.value(), th.spacing_lg.value());
                for (label, node) in cases() {
                    drawer_box(ui, th, label, |ui| {
                        output_block(ui, th, &node, current_language());
                    });
                }
            });
        });
}

/// `output-cut` 섹션 Spec 3 — 네 언어의 한 줄과 문구 표.
pub fn draw_languages(ui: &mut egui::Ui, theme: &Theme) {
    for (case, node) in [("part dropped", tail()), ("all dropped", emptied())] {
        spec::stage(ui, theme, StageVariant::Wrap, |ui| {
            for lang in tasty_i18n::BUILTIN_CODES {
                drawer_box(ui, theme, &format!("{case} · {lang}"), |ui| {
                    output_block(ui, theme, &node, lang);
                });
            }
        });
        ui.add_space(theme.spacing_md.value());
    }
    copy_table(ui, theme);
}

/// 시안 `CopyTable` — 키 열과 언어 열. 칸마다 아래에 `separator` 선이 있다.
fn copy_table(ui: &mut egui::Ui, theme: &Theme) {
    let langs = tasty_i18n::BUILTIN_CODES;
    let mut columns = vec![vec!["key"]];
    columns[0].extend(COPY_KEYS);
    for lang in langs {
        let mut column = vec![lang];
        column.extend(COPY_KEYS.map(|key| t_lang(lang, key)));
        columns.push(column);
    }
    egui::ScrollArea::horizontal()
        .id_salt("workflow_output_cut_copy")
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                for (index, column) in columns.iter().enumerate() {
                    copy_column(ui, theme, column, index == 0);
                }
            });
        });
}

fn copy_column(ui: &mut egui::Ui, theme: &Theme, cells: &[&str], mono: bool) {
    let pad = egui::vec2(theme.spacing_sm.value(), theme.spacing_xs.value());
    let border = theme.border_width.value();
    let height = caption(theme) * theme.line_height_ui + pad.y * 2.0 + border;
    let galleys: Vec<_> = cells
        .iter()
        .enumerate()
        .map(|(row, text)| {
            let font = if mono && row > 0 {
                egui::FontId::monospace(caption(theme))
            } else {
                egui::FontId::proportional(caption(theme))
            };
            let color = if row == 0 {
                theme.text_muted()
            } else {
                theme.text_secondary()
            };
            let color = color.to_egui();
            let galley = ui.painter().layout_no_wrap((*text).to_owned(), font, color);
            (galley, color)
        })
        .collect();
    let width = galleys.iter().map(|(g, _)| g.size().x).fold(0.0, f32::max) + pad.x * 2.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, height * cells.len() as f32),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let stroke = egui::Stroke::new(border, theme.separator.to_egui_premultiplied());
    let mut top = rect.top();
    for (galley, color) in galleys {
        painter.galley(egui::pos2(rect.left(), top) + pad, galley, color);
        top += height;
        painter.hline(rect.x_range(), top - border / 2.0, stroke);
    }
}

/// `output-cut` 섹션 Spec 4 — 버린 양의 표기.
pub fn draw_amounts(ui: &mut egui::Ui, theme: &Theme) {
    let amounts = [
        ("9", 9),
        ("1024", 1024),
        ("64.2 × 1024", bytes(64.2 * KIB)),
        ("1.2 × 1024²", bytes(1.2 * MIB)),
        ("381.5 × 1024²", bytes(381.5 * MIB)),
        ("2.4 × 1024³", bytes(2.4 * GIB)),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (label, dropped) in amounts {
            drawer_box(ui, theme, &format!("{label} bytes"), |ui| {
                let text = output_cut_text(current_language(), dropped, false);
                drawer_output_cut(ui, theme, &text);
            });
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            ("below 1024", "whole bytes, B"),
            ("from 1024", "one decimal, KiB · MiB · GiB"),
            ("translated", "no, the unit stays as it is"),
        ],
        &[],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::components::primitives::painted::{Painted, paint};

    fn block(node: &Node) -> Painted {
        let theme = tasty_themes::mocha_fallback();
        paint(|ui| {
            ui.set_width(theme.graph_drawer_width().value());
            output_block(ui, &theme, node, "en");
        })
    }

    /// 버린 것이 있을 때만 한 줄이 있고, 통째로 버렸으면 로그와 복사 버튼이 없다.
    #[test]
    fn the_output_block_follows_what_was_kept() {
        let glyphs = |p: &Painted| p.glyphs.len();
        let texts = |p: &Painted| p.texts.iter().map(|t| t.text.clone()).collect::<Vec<_>>();

        let kept = block(&whole());
        assert_eq!(
            texts(&kept),
            ["Output tail", "Checked 214 files.\nNo changes needed."]
        );
        assert_eq!(glyphs(&kept), 1, "the copy button");

        let part = block(&tail());
        assert_eq!(part.count("Some output (1.2 MiB total) was dropped."), 1);
        assert_eq!((part.texts.len(), glyphs(&part)), (3, 2));

        let none = block(&emptied());
        assert_eq!(
            texts(&none),
            ["Output tail", "All output (381.5 MiB) was dropped."]
        );
        assert_eq!(glyphs(&none), 1, "only the info icon");

        let failed = block(&both());
        assert_eq!(failed.count("Some output (96.4 KiB total) was dropped."), 1);
    }

    /// 넘치는 로그는 어느 표본에서나 상한 높이까지 보인다.
    #[test]
    fn a_long_log_takes_its_whole_height_in_every_box() {
        let theme = tasty_themes::mocha_fallback();
        let painted = paint(|ui| draw_languages(ui, &theme));
        let log_bg = theme.workflow_detail_log_bg().to_egui();
        let max = theme.workflow_detail_out_max_height().value();
        let heights: Vec<f32> = painted
            .shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(r) if r.fill == log_bg => Some(r.rect.height()),
                _ => None,
            })
            .collect();
        assert_eq!(heights.len(), tasty_i18n::BUILTIN_CODES.len());
        assert!(heights.iter().all(|h| *h >= max), "{heights:?}");
    }

    /// 같은 노드를 여러 번 그리는 표본에서 스크롤 영역의 id 가 겹치지 않는다.
    #[test]
    fn the_specimens_draw_without_id_clashes() {
        let theme = tasty_themes::mocha_fallback();
        for draw in [draw_drawer, draw_themes, draw_languages, draw_amounts] {
            let painted = paint(|ui| draw(ui, &theme));
            assert!(
                painted.id_clashes().is_empty(),
                "{:?}",
                painted.id_clashes()
            );
        }
        let amounts = paint(|ui| draw_amounts(ui, &theme));
        for shown in [
            "9 B",
            "1.0 KiB",
            "64.2 KiB",
            "1.2 MiB",
            "381.5 MiB",
            "2.4 GiB",
        ] {
            let line = format!("Some output ({shown} total) was dropped.");
            assert_eq!(amounts.count(&line), 1, "{line}");
        }
    }
}
